//! What the player says about the place where the music is, in every place that says it.

use shared::client::{ConnectDevice, DevicePlatform};
use shared::device_move::{meet, DeviceMove, KnownDevice, MoveEnd};
use soulbeet_i18n::Translator;

use crate::components::vibe::CoverArtMode;
use crate::format_duration;

/// The app of the listener.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThisDevice {
    #[default]
    Browser,
    Computer,
}

impl ThisDevice {
    pub fn platform(self) -> DevicePlatform {
        match self {
            Self::Browser => DevicePlatform::Web,
            Self::Computer => DevicePlatform::Desktop,
        }
    }

    pub fn covers(self) -> CoverArtMode {
        match self {
            Self::Browser => CoverArtMode::Web,
            Self::Computer => CoverArtMode::Desktop,
        }
    }

    pub fn name(self, t: Translator) -> &'static str {
        match self {
            Self::Browser => t.player_devices_this_browser(),
            Self::Computer => t.player_devices_this_computer(),
        }
    }

    pub fn plays(self, t: Translator, playing: bool) -> &'static str {
        match (self, playing) {
            (Self::Browser, true) => t.player_devices_playing_this_browser(),
            (Self::Browser, false) => t.player_devices_paused_this_browser(),
            (Self::Computer, true) => t.player_devices_playing_this_computer(),
            (Self::Computer, false) => t.player_devices_paused_this_computer(),
        }
    }

    pub fn paused_at(self, t: Translator, time: &str) -> String {
        match self {
            Self::Browser => t.player_devices_paused_at_this_browser(time),
            Self::Computer => t.player_devices_paused_at_this_computer(time),
        }
    }

    pub fn rename(self, t: Translator) -> &'static str {
        match self {
            Self::Browser => t.player_devices_rename_this_browser(),
            Self::Computer => t.player_devices_rename_this_computer(),
        }
    }

    pub fn music_leaves(self, t: Translator) -> &'static str {
        match self {
            Self::Browser => t.player_devices_leaves_this_browser(),
            Self::Computer => t.player_devices_leaves_this_computer(),
        }
    }

    pub fn pauses_and_controls(self, t: Translator, device: &str) -> String {
        match self {
            Self::Browser => t.player_devices_pauses_this_browser(device),
            Self::Computer => t.player_devices_pauses_this_computer(device),
        }
    }

    /// The command that brings the music back.
    pub fn bring_music(self, t: Translator) -> &'static str {
        match self {
            Self::Browser => t.player_devices_comes_this_browser(),
            Self::Computer => t.player_devices_comes_this_computer(),
        }
    }
}

/// The device whose music this app shows and controls.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Elsewhere {
    pub id: String,
    pub name: String,
    pub platform: DevicePlatform,
    pub playing: bool,
    /// It is out of reach for a moment.
    pub away: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaceMark {
    /// Bars before the words, which stand still unless it plays.
    Device { platform: DevicePlatform, playing: bool },
    Warning,
    /// Nothing plays here.
    Quiet(DevicePlatform),
}

/// Where the music is, in words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MusicPlace {
    pub mark: PlaceMark,
    pub line: String,
    pub detail: String,
    /// For one line over the player, which only stands there if the music is not simply here.
    pub alone: Option<String>,
    /// On its way to another device or back.
    pub moving: bool,
}

/// A name that leaves room for what is said about the device. Its number is never cut off.
pub fn short_name(name: &str) -> String {
    const LONGEST: usize = 24;
    let name = name.trim();
    if name.chars().count() <= LONGEST {
        return name.to_string();
    }
    let (words, number) = name_and_number(name);
    let room = LONGEST - 1 - number.len();
    let kept: String = words.chars().take(room).collect();
    format!("{}…{number}", kept.trim_end())
}

