//! What the listener decides about a song: Drop, Keep, the heart and Remove.

use client_core::models::OutboxMutation;
use client_core::SoulbeetCore;
use dioxus::prelude::*;
use ui::{
    song_ids, DecisionSong, PendingDropItem, PlayerContext, PlayerState, PlayerTrack, Removal,
    SongDecision,
};

use super::{discard_error, fail_closed_guard_preview, spawn_studio_task, DesktopStudio};

impl DesktopStudio {
    /// Every button, key and menu entry that decides about a song ends here.
    pub fn decide(&mut self, player: PlayerContext, track: PlayerTrack, decision: SongDecision) {
        if self.says_device_is_away(player, &track) {
            return;
        }
        match decision {
            SongDecision::Drop if track.is_discovery => self.drop_pick(player, track),
            SongDecision::Drop | SongDecision::Remove => self.ask_to_remove(track),
            SongDecision::Keep => self.keep_pick(player, track, false),
            SongDecision::FavoriteAndKeep => self.keep_pick(player, track, true),
            SongDecision::Favorite(true) if track.is_discovery => {
                self.keep_pick(player, track, true)
            }
            SongDecision::Favorite(on) => self.star_track(player, track, on),
            SongDecision::Radio => self.start_local_radio(player, track),
        }
    }

    /// Keeps a Discovery song, `favorite` also as a favorite. Without a connection the decision
    /// waits on this computer and counts all the same.
    fn keep_pick(&mut self, player: PlayerContext, track: PlayerTrack, favorite: bool) {
        let item = PendingDropItem::from(&track);
        if self.pending_drops.peek().waits(&item) && !self.undo.undo(&item.undo_key()) {
            return;
        }
        let Some(core) = self.core.peek().clone() else {
            return;
        };
        let decision = if favorite {
            SongDecision::FavoriteAndKeep
        } else {
            SongDecision::Keep
        };
        let ids = song_ids(track.discovery_track_id.as_deref(), &track.id);
        if !self.decisions.begin(&ids, decision) {
            return;
        }
        let mut studio = *self;
        spawn_studio_task(self.core, async move {
            let song_id = track.id.clone();
            let discovery_track_id = track.discovery_track_id.clone();
            let saved = core
                .enqueue_mutation(if favorite {
                    OutboxMutation::Star {
                        song_id,
                        starred: true,
                        discovery_track_id,
                    }
                } else {
                    OutboxMutation::Keep {
                        song_id,
                        discovery_track_id,
                        target_folder_id: None,
                    }
                })
                .await;
            if !studio.is_current_core(&core) {
                return;
            }
            let t = studio.settings_translator();
            let seq = match saved {
                Ok(seq) => seq,
                Err(err) => {
                    studio.decisions.end_refused(&ids);
                    let reason = discard_error(t, &err);
                    studio.notices.show(t.player_keep_failed(&track.title, &reason));
                    return;
                }
            };
            studio.show_kept(player, &track, favorite);
            studio.decisions.end_kept(&ids);
            studio.decisions.say(if favorite { t.player_favorited() } else { t.player_kept() });
            studio.finish_curation(&core).await;
            if was_refused(&core, seq).await && studio.is_current_core(&core) {
                studio.give_back(player, &track);
                let reason = t.errors_try_again();
                studio.notices.show(t.player_keep_failed(&track.title, reason));
            }
        });
    }

    /// The song is a library song now, everywhere it is shown.
    fn show_kept(&mut self, player: PlayerContext, track: &PlayerTrack, favorite: bool) {
        let pick = track.discovery_track_id.as_deref();
        self.change_players(player, |state| {
            for id in song_ids(pick, &track.id) {
                state.apply_curation_update(&id, favorite.then_some(true), None, true);
            }
            state.finalize_promoted_discovery(&track.id, pick);
        });
        self.change_inspected(track, |shown| {
            shown.is_discovery = false;
            shown.discovery_track_id = None;
            shown.days_remaining = None;
            shown.starred |= favorite;
        });
        self.push_mini_snapshot(player);
    }

