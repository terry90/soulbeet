//! How this app takes part when the music moves to another device or comes back. The rules are in
//! `ui::MoveMusic`.

use std::sync::atomic::Ordering;

use chrono::Utc;
use client_core::models::ConnectCommandDto;
use dioxus::prelude::*;
use shared::client::{ConnectClientMessage, ConnectDevice, DevicePlatform, PlaybackSnapshot};
use shared::device_move::MoveEnd;
use ui::{DeviceMoves, MoveHost, PlaybackStatus, PlayerContext, PlayerState, TakenMusic};

use super::{
    apply_connect_command, core_snapshot_to_shared, resolve_transfer_snapshot,
    shared_snapshot_to_core, DesktopStudio,
};
use crate::audio_mpv::MpvCommand;

#[derive(Clone, Copy)]
pub struct App {
    pub studio: DesktopStudio,
    pub player: PlayerContext,
}

impl DesktopStudio {
    /// The same words as in the big window.
    pub(super) fn music_place(&self, state: &PlayerState, locale: ui::Locale) -> ui::MusicPlace {
        let devices = self.connect_devices.peek();
        let config = self.config.peek();
        let names = ui::DeviceNames::new(&self.device_moves.known(), &devices, &config.device_id);
        let elsewhere = state.remote_device_id.clone().map(|id| ui::Elsewhere {
            name: names.of(&id, state.remote_device_name.as_deref().unwrap_or_default()),
            id,
            platform: state.remote_device_platform.unwrap_or(DevicePlatform::Web),
            playing: state.status.is_playing(),
            away: state.remote_away,
        });
        ui::Shown {
            this: ui::ThisDevice::Computer,
            own_name: &config.device_name,
            names: &names,
            elsewhere: elsewhere.as_ref(),
            open: self.device_moves.peek().as_ref(),
            has_music: state.song_to_move().is_some(),
            playing: state.status.is_playing(),
        }
        .place(ui::Translator(locale), &devices)
    }

    /// This app as one end of a move.
    pub fn moving(self, player: PlayerContext) -> App {
        App { studio: self, player }
    }
}

impl MoveHost for App {
    fn moves(&self) -> DeviceMoves {
        self.studio.device_moves
    }

    fn player(&self) -> PlayerContext {
        self.player
    }

    fn here(&self) -> String {
        self.studio.config.peek().device_id.clone()
    }

    fn devices(&self) -> Vec<ConnectDevice> {
        self.studio.connect_devices.peek().clone()
    }

    fn controlled(&self) -> Option<String> {
        self.studio.controlled_device_id.peek().clone()
    }

    fn is_connected(&self) -> bool {
        self.studio.core.peek().as_ref().is_some_and(|core| !core.is_offline_only())
    }

    fn music_now(&self) -> PlaybackSnapshot {
        let controlled = self.controlled();
        let mut snapshot = resolve_transfer_snapshot(
            &self.studio.connect_devices.peek(),
            controlled.as_deref(),
            &self.player.state_signal().peek(),
            *self.player.position_signal().peek(),
            *self.player.duration_signal().peek(),
            Utc::now().timestamp_millis(),
        );
        if controlled.is_none() {
            let scrobbler = self.studio.scrobbler.peek();
            snapshot.active_play = scrobbler.active_for(snapshot.song_id.as_deref());
        }
        core_snapshot_to_shared(&snapshot)
    }

    fn own_music(&self) -> PlaybackSnapshot {
        core_snapshot_to_shared(&self.studio.own_snapshot(self.player))
    }