/// The number has the space before it, and is empty for a name that has none.
pub fn name_and_number(name: &str) -> (&str, &str) {
    let at = name.rfind(" (").filter(|at| {
        name[at + 2..]
            .strip_suffix(')')
            .is_some_and(|number| number.len() <= 5 && number.parse::<u16>().is_ok())
    });
    name.split_at(at.unwrap_or(name.len()))
}

/// The names of the other devices this app met, by their id. Of equal names all but the first have
/// a number.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeviceNames(Vec<(String, String)>);

impl DeviceNames {
    pub fn new(known: &[KnownDevice], devices: &[ConnectDevice], here: &str) -> Self {
        let mut known = known.to_vec();
        meet(&mut known, devices, here);
        let named = known.into_iter().map(|met| {
            let name = met.number.map_or(met.name.clone(), |number| format!("{} ({number})", met.name));
            (met.id, name)
        });
        Self(named.collect())
    }

    /// `last` is how it was called when it was there.
    pub fn of(&self, id: &str, last: &str) -> String {
        let named = self.0.iter().find(|(known, _)| known == id);
        named.map_or_else(|| last.trim().to_string(), |(_, name)| name.clone())
    }

    pub(super) fn short(&self, end: &MoveEnd) -> String {
        short_name(&self.of(&end.device_id, &end.name))
    }

    /// Everything a sentence can call another device.
    pub(super) fn all_short(&self) -> impl Iterator<Item = String> + '_ {
        self.0.iter().map(|(_, name)| short_name(name))
    }
}

/// The music as this app shows it.
pub struct Shown<'a> {
    pub this: ThisDevice,
    pub own_name: &'a str,
    pub names: &'a DeviceNames,
    pub elsewhere: Option<&'a Elsewhere>,
    pub open: Option<&'a DeviceMove>,
    pub has_music: bool,
    pub playing: bool,
}

impl Shown<'_> {
    pub fn place(&self, t: Translator, devices: &[ConnectDevice]) -> MusicPlace {
        match (self.open, self.elsewhere) {
            (Some(open), _) if open.is_moving() => self.moving(t, open, devices),
            (Some(open), _) => self.not_answered(t, open),
            (None, Some(there)) => self.there_or_away(t, there),
            (None, None) => self.here(t),
        }
    }

    fn here(&self, t: Translator) -> MusicPlace {
        let platform = self.this.platform();
        let (mark, line) = if self.has_music {
            (PlaceMark::Device { platform, playing: self.playing }, self.this.plays(t, self.playing))
        } else {
            (PlaceMark::Quiet(platform), t.player_devices_nothing_here())
        };
        let detail = self.own_name.trim().to_string();
        MusicPlace { mark, line: line.into(), detail, alone: None, moving: false }
    }

    fn moving(&self, t: Translator, open: &DeviceMove, devices: &[ConnectDevice]) -> MusicPlace {
        let (platform, line) = match &open.to {
            Some(to) => {
                let there = devices.iter().find(|device| device.device_id == to.device_id);
                let platform = there.map_or(DevicePlatform::Web, |device| device.platform);
                (platform, moves_to(t, &self.names.short(to)))
            }
            None => (self.this.platform(), t.player_devices_moving_here().to_string()),
        };
        let detail = match &open.from {
            _ if !open.playing => t.player_devices_stays_paused().to_string(),
            Some(from) => t.player_devices_paused_moment_on(self.names.short(from)),
            None => t.player_devices_paused_moment().to_string(),
        };
        let mark = PlaceMark::Device { platform, playing: false };
        MusicPlace { mark, alone: Some(line.clone()), line, detail, moving: true }
    }

    fn not_answered(&self, t: Translator, open: &DeviceMove) -> MusicPlace {
        let time = format_duration((open.position_ms / 1000) as u32);
        let from = open.from.as_ref().map(|end| self.names.short(end));
        let (silent, detail) = match (&open.to, from) {
            (Some(to), None) => (self.names.short(to), self.this.paused_at(t, &time)),
            (Some(to), Some(from)) => {
                (self.names.short(to), t.player_devices_paused_on_at(&from, &time))
            }
            (None, from) => {
                let from = from.unwrap_or_default();
                let plays = self.elsewhere.is_some_and(|there| there.playing);
                let detail = plays_on(t, &from, plays);
                (from, detail)
            }
        };
        let line = t.player_devices_no_answer(&silent);
        let alone = match open.from {
            None => t.player_devices_no_answer_here(&silent),
            Some(_) => line.clone(),
        };
        MusicPlace { mark: PlaceMark::Warning, line, detail, alone: Some(alone), moving: false }
    }

    fn there_or_away(&self, t: Translator, there: &Elsewhere) -> MusicPlace {
        let name = short_name(&there.name);
        let playing = there.playing && !there.away;
        let (line, detail) = if there.away {
            (looks_for(t, &name), t.player_devices_tries_again())
        } else if playing || self.has_music {
            (plays_on(t, &name, playing), t.player_devices_control_from_here())
        } else {
            (t.player_devices_nothing_on(&name), t.player_devices_control_from_here())
        };
        MusicPlace {
            mark: PlaceMark::Device { platform: there.platform, playing },
            alone: Some(line.clone()),
            line,
            detail: detail.into(),
            moving: false,
        }
    }
}

