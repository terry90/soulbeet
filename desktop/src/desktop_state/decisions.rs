//! What the listener decides about a song: Drop, Keep, the heart and Remove.

use std::sync::atomic::Ordering;
use std::sync::Arc;
use client_core::models::OutboxMutation;
use client_core::SoulbeetCore;
use dioxus::prelude::*;
use ui::{
    keep_failed, kept_notice, kept_words, known_guard_preview, song_ids, DecisionSong,
    PendingDropItem, PlayerContext, PlayerState, PlayerTrack, Removal, SongDecision,
};

use super::{discard_error, spawn_studio_task, DesktopStudio, SavedLocalPlayerState};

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
        let undoes = decision.keeps()
            && self.undo.is_open(&PendingDropItem::from(&track).undo_key());
        if !undoes && !self.decisions.takes(&ids, decision) {
            return;
        }
        match decision {
            SongDecision::Drop if track.waits_for_decision() => self.drop_pick(player, track),
            SongDecision::Drop | SongDecision::Remove | SongDecision::RemoveFromMix => {
                self.ask_to_remove(track)
            }
            SongDecision::Keep | SongDecision::FavoriteAndKeep | SongDecision::AddToLibrary => {
                self.keep_pick(player, track, decision)
            }
            SongDecision::Favorite(true) if track.is_discovery => {
                self.keep_pick(player, track, decision)
            }
            SongDecision::Favorite(on) => self.star_track(player, track, on),
            SongDecision::Radio => self.start_local_radio(player, track),
        }
    }

    /// Keeps a song that is not in the library yet, with a heart also as a favorite. Without a
    /// connection the decision waits on this computer and counts all the same.
    fn keep_pick(&mut self, player: PlayerContext, track: PlayerTrack, decision: SongDecision) {
        let item = PendingDropItem::from(&track);
        if self.pending_drops.peek().waits(&item) && !self.undo.undo(&item.undo_key()) {
            return;
        }
        let Some(core) = self.core.peek().clone() else {
            return;
        };
        let favorite = decision.is_a_heart();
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
                let words = keep_failed(t, &track, &reason);
                studio.tell_outcome(vec![track.id], words, true);
                return;
            }
            studio.show_kept(player, &track, favorite);
            studio.decisions.end_kept(&ids);
            match kept_notice(t, &track, favorite) {
                Some(notice) => studio.tell_outcome(vec![track.id], notice.to_string(), false),
                None => studio.decisions.say(kept_words(t, favorite)),
            }
            studio.finish_curation(&core).await;
        });
    }

    /// Sends what waits on this computer. What the server will not take is taken back here as well,
    /// however long ago it was. True if there was something.
    pub(super) async fn send_outbox(&mut self, core: &Arc<SoulbeetCore>) -> bool {
        self.drain_outbox(core).await;
        self.tell_refused_changes(core).await
    }

    pub(super) async fn drain_outbox(&mut self, core: &Arc<SoulbeetCore>) {
        if let Err(err) = core.drain_outbox().await {
            tracing::warn!("outbox drain failed: {err}");
        }
        if self.is_current_core(core) {
            self.refresh_outbox_counts().await;
        }
    }

    /// Only what the decision had changed. Stars and a heart from a later moment stay. `pick` is the
    /// song if it waits in Discovery again.
    pub(super) fn show_given_back(
        &mut self,
        player: PlayerContext,
        song_id: &str,
        pick: Option<&PlayerTrack>,
        starred: Option<bool>,
    ) {
        let discovery_id = pick.and_then(|pick| pick.discovery_track_id.as_deref());
        self.change_players(player, |state| {
            if let Some(pick) = pick {
                state.restore_discovery_state(
                    song_id,
                    discovery_id,
                    pick.days_remaining,
                    pick.is_seasonal,
                );
            }
            if starred.is_some() {
                state.apply_curation_update(song_id, starred, None, false);
            }
        });
        self.change_inspected(&song_ids(discovery_id, song_id), |shown| {
            if let Some(pick) = pick {
                shown.is_discovery = true;
                shown.is_seasonal = pick.is_seasonal;
                shown.discovery_track_id = pick.discovery_track_id.clone();
                shown.days_remaining = pick.days_remaining;
            }
            shown.starred = starred.unwrap_or(shown.starred);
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
        self.change_inspected(&song_ids(pick, &track.id), |shown| {
            shown.is_discovery = false;
            shown.discovery_track_id = None;
            shown.days_remaining = None;
            shown.starred |= favorite;
        });
        self.push_mini_snapshot(player);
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
        self.change_saved_player(|saved| saved.take_out(song_id));
    }

    /// A load on its way, or a song that mpv holds, belongs to the song that stood here before.
    pub(super) fn change_saved_player(&mut self, change: impl FnOnce(&mut SavedLocalPlayerState)) {
        let mut saved = self.saved_local_player.write();
        let Some(saved) = saved.as_mut() else {
            return;
        };
        let before = saved.state.current_track.as_ref().map(|track| track.id.clone());
        change(saved);
        if saved.state.current_track.as_ref().map(|track| &track.id) != before.as_ref() {
            self.load_gen.peek().fetch_add(1, Ordering::SeqCst);
        }
    }

    fn change_inspected(&mut self, ids: &[String], change: impl FnOnce(&mut PlayerTrack)) {
        let mut inspected = self.inspected_track.write();
        if let Some(shown) = inspected.as_mut().filter(|t| DecisionSong::from(&**t).is(ids)) {
            change(shown);
        }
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

    /// For a library song the delete guard asks first, and allows nothing while it still loads. A
    /// seasonal song needs no check and can also go without a connection.
    fn ask_to_remove(&mut self, track: PlayerTrack) {
        if track.id.is_empty()
            || self.decisions.is_locked()
            || self.pending_drops.peek().waits(&PendingDropItem::from(&track))
        {
            return;
        }
        self.guard_modal_track.set(Some(track.clone()));
        match known_guard_preview(&track) {
            Some(known) => self.guard_modal_found.set(Some(known)),
            None => self.check_for_dialog(track.id),
        }
    }
}

#[cfg(test)]
mod tests;