    fn pause_here(&self) {
        let (mut studio, player) = (self.studio, self.player);
        // The play so far goes with the music, so its clock stops before the music is copied.
        studio.tick_play(player, false, *player.duration_signal().peek());
        studio.load_gen.peek().fetch_add(1, Ordering::SeqCst);
        // Whatever was still being loaded here must not start over the move.
        studio.connect_cmd_gen.peek().fetch_add(1, Ordering::SeqCst);
        studio.resume_on_endless_append.set(false);
        studio.send_mpv(MpvCommand::Pause);
        let mut state = player.state_signal();
        if state.peek().status.is_active() {
            state.write().status = PlaybackStatus::Paused;
        }
        if let Ok(mut controls) = studio.media_controls.peek().lock() {
            controls.update_playback(&PlaybackStatus::Paused, *player.position_signal().peek());
        }
        studio.checkpoint_session(player, false);
        studio.push_mini_snapshot(player);
    }

    fn send(&self, id: String, message: ConnectClientMessage) {
        let moves = self.moves();
        let Some(core) = self.studio.core.peek().clone() else {
            return moves.unanswered(&id);
        };
        // The others hear that this app is silent before they hear about the move.
        let paused = (self.controlled().is_none()).then(|| self.studio.own_snapshot(self.player));
        moves.keep_running(async move {
            let sent = match message {
                ConnectClientMessage::TransferTo { target_device_id, snapshot, move_id } => {
                    if let Some(paused) = paused {
                        let _ = core.connect_update_state(paused).await;
                    }
                    let snapshot = shared_snapshot_to_core(&snapshot);
                    core.connect_transfer_playback_to(target_device_id, snapshot, move_id).await
                }
                _ => core.connect_claim_active().await,
            };
            if let Err(err) = sent {
                tracing::debug!("The other devices were not told about a move: {err}");
                moves.unanswered(&id);
            }
        });
    }

    fn control(&self, device_id: &str) {
        let mut studio = self.studio;
        self.moves().forget();
        studio.left_devices.write().clear();
        let devices = self.devices();
        studio.enter_remote_control_mode(self.player, device_id.to_string(), &devices);
    }

    fn let_go(&self) {
        let mut studio = self.studio;
        studio.set_controlled_device(self.player, None);
    }

    fn play_there(&self, device: &MoveEnd) {
        let Some(core) = self.studio.core.peek().clone() else {
            return;
        };
        let (host, device) = (*self, device.clone());
        self.moves().keep_running(async move {
            let id = device.device_id.clone();
            if core.connect_send_command(id, ConnectCommandDto::Play).await.is_err() {
                host.says_not_reached(&device.name);
            }
        });
    }

    fn keep_out(&self) {
        let mut left_devices = self.studio.left_devices;
        left_devices.write().leave(&self.devices(), &self.here(), self.controlled().as_deref());
    }

    fn take_music(&self, from_device_id: String, shown: PlaybackSnapshot) {
        let mut studio = self.studio;
        let was_away = self.player.state_signal().peek().remote_away;
        let music = if was_away {
            let device = studio.last_seen_device.peek().clone();
            // The device may not have heard of it.
            let dropped = studio.saved_local_player.peek().as_ref().map(|saved| saved.gone_before.since());
            device.filter(|device| device.device_id == from_device_id).and_then(|device| {
                ui::last_seen_music(
                    &device,
                    *self.player.position_signal().peek(),
                    Utc::now().timestamp_millis(),
                    &studio.pending_drops.peek(),
                    &dropped.unwrap_or_default(),
                )
            })
        } else {
            Some(shown)
        };
        studio.leave_control(self.player);
        let Some((core, music)) = studio.core.peek().clone().zip(music) else {
            let t = studio.settings_translator();
            studio.notices.show(t.player_connect_back_here().to_string());
            return;
        };
        if was_away {
            studio.taken_music.set(Some(TakenMusic::from_device(&from_device_id, &music)));
        }
        let command = ConnectCommandDto::TransferPlayback {
            from_device_id,
            snapshot: shared_snapshot_to_core(&music),
            move_id: None,
        };
        let generation = studio.connect_gen.peek().load(Ordering::SeqCst);
        apply_connect_command(studio, self.player, core, generation, command);
    }

    fn says_not_reached(&self, device: &str) {
        let t = self.studio.settings_translator();
        self.studio.notices.show(t.player_connect_not_reached(device));
    }
}

#[cfg(test)]
mod tests;