/// "Playing on Kitchen" or "Paused on Kitchen".
pub fn plays_on(t: Translator, name: &str, playing: bool) -> String {
    if playing {
        t.player_playing_on(name)
    } else {
        t.player_devices_paused_on(name)
    }
}

pub fn moves_to(t: Translator, name: &str) -> String {
    three_dots_once(t.player_devices_moving_to(name))
}

pub fn looks_for(t: Translator, name: &str) -> String {
    three_dots_once(t.player_connect_reconnecting(name))
}

/// A shortened name in front of the three dots of the sentence.
fn three_dots_once(line: String) -> String {
    line.replace("……", "…")
}

#[cfg(test)]
mod tests {
    use shared::client::PlaybackSnapshot;
    use soulbeet_i18n::Locale;

    use super::*;

    const EN: Translator = Translator(Locale::En);

    fn device(id: &str, name: &str) -> ConnectDevice {
        ConnectDevice {
            device_id: id.into(),
            name: name.into(),
            platform: DevicePlatform::Desktop,
            is_active: false,
            last_seen_unix: 0,
            snapshot: None,
        }
    }

    fn there(playing: bool, away: bool) -> Elsewhere {
        let (id, name) = ("kitchen".into(), "Kitchen".into());
        Elsewhere { id, name, platform: DevicePlatform::Desktop, playing, away }
    }

    fn sent(from: Option<&str>, to: Option<&str>, playing: bool) -> DeviceMove {
        let end = |id: &str| MoveEnd { device_id: id.into(), name: id.into() };
        let music: PlaybackSnapshot = serde_json::from_value(serde_json::json!({
            "song_id": "s1", "is_playing": playing, "position_ms": 104_000, "duration_ms": 252_000,
            "queue_song_ids": ["s1"], "queue_index": 0, "volume": 0.5, "updated_at_unix": 1
        }))
        .unwrap();
        DeviceMove::new("m1".into(), from.map(end), to.map(end), &music, 0)
    }

    fn says(elsewhere: Option<&Elsewhere>, open: Option<&DeviceMove>) -> (String, String, Option<String>) {
        says_with(true, elsewhere, open)
    }

    fn says_with(
        has_music: bool,
        elsewhere: Option<&Elsewhere>,
        open: Option<&DeviceMove>,
    ) -> (String, String, Option<String>) {
        let devices = [device("kitchen", "Kitchen"), device("living", "Living room")];
        let names = DeviceNames::new(&[], &devices, "here");
        let shown = Shown {
            this: ThisDevice::Browser,
            own_name: "Studio tab",
            names: &names,
            elsewhere,
            open,
            has_music,
            playing: true,
        };
        let place = shown.place(EN, &devices);
        (place.line, place.detail, place.alone)
    }

