//! Songs that play on another device while this app controls it.

use std::sync::Arc;

use client_core::models::ConnectCommandDto;
use client_core::SoulbeetCore;
use dioxus::prelude::*;
use ui::{OtherDevice, PlayerContext, PlayerTrack};

use super::DesktopStudio;

impl DesktopStudio {
    /// The device is there to get a command.
    pub(super) fn reaches_device(&self, device_id: &str) -> bool {
        self.connect_devices.peek().iter().any(|d| d.device_id == device_id)
    }

    /// Removes copies of one song, the last one first, so that no position moves under the next
    /// command.
    pub(super) fn remove_remote_rows(
        self,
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
                    return;
                }
            }
        });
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
