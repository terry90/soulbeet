//! What the listener decides about a song: Drop, Keep, the heart and Remove.

use std::sync::Arc;

use client_core::models::{OutboxMutation, RefusedDecision};
use client_core::SoulbeetCore;
use dioxus::prelude::*;
use ui::{
    song_ids, DecisionSong, PendingDropItem, PlayerContext, PlayerTrack, Removal, SongDecision,
};

use super::{
    compute_discovery_days_remaining, discard_error, spawn_studio_task, DesktopStudio,
};

impl DesktopStudio {
    /// Every button, key and menu entry that decides about a song ends here, also from the mini
    /// player, whose window has no lock of its own.
    pub fn decide(&mut self, player: PlayerContext, track: PlayerTrack, decision: SongDecision) {
        if !DecisionSong::from(&track).is_ready() {
            self.notices.show(self.settings_translator().discover_preview_pending().to_string());
            return;
        }
        if self.says_device_is_away(player, &track) {
            return;
        }
        let ids = song_ids(track.discovery_track_id.as_deref(), &track.id);
        // Keeping a song that was just dropped takes the Drop back first.
        let undoes = matches!(decision, SongDecision::Keep | SongDecision::FavoriteAndKeep)
            && self.undo.is_open(&PendingDropItem::from(&track).undo_key());
        if !undoes && !self.decisions.takes(&ids, decision) {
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
            if let Err(err) = saved {
                studio.decisions.end_refused(&ids);
                let reason = discard_error(t, &err);
                studio.notices.show(t.player_keep_failed(&track.title, &reason));
                return;
            }
            studio.show_kept(player, &track, favorite);
            studio.decisions.end_kept(&ids);
            studio.decisions.say(if favorite { t.player_favorited() } else { t.player_kept() });
            studio.finish_curation(&core).await;
        });
    }

    /// Sends what waits on this computer. A Keep or a heart that the server will not take is taken
    /// back here as well, however long ago it was. True if there was one.
    pub(super) async fn send_outbox(&mut self, core: &Arc<SoulbeetCore>) -> bool {
        self.drain_outbox(core).await;
        self.take_refused(core).await
    }

    pub(super) async fn drain_outbox(&mut self, core: &Arc<SoulbeetCore>) {
        if let Err(err) = core.drain_outbox().await {
            tracing::warn!("outbox drain failed: {err}");
        }
        if self.is_current_core(core) {
            self.refresh_outbox_counts().await;
        }
    }

    /// The core has given the refused songs back already. The lists, the player and the details
    /// follow, with one message.
    pub(super) async fn take_refused(&mut self, core: &Arc<SoulbeetCore>) -> bool {
        if !self.is_current_core(core) {
            return false;
        }
        let refused = core.take_refused_decisions().await.unwrap_or_else(|err| {
            tracing::warn!("refused decisions could not be read: {err}");
            Vec::new()
        });
        let picks = if refused.is_empty() {
            Vec::new()
        } else {
            core.list_discovery_triage(true).await.unwrap_or_default()
        };
        if refused.is_empty() || !self.is_current_core(core) {
            return false;
        }
        let player = self.player();
        for one in &refused {
            let ids = song_ids(one.discovery_track_id.as_deref(), &one.song_id);
            let pick = picks.iter().find(|pick| {
                ids.contains(&pick.id) || pick.song_id.as_ref().is_some_and(|id| ids.contains(id))
            });
            self.show_given_back(player, one, pick.and_then(compute_discovery_days_remaining));
            self.decisions.end_refused(&ids);
        }
        self.push_mini_snapshot(player);
        self.bump_library();
        let t = self.settings_translator();
        self.notices.show(match refused.as_slice() {
            [one] if one.kept => t.player_keep_failed(&one.title, t.errors_try_again()),
            [one] => t.player_favorite_failed(&one.title, t.errors_try_again()),
            _ => t.player_decisions_failed().to_string(),
        });
        true
    }

    /// Only what the decision had changed. Stars and a heart from a later moment stay.
    fn show_given_back(
        &mut self,
        player: PlayerContext,
        one: &RefusedDecision,
        days_remaining: Option<u32>,
    ) {
        let pick = one.discovery_track_id.as_deref();
        {
            let mut state = player.state_signal();
            let mut state = state.write();
            if one.waits_again {
                state.restore_discovery_state(&one.song_id, pick, days_remaining);
            }
            if one.starred.is_some() {
                state.apply_curation_update(&one.song_id, one.starred, None, false);
            }
        }
        self.change_inspected(&song_ids(pick, &one.song_id), |shown| {
            if one.waits_again {
                shown.is_discovery = true;
                shown.discovery_track_id = one.discovery_track_id.clone();
                shown.days_remaining = days_remaining;
            }
            shown.starred = one.starred.unwrap_or(shown.starred);
        });
    }

    /// The song is a library song now, everywhere it is shown.
    fn show_kept(&mut self, player: PlayerContext, track: &PlayerTrack, favorite: bool) {
        let pick = track.discovery_track_id.as_deref();
        {
            let mut state = player.state_signal();
            let mut state = state.write();
            for id in song_ids(pick, &track.id) {
                state.apply_curation_update(&id, favorite.then_some(true), None, true);
            }
            state.finalize_promoted_discovery(&track.id, pick);
        }
        self.change_inspected(&song_ids(pick, &track.id), |shown| {
            shown.is_discovery = false;
            shown.discovery_track_id = None;
            shown.days_remaining = None;
            shown.starred |= favorite;
        });
        self.push_mini_snapshot(player);
    }

    fn change_inspected(&mut self, ids: &[String], change: impl FnOnce(&mut PlayerTrack)) {
        let mut inspected = self.inspected_track.write();
        if let Some(shown) = inspected.as_mut().filter(|t| DecisionSong::from(&**t).is(ids)) {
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
        player
            .state_signal()
            .write()
            .apply_curation_update(&track.id, Some(starred), None, false);
        let ids = song_ids(track.discovery_track_id.as_deref(), &track.id);
        self.change_inspected(&ids, |shown| shown.starred = starred);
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
        if track.id.is_empty() || self.pending_drops.peek().waits(&PendingDropItem::from(&track)) {
            return;
        }
        self.guard_modal_track.set(Some(track.clone()));
        self.audit_delete_guard(track.id);
    }
}

#[cfg(test)]
mod tests;