    fn strip(line: &str, detail: &str, alone: Option<&str>) -> (String, String, Option<String>) {
        (line.into(), detail.into(), alone.map(str::to_string))
    }

    #[test]
    fn another_device_is_only_said_to_play_after_it_answered() {
        assert_eq!(says(None, None), strip("Playing on this browser", "Studio tab", None));
        let open = sent(None, Some("kitchen"), true);
        let line = "Moving to Kitchen…";
        assert_eq!(says(None, Some(&open)), strip(line, "Paused here for a moment", Some(line)));
        let line = "Playing on Kitchen";
        let playing = there(true, false);
        assert_eq!(says(Some(&playing), None), strip(line, "You control it from here", Some(line)));
        let line = "Paused on Kitchen";
        let paused = there(false, false);
        assert_eq!(says(Some(&paused), None), strip(line, "You control it from here", Some(line)));
    }

    #[test]
    fn a_device_without_music_is_not_said_to_be_paused() {
        let line = "Nothing playing on Kitchen";
        assert_eq!(
            says_with(false, Some(&there(false, false)), None),
            strip(line, "You control it from here", Some(line)),
        );
        let away = says_with(false, Some(&there(false, true)), None);
        assert_eq!(away.0, "Reconnecting to Kitchen…");
    }

    #[test]
    fn without_an_answer_the_words_say_where_the_music_waits() {
        let silent = |from, to| {
            let mut open = sent(from, to, true);
            open.phase = shared::device_move::MovePhase::Unanswered;
            open
        };
        let line = "Kitchen did not answer";
        assert_eq!(
            says(None, Some(&silent(None, Some("kitchen")))),
            strip(line, "Paused on this browser at 01:44", Some("Kitchen did not answer. Paused here.")),
        );
        assert_eq!(
            says(None, Some(&silent(Some("living"), Some("kitchen")))),
            strip(line, "Paused on Living room at 01:44", Some(line)),
        );
        assert_eq!(
            says(Some(&there(true, false)), Some(&silent(Some("kitchen"), None))),
            strip(line, "Playing on Kitchen", Some(line)),
        );
    }

    #[test]
    fn a_paused_song_is_said_to_stay_paused_and_a_device_out_of_reach_never_to_play() {
        let open = sent(None, Some("kitchen"), false);
        assert_eq!(says(None, Some(&open)).1, "It stays paused");
        let (line, _, alone) = says(Some(&there(true, true)), None);
        assert_eq!(line, "Reconnecting to Kitchen…");
        assert_eq!(alone, Some(line));
    }

    #[test]
    fn a_long_name_leaves_room_for_the_state_and_equal_names_get_a_number() {
        assert_eq!(short_name(" Kitchen "), "Kitchen");
        let long = "Küchenlautsprecher im Untergeschoss links";
        assert_eq!(short_name(long), "Küchenlautsprecher im U…");
        assert!(short_name(long).chars().count() <= 24);
        assert_eq!(moves_to(EN, &short_name(long)), "Moving to Küchenlautsprecher im U…");

        assert_eq!(short_name("Samsung Internet on Android (2)"), "Samsung Internet on… (2)");
        assert_eq!(short_name("Samsung Internet on Android (beta)"), "Samsung Internet on And…");
        assert_eq!(short_name("Samsung Internet on Android (000000000000000000000001)"), "Samsung Internet on And…");

        let mut known = Vec::new();
        meet(&mut known, &[device("a", "kitchen"), device("b", "Kitchen")], "here");
        let names = DeviceNames::new(&known, &[device("b", "Kitchen"), device("here", "Kitchen")], "here");
        assert_eq!(names.of("a", "?"), "kitchen");
        assert_eq!(names.of("b", "?"), "Kitchen (2)", "it was met second");
        assert_eq!(names.of("gone", " Attic "), "Attic");
    }
}
