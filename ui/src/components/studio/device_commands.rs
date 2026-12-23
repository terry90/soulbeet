//! The devices in the command palette, the same on the website and in the desktop app.

use shared::client::ConnectDevice;
use shared::device_move::{song_of, title_there, KnownDevice};
use soulbeet_i18n::Translator;

use super::device_words::{DeviceNames, ThisDevice};
use super::{PaletteCategory, PaletteCommand};
use crate::DeviceAct;

const MOVE: &str = "device.move.";
const CONTROL: &str = "device.control.";
const STOP: &str = "device.stop";

/// `controlled` is the id and the name of the device under control, which can be away. Without
/// `has_music` there is nothing to move.
pub fn device_commands(
    t: Translator,
    this: ThisDevice,
    known: &[KnownDevice],
    devices: &[ConnectDevice],
    here: &str,
    controlled: Option<(&str, &str)>,
    has_music: bool,
) -> Vec<PaletteCommand> {
    let command = |id: String, label: String, subtitle: Option<String>, words: &[&str]| PaletteCommand {
        id,
        label,
        subtitle,
        category: PaletteCategory::Playback,
        shortcut: None,
        // What this was called before.
        keywords: ["connect", "device"].iter().chain(words).map(|word| word.to_string()).collect(),
    };
    let names = DeviceNames::new(known, devices, here);
    let mut commands = Vec::new();
    let plays = |device: &ConnectDevice| {
        device.is_active && device.device_id != here && device.snapshot.as_ref().and_then(song_of).is_some()
    };
    if if controlled.is_some() { has_music } else { devices.iter().any(plays) } {
        let label = this.bring_music(t).to_string();
        commands.push(command(format!("{MOVE}{here}"), label, None, &["play", "here", "local", "claim"]));
    }
    if let Some((id, name)) = controlled {
        let label = t.player_devices_stop_controlling(names.of(id, name));
        commands.push(command(STOP.into(), label, None, &["local", "disconnect", "remote"]));
    }
    let controlled = controlled.map(|(id, _)| id);
    let others = devices.iter().filter(|device| {
        device.device_id != here && controlled != Some(device.device_id.as_str())
    });
    for device in others {
        let id = &device.device_id;
        let name = names.of(id, &device.name);
        let holds = device.snapshot.as_ref().and_then(title_there);
        if has_music {
            let label = t.player_devices_move_to_device(&name);
            commands.push(command(format!("{MOVE}{id}"), label, holds.clone(), &["transfer", "send", "handoff", "cast"]));
        }
        let label = t.player_devices_control_device(&name);
        commands.push(command(format!("{CONTROL}{id}"), label, holds, &["remote"]));
    }
    commands
}

/// What a command of `device_commands` asks for.
pub fn device_command(id: &str) -> Option<DeviceAct> {
    if id == STOP {
        return Some(DeviceAct::Control(None));
    }
    let control = || id.strip_prefix(CONTROL).map(|device| DeviceAct::Control(Some(device.to_string())));
    id.strip_prefix(MOVE).map(DeviceAct::move_to).or_else(control)
}

#[cfg(test)]
mod tests {
    use shared::client::{DevicePlatform, PlaybackSnapshot};
    use soulbeet_i18n::Locale;

    use super::*;

    fn device(id: &str, name: &str, is_active: bool) -> ConnectDevice {
        ConnectDevice {
            device_id: id.into(),
            name: name.into(),
            platform: DevicePlatform::Android,
            is_active,
            last_seen_unix: 0,
            snapshot: is_active.then(|| PlaybackSnapshot { song_id: Some("s1".into()), ..nothing() }),
        }
    }

    fn nothing() -> PlaybackSnapshot {
        serde_json::from_value(serde_json::json!({
            "is_playing": true, "position_ms": 0, "duration_ms": 1000, "queue_song_ids": [],
            "queue_index": 0, "volume": 0.5, "updated_at_unix": 1
        }))
        .unwrap()
    }

    fn does(controlled: Option<(&str, &str)>, kitchen_plays: bool) -> Vec<(String, DeviceAct)> {
        does_with(controlled, kitchen_plays, true)
    }

    fn does_with(controlled: Option<(&str, &str)>, kitchen_plays: bool, music: bool) -> Vec<(String, DeviceAct)> {
        let devices = [
            device("here", "Studio tab", false),
            device("k", "Kitchen", kitchen_plays),
            device("l", "Living room", false),
        ];
        device_commands(Translator(Locale::En), ThisDevice::Browser, &[], &devices, "here", controlled, music)
            .into_iter()
            .map(|command| {
                assert!(command.keywords.contains(&"connect".to_string()), "still found by its old name");
                let act = device_command(&command.id).expect("every command does something");
                (command.label, act)
            })
            .collect()
    }

    #[test]
    fn every_other_device_can_take_the_music_or_be_controlled() {
        let to = |id: &str| DeviceAct::move_to(id);
        let control = |id: &str| DeviceAct::Control(Some(id.to_string()));
        assert_eq!(does(None, false), [
            ("Move the music to Kitchen".to_string(), to("k")),
            ("Control Kitchen without moving music".to_string(), control("k")),
            ("Move the music to Living room".to_string(), to("l")),
            ("Control Living room without moving music".to_string(), control("l")),
        ]);
        assert_eq!(does(None, true)[0], ("Move the music to this browser".to_string(), to("here")));
        assert!(device_command("mix.l").is_none());
    }

    #[test]
    fn without_music_nothing_offers_to_move_it() {
        let labels = |controlled, plays| -> Vec<String> {
            does_with(controlled, plays, false).into_iter().map(|(label, _)| label).collect()
        };
        assert_eq!(labels(None, false), [
            "Control Kitchen without moving music",
            "Control Living room without moving music",
        ]);
        assert_eq!(labels(None, true)[0], "Move the music to this browser", "Kitchen has some");
        assert_eq!(labels(Some(("k", "Kitchen")), false), [
            "Stop controlling Kitchen",
            "Control Living room without moving music",
        ]);
    }

    #[test]
    fn a_controlled_device_offers_the_way_back_also_while_it_is_away() {
        for controlled in [("k", "Kitchen"), ("gone", "Kitchen")] {
            let does = does(Some(controlled), false);
            assert_eq!(does[0], ("Move the music to this browser".to_string(), DeviceAct::move_to("here")));
            assert_eq!(does[1], ("Stop controlling Kitchen".to_string(), DeviceAct::Control(None)));
        }
        let labels: Vec<_> = does(Some(("k", "Kitchen")), true).into_iter().map(|(label, _)| label).collect();
        assert_eq!(labels.len(), 4, "nothing is moved to where it is: {labels:?}");
    }
}
