//! Songs that play on another device while this app controls it.

use client_core::models::ConnectCommandDto;
use dioxus::prelude::*;
use ui::PlayerContext;

use super::DesktopStudio;

impl DesktopStudio {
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
}