    /// The server refused to keep the song, so it waits for its decision again.
    fn give_back(&mut self, player: PlayerContext, track: &PlayerTrack) {
        let ids = song_ids(track.discovery_track_id.as_deref(), &track.id);
        self.change_players(player, |state| {
            state.apply_curation_update(&track.id, Some(track.starred), None, false);
            state.restore_discovery_state(
                &track.id,
                track.discovery_track_id.as_deref(),
                track.days_remaining,
            );
        });
        self.change_inspected(track, |shown| *shown = track.clone());
        self.push_mini_snapshot(player);
        self.decisions.end_refused(&ids);
    }

    /// A decision counts in the player, and in the one that waits while a device is controlled.
    pub(super) fn change_players(&mut self, player: PlayerContext, change: impl Fn(&mut PlayerState)) {
        change(&mut player.state_signal().write());
        if let Some(saved) = self.saved_local_player.write().as_mut() {
            change(&mut saved.state);
        }
    }

    /// A dropped song leaves the player that waits, also when it is the current one there.
    pub(super) fn take_out_of_saved_player(&mut self, song_id: &str) {
        if let Some(saved) = self.saved_local_player.write().as_mut() {
            if let Some(command) = saved.state.without_dropped(song_id) {
                let (position, duration) = (&mut saved.position_secs, &mut saved.duration_secs);
                saved.state.apply_local_command(&command, position, duration);
            }
        }
    }

    fn change_inspected(&mut self, track: &PlayerTrack, change: impl FnOnce(&mut PlayerTrack)) {
        let ids = song_ids(track.discovery_track_id.as_deref(), &track.id);
        let mut inspected = self.inspected_track.write();
        if let Some(shown) = inspected.as_mut().filter(|t| DecisionSong::from(&**t).is(&ids)) {
            change(shown);
        }
    }

    fn star_track(&mut self, player: PlayerContext, track: PlayerTrack, starred: bool) {
        let Some(core) = self.core.peek().clone().filter(|_| !track.id.is_empty()) else {
            return;
        };
        self.show_star(player, &track, starred);
        let mut studio = *self;
        spawn_studio_task(self.core, async move {
            let saved = core
                .enqueue_mutation(OutboxMutation::Star {
                    song_id: track.id.clone(),
                    starred,
                    discovery_track_id: track.discovery_track_id.clone(),
                })
                .await;
            if !studio.is_current_core(&core) {
                return;
            }
            let t = studio.settings_translator();
            if let Err(err) = saved {
                studio.show_star(player, &track, !starred);
                let reason = discard_error(t, &err);
                studio.notices.show(t.player_favorite_failed(&track.title, &reason));
                return;
            }
            if starred {
                studio.decisions.say(t.player_favorited());
            }
            studio.finish_curation(&core).await;
        });
    }

    fn show_star(&mut self, player: PlayerContext, track: &PlayerTrack, starred: bool) {
        self.change_players(player, |state| {
            state.apply_curation_update(&track.id, Some(starred), None, false);
        });
        self.change_inspected(track, |shown| shown.starred = starred);
        self.push_mini_snapshot(player);
    }

    /// A Discovery song leaves at once and can be brought back for five seconds.
    fn drop_pick(&mut self, player: PlayerContext, track: PlayerTrack) {
        let ids = song_ids(track.discovery_track_id.as_deref(), &track.id);
        // A second press must not cut short the time to undo the first.
        if !self.pending_drops.peek().waits(&PendingDropItem::from(&track))
            && self.decisions.begin(&ids, SongDecision::Drop)
        {
            self.remove_with_undo(player, track, Removal::Drop);
        }
    }

    /// For a library song the delete guard asks first, and allows nothing while it still loads.
    fn ask_to_remove(&mut self, track: PlayerTrack) {
        if track.id.is_empty()
            || self.decisions.is_locked()
            || self.pending_drops.peek().waits(&PendingDropItem::from(&track))
        {
            return;
        }
        let checking = self.settings_translator().guard_inspecting_protection();
        self.guard_preview.set(Some(fail_closed_guard_preview(
            track.id.clone(),
            checking.into(),
        )));
        self.guard_modal_track.set(Some(track.clone()));
        self.audit_delete_guard(track.id);
    }
}

/// The server refused the change for good. Without an answer it is still on its way.
async fn was_refused(core: &SoulbeetCore, seq: i64) -> bool {
    let refused = core.dead_letter_outbox().await;
    refused.is_ok_and(|rows| rows.iter().any(|row| row.seq == seq))
}
