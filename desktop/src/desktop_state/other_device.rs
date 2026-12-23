//! Songs that play on another device while this app controls it.

use std::sync::Arc;

use client_core::models::ConnectCommandDto;
use client_core::SoulbeetCore;
use dioxus::prelude::*;
use ui::{DeviceBreak, OtherDevice, PlayerContext, PlayerTrack};

use super::DesktopStudio;

impl DesktopStudio {
    /// The device is there to get a command.
    pub(super) fn reaches_device(&self, device_id: &str) -> bool {
        self.connect_devices.peek().iter().any(|d| d.device_id == device_id)
    }

    /// The song plays on a device that cannot be reached. Then nothing is decided about it.
    pub(super) fn says_device_is_away(self, player: PlayerContext, track: &PlayerTrack) -> bool {
        let Some(device) = player.waits_for_device_of(track) else {
            return false;
        };
        let t = self.settings_translator();
        self.notices.show(t.player_connect_not_reached(&device));
        true
    }

    /// Control stays with the chosen device while it is away, and ends if it does not come back.
    pub(super) fn wait_for_controlled_device(
        &mut self,
        player: PlayerContext,
        connected: bool,
        device_break: &mut DeviceBreak,
    ) {
        let mut state = player.state_signal();
        if !connected {
            device_break.reset();
        } else if device_break.missing(ui::monotonic_ms()) {
            let device = state.peek().remote_device_name.clone().unwrap_or_default();
            device_break.reset();
            self.exit_remote_control_mode(player, true);
            let t = self.settings_translator();
            self.notices.show(t.player_connect_lost(&device));
            return;
        }
        if !state.peek().remote_away {
            state.write().remote_away = true;
            self.push_mini_snapshot(player);
        }
    }

    /// Removes copies of one song, the last one first, so that no position moves under the next
    /// command. If the device is not reached, the Drop of the song does not count either.
    pub(super) fn remove_remote_rows(
        mut self,
        player: PlayerContext,
        target_id: String,
        rows: Vec<usize>,
    ) {
        let Some((core, &row)) = self.core.peek().clone().zip(rows.first()) else {
            return;
        };
        let song_id = player.state_signal().peek().song_in_row(row);
        let commands: Vec<_> = rows
            .into_iter()
            .rev()
            .map(|row| ConnectCommandDto::RemoveFromQueue {
                index: self.remote_index_for_row(&target_id, row),
                song_id: song_id.clone(),
            })
            .collect();
        spawn(async move {
            for command in commands {
                if core.connect_send_command(target_id.clone(), command).await.is_err() {
                    if self.is_current_core(&core) {
                        self.removal_not_sent(player, song_id.as_deref().unwrap_or_default());
                    }
                    return;
                }
            }
        });
    }

    fn removal_not_sent(&mut self, player: PlayerContext, song_id: &str) {
        let waiting = self.pending_drops.peek().find(song_id).cloned();
        if let Some(item) = waiting {
            self.undo.withdraw(&item.undo_key());
            self.pending_drops.write().show(&item);
        }
        let device = player.state_signal().peek().remote_device_name.clone();
        let t = self.settings_translator();
        self.notices.show(t.player_connect_not_reached(device.unwrap_or_default()));
        self.push_mini_snapshot(player);
    }

    /// Undo brings a song back as the next one on the device it left.
    pub(super) fn bring_back(
        self,
        core: Arc<SoulbeetCore>,
        track: PlayerTrack,
        device: OtherDevice,
    ) {
        let reached = self.reaches_device(&device.id) && !core.is_offline_only();
        spawn(async move {
            let command = ConnectCommandDto::EnqueueNext { song_ids: vec![track.id] };
            let sent = reached && core.connect_send_command(device.id, command).await.is_ok();
            if !self.is_current_core(&core) {
                return;
            }
            let t = self.settings_translator();
            self.notices.show(if sent {
                t.undo_restored(&track.title)
            } else {
                t.undo_restore_failed(&track.title, &device.name)
            });
        });
    }
}
