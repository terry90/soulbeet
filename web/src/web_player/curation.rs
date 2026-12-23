//! Track and album curation mutations (`keep_track`, `star_track`, `rate_track`,
//! `drop_track`, delete guard modals, and pending-drop queue operations) on `WebStudioContext`.

use dioxus::logger::tracing::warn;
use dioxus::prelude::*;
use futures::future::{join_all, select, Either};
use shared::client::{
    CurationAction, DropAlbumRequest, DropTrackRequest, KeepTrackRequest, RateTrackRequest,
    StarTrackRequest,
};
use soulbeet_i18n::Translator;
use ui::{
    classify_album_guard_mode, classify_guard_mode, current_translator, failure_reason,
    friendly_error, not_removed_notice, still_in_library, AlbumDeletion, AlbumGuardModalMode, Auth,
    GuardModalMode, Notices, PendingDropItem, PlayerContext, PlayerTrack, QueueCut, Removal,
    SongRemovals,
};

use super::studio_context::WebStudioContext;
use super::triage::{drop_standing, DropStanding};
use super::types::{triage_guard_keys, GuardModalState};
use super::waiting_removals;

fn drop_request(item: &PendingDropItem, removal: Removal) -> DropTrackRequest {
    DropTrackRequest {
        song_id: item.song_id.clone(),
        discovery_track_id: item.discovery_track_id.clone(),
        confirm_delete: removal == Removal::Delete,
        reason: None,
    }
}

fn hide_requests(item: &PendingDropItem) -> (StarTrackRequest, RateTrackRequest) {
    let star = StarTrackRequest {
        song_id: item.song_id.clone(),
        starred: false,
        discovery_track_id: None,
    };
    let rate = RateTrackRequest {
        song_id: item.song_id.clone(),
        rating: 1,
        discovery_track_id: None,
    };
    (star, rate)
}

/// The server was not reached or the session ended, so it said nothing about the song itself.
fn may_still_arrive(error: &ServerFnError) -> bool {
    match error {
        ServerFnError::Request(_) => true,
        ServerFnError::ServerError { code, .. } => matches!(code, 401 | 429 | 502 | 503 | 504),
        _ => false,
    }
}

/// Whether the server still has a song that was to be deleted. None if it cannot tell now.
async fn server_still_has(auth: Auth, song_id: &str) -> Option<bool> {
    match &auth.call(api::curation_guard_preview(song_id.to_string())).await {
        Ok(preview) => still_in_library(Ok(preview)),
        Err(ServerFnError::ServerError { details, .. }) => still_in_library(Err(details.as_ref())),
        Err(_) => None,
    }
}

impl WebStudioContext {
    pub fn keep_track(&mut self, auth: Auth, player: PlayerContext, track: PlayerTrack) {
        match self.drop_standing(&track) {
            DropStanding::None => {}
            DropStanding::Undoable(key) if self.undo.undo(&key) => {}
            DropStanding::Undoable(_) | DropStanding::Sent => return,
        }
        let mut studio = *self;
        let title = track.title.clone();
        let disc_id = track.discovery_track_id.clone();
        let orig_song_id = track.id.clone();
        let prev_is_discovery = track.is_discovery;
        let prev_days_remaining = track.days_remaining;
        let guard_keys = triage_guard_keys(disc_id.as_deref(), &orig_song_id);

        // Synchronous dual-key in-flight guard blocks rapid double-clicks across surfaces
        if guard_keys
            .iter()
            .any(|k| self.in_flight_triage.peek().contains(k))
        {
            return;
        }
        if !guard_keys.is_empty() {
            let mut in_flight = self.in_flight_triage.write();
            for key in &guard_keys {
                in_flight.insert(key.clone());
            }
        }
        {
            let mut kept = self.optimistic_kept.write();
            for key in &guard_keys {
                kept.insert(key.clone());
            }
        }

        // Immediate optimistic UI update (0ms card removal; never stamps fake star ratings!)
        // Preserve `discovery_track_id` until server confirmation so rollback can always match.
        if !orig_song_id.is_empty() {
            player.state_signal().write().apply_curation_update(
                &orig_song_id,
                None,
                None,
                true,
            );
            self.record_curation_override_with_discovery(
                &orig_song_id,
                None,
                None,
                Some(false),
            );
        }
        if let Some(ref did) = disc_id {
            if !did.is_empty() && *did != orig_song_id {
                player
                    .state_signal()
                    .write()
                    .apply_curation_update(did, None, None, true);
            }
        }
        {
            let mut inspected = self.inspected_track.write();
            if let Some(t) = inspected.as_mut() {
                let matches = (!orig_song_id.is_empty() && t.id == orig_song_id)
                    || (disc_id.is_some() && t.discovery_track_id == disc_id);
                if matches {
                    t.is_discovery = false;
                    t.days_remaining = None;
                }
            }
        }

        let req = KeepTrackRequest {
            song_id: orig_song_id.clone(),
            discovery_track_id: disc_id.clone(),
            target_folder_id: None,
        };

        spawn(async move {
            match auth.call(api::curation_keep(req)).await {
                Ok(res) => {
                    let effective_id = if !res.song_id.is_empty() {
                        res.song_id.clone()
                    } else if !orig_song_id.is_empty() {
                        orig_song_id.clone()
                    } else {
                        disc_id.clone().unwrap_or_default()
                    };
                    if !effective_id.is_empty() {
                        player.state_signal().write().apply_curation_update(
                            &effective_id,
                            None,
                            None,
                            true,
                        );
                        studio.record_curation_override_with_discovery(
                            &effective_id,
                            None,
                            None,
                            Some(false),
                        );
                    }
                    {
                        let mut st = player.state_signal();
                        let mut w = st.write();
                        w.finalize_promoted_discovery(&effective_id, disc_id.as_deref());
                        if !orig_song_id.is_empty() && orig_song_id != effective_id {
                            w.finalize_promoted_discovery(&orig_song_id, disc_id.as_deref());
                        }
                    }
                    studio.finalize_inspected_promoted_discovery(
                        &effective_id,
                        &orig_song_id,
                        disc_id.as_deref(),
                    );
                    studio.prune_triage_entry(&effective_id, disc_id.as_deref());
                    {
                        let mut kept = studio.optimistic_kept.write();
                        for key in &guard_keys {
                            kept.remove(key);
                        }
                        kept.remove(&effective_id);
                    }
                    if !guard_keys.is_empty() {
                        let mut in_flight = studio.in_flight_triage.write();
                        for key in &guard_keys {
                            in_flight.remove(key);
                        }
                    }
                    if res.archival_upgrade_queued {
                        studio.show_toast(format!(
                            "Kept \"{title}\" in library · archival FLAC upgrade queued"
                        ));
                    } else {
                        studio.show_toast(format!("Kept \"{title}\" in permanent library"));
                    }
                }
                Err(e) => {
                    {
                        let mut kept = studio.optimistic_kept.write();
                        for key in &guard_keys {
                            kept.remove(key);
                        }
                    }
                    if !guard_keys.is_empty() {
                        let mut in_flight = studio.in_flight_triage.write();
                        for key in &guard_keys {
                            in_flight.remove(key);
                        }
                    }
                    if prev_is_discovery {
                        if !orig_song_id.is_empty() {
                            studio.record_curation_override_with_discovery(
                                &orig_song_id,
                                None,
                                None,
                                Some(true),
                            );
                        }
                        player.state_signal().write().restore_discovery_state(
                            &orig_song_id,
                            disc_id.as_deref(),
                            prev_days_remaining,
                        );
                        let mut inspected = studio.inspected_track.write();
                        if let Some(t) = inspected.as_mut() {
                            let matches = (!orig_song_id.is_empty() && t.id == orig_song_id)
                                || (disc_id.is_some() && t.discovery_track_id == disc_id);
                            if matches {
                                t.is_discovery = true;
                                t.discovery_track_id = disc_id.clone();
                                t.days_remaining = prev_days_remaining;
                            }
                        }
                    }
                    studio.show_toast(format!("Keep failed: {}", friendly_error(&e)));
                }
            }
        });
    }

    pub fn star_track(
        &mut self,
        auth: Auth,
        player: PlayerContext,
        track: PlayerTrack,
        starred: bool,
    ) {
        let mut studio = *self;
        let song_id = track.id.clone();
        let disc_id = track.discovery_track_id.clone();
        let title = track.title.clone();
        let track_for_list = track.clone();
        let is_disc_promote = starred && track.is_discovery;
        let prev_days_remaining = track.days_remaining;
        let guard_keys = triage_guard_keys(disc_id.as_deref(), &song_id);

        if is_disc_promote {
            if guard_keys
                .iter()
                .any(|k| self.in_flight_triage.peek().contains(k))
            {
                return;
            }
            if !guard_keys.is_empty() {
                let mut in_flight = self.in_flight_triage.write();
                for key in &guard_keys {
                    in_flight.insert(key.clone());
                }
            }
            let mut kept = self.optimistic_kept.write();
            for key in &guard_keys {
                kept.insert(key.clone());
            }
        }

        let req = StarTrackRequest {
            song_id: song_id.clone(),
            starred,
            discovery_track_id: disc_id.clone(),
        };

        // Optimistic UI update across player + visible TrackRows + triage deck (never stamps fake stars!)
        // Preserve `discovery_track_id` until server confirmation so error rollback always matches.
        if !song_id.is_empty() {
            player.state_signal().write().apply_curation_update(
                &song_id,
                Some(starred),
                None,
                is_disc_promote,
            );
            studio.record_curation_override_with_discovery(
                &song_id,
                Some(starred),
                None,
                is_disc_promote.then_some(false),
            );
        }
        if is_disc_promote {
            if let Some(ref did) = disc_id {
                if !did.is_empty() && *did != song_id {
                    player.state_signal().write().apply_curation_update(
                        did,
                        Some(starred),
                        None,
                        true,
                    );
                }
            }
            let mut inspected = self.inspected_track.write();
            if let Some(t) = inspected.as_mut() {
                let matches = (!song_id.is_empty() && t.id == song_id)
                    || (disc_id.is_some() && t.discovery_track_id == disc_id);
                if matches {
                    t.starred = starred;
                    t.is_discovery = false;
                    t.days_remaining = None;
                }
            }
        }

        spawn(async move {
            match auth.call(api::curation_star(req)).await {
                Ok(res) => {
                    let final_starred = res.starred.unwrap_or(starred);
                    let effective_id = if !res.song_id.is_empty() {
                        res.song_id.clone()
                    } else {
                        song_id.clone()
                    };
                    let promoted = res.promoted_discovery || is_disc_promote;
                    if !effective_id.is_empty() {
                        player.state_signal().write().apply_curation_update(
                            &effective_id,
                            Some(final_starred),
                            None,
                            promoted,
                        );
                        studio.record_curation_override_with_discovery(
                            &effective_id,
                            Some(final_starred),
                            None,
                            promoted.then_some(false),
                        );
                        studio.sync_starred_list(
                            &track_for_list,
                            &effective_id,
                            final_starred,
                            None,
                        );
                    }
                    if promoted {
                        {
                            let mut st = player.state_signal();
                            let mut w = st.write();
                            w.finalize_promoted_discovery(&effective_id, disc_id.as_deref());
                            if !song_id.is_empty() && song_id != effective_id {
                                w.finalize_promoted_discovery(&song_id, disc_id.as_deref());
                            }
                        }
                        studio.finalize_inspected_promoted_discovery(
                            &effective_id,
                            &song_id,
                            disc_id.as_deref(),
                        );
                        studio.prune_triage_entry(&effective_id, disc_id.as_deref());
                        if res.archival_upgrade_queued {
                            studio.show_toast(format!(
                                "Favorited & kept \"{title}\" · archival FLAC upgrade queued"
                            ));
                        } else {
                            studio.show_toast(format!(
                                "Favorited & kept \"{title}\" in permanent library"
                            ));
                        }
                    } else if res.archival_upgrade_queued {
                        studio.show_toast(format!(
                            "Starred \"{title}\" · archival FLAC upgrade queued"
                        ));
                    }
                    if is_disc_promote {
                        {
                            let mut kept = studio.optimistic_kept.write();
                            for key in &guard_keys {
                                kept.remove(key);
                            }
                            kept.remove(&effective_id);
                        }
                        if !guard_keys.is_empty() {
                            let mut in_flight = studio.in_flight_triage.write();
                            for key in &guard_keys {
                                in_flight.remove(key);
                            }
                        }
                    }
                }
                Err(e) => {
                    if is_disc_promote {
                        {
                            let mut kept = studio.optimistic_kept.write();
                            for key in &guard_keys {
                                kept.remove(key);
                            }
                        }
                        if !guard_keys.is_empty() {
                            let mut in_flight = studio.in_flight_triage.write();
                            for key in &guard_keys {
                                in_flight.remove(key);
                            }
                        }
                        if song_id.is_empty() {
                            if let Some(ref did) = disc_id {
                                if !did.is_empty() {
                                    player.state_signal().write().apply_curation_update(
                                        did,
                                        Some(!starred),
                                        None,
                                        false,
                                    );
                                }
                            }
                        }
                        player.state_signal().write().restore_discovery_state(
                            &song_id,
                            disc_id.as_deref(),
                            prev_days_remaining,
                        );
                        let mut inspected = studio.inspected_track.write();
                        if let Some(t) = inspected.as_mut() {
                            let matches = (!song_id.is_empty() && t.id == song_id)
                                || (disc_id.is_some() && t.discovery_track_id == disc_id);
                            if matches {
                                t.starred = !starred;
                                t.is_discovery = true;
                                t.discovery_track_id = disc_id.clone();
                                t.days_remaining = prev_days_remaining;
                            }
                        }
                    }
                    if !song_id.is_empty() {
                        player.state_signal().write().apply_curation_update(
                            &song_id,
                            Some(!starred),
                            None,
                            false,
                        );
                        studio.record_curation_override_with_discovery(
                            &song_id,
                            Some(!starred),
                            None,
                            is_disc_promote.then_some(true),
                        );
                    }
                    studio.show_toast(format!("Star failed: {}", friendly_error(&e)));
                }
            }
        });
    }

    pub fn rate_track(
        &mut self,
        auth: Auth,
        player: PlayerContext,
        track: PlayerTrack,
        rating: u8,
    ) {
        let mut studio = *self;
        let song_id = track.id.clone();
        let disc_id = track.discovery_track_id.clone();
        let prev_rating = track.rating;
        let clamped_rating = rating.min(5);
        let req = RateTrackRequest {
            song_id: song_id.clone(),
            rating: clamped_rating,
            discovery_track_id: disc_id.clone(),
        };

        // Pure 1-5 star rating everywhere (never promotes or drops discovery tracks!)
        if !song_id.is_empty() {
            player.state_signal().write().apply_curation_update(
                &song_id,
                None,
                Some(clamped_rating),
                false,
            );
            studio.record_curation_override(&song_id, None, Some(clamped_rating));
        } else if let Some(ref did) = disc_id {
            if !did.is_empty() {
                player.state_signal().write().apply_curation_update(
                    did,
                    None,
                    Some(clamped_rating),
                    false,
                );
            }
        }
        studio.set_triage_rating(&song_id, disc_id.as_deref(), clamped_rating);
        {
            let mut stars = studio.starred_tracks.write();
            if let Some(slot) = stars
                .iter_mut()
                .find(|t| !song_id.is_empty() && t.id == song_id)
            {
                slot.rating = clamped_rating;
            }
        }
        {
            let mut inspected = studio.inspected_track.write();
            if let Some(t) = inspected.as_mut() {
                let matches = (!song_id.is_empty() && t.id == song_id)
                    || (disc_id.is_some() && t.discovery_track_id == disc_id);
                if matches {
                    t.rating = clamped_rating;
                }
            }
        }

        spawn(async move {
            match auth.call(api::curation_rate(req)).await {
                Ok(res) => {
                    let effective_id = if !res.song_id.is_empty() {
                        res.song_id.clone()
                    } else {
                        song_id.clone()
                    };
                    let final_rating = res.rating.unwrap_or(clamped_rating).min(5);
                    if !effective_id.is_empty() {
                        player.state_signal().write().apply_curation_update(
                            &effective_id,
                            res.starred,
                            Some(final_rating),
                            false,
                        );
                        studio.record_curation_override(
                            &effective_id,
                            res.starred,
                            Some(final_rating),
                        );
                        let mut stars = studio.starred_tracks.write();
                        if let Some(slot) = stars.iter_mut().find(|t| t.id == effective_id) {
                            slot.rating = final_rating;
                            if let Some(s) = res.starred {
                                slot.starred = s;
                            }
                        }
                    }
                    studio.set_triage_rating(&effective_id, disc_id.as_deref(), final_rating);
                }
                Err(e) => {
                    if !song_id.is_empty() {
                        player.state_signal().write().apply_curation_update(
                            &song_id,
                            None,
                            Some(prev_rating),
                            false,
                        );
                        studio.record_curation_override(&song_id, None, Some(prev_rating));
                        let mut stars = studio.starred_tracks.write();
                        if let Some(slot) = stars.iter_mut().find(|t| t.id == song_id) {
                            slot.rating = prev_rating;
                        }
                    } else if let Some(ref did) = disc_id {
                        if !did.is_empty() {
                            player.state_signal().write().apply_curation_update(
                                did,
                                None,
                                Some(prev_rating),
                                false,
                            );
                        }
                    }
                    studio.set_triage_rating(&song_id, disc_id.as_deref(), prev_rating);
                    {
                        let mut inspected = studio.inspected_track.write();
                        if let Some(t) = inspected.as_mut() {
                            let matches = (!song_id.is_empty() && t.id == song_id)
                                || (disc_id.is_some() && t.discovery_track_id == disc_id);
                            if matches {
                                t.rating = prev_rating;
                            }
                        }
                    }
                    studio.show_toast(format!("Rating failed: {}", friendly_error(&e)));
                }
            }
        });
    }

    fn sync_starred_list(
        &mut self,
        track: &PlayerTrack,
        effective_id: &str,
        starred: bool,
        rating: Option<u8>,
    ) {
        if effective_id.is_empty() {
            return;
        }
        let mut list = self.starred_tracks.write();
        if starred {
            if let Some(existing) = list.iter_mut().find(|t| t.id == effective_id) {
                existing.starred = true;
                if let Some(r) = rating {
                    existing.rating = r.min(5);
                }
            } else {
                let mut added = track.clone();
                added.id = effective_id.to_string();
                added.starred = true;
                added.is_discovery = false;
                added.discovery_track_id = None;
                if let Some(r) = rating {
                    added.rating = r.min(5);
                }
                list.insert(0, added);
            }
        } else {
            list.retain(|t| t.id != effective_id);
        }
    }

    fn prune_triage_entry(&mut self, song_id: &str, discovery_track_id: Option<&str>) {
        self.triage_tracks.write().retain(|t| {
            let match_song = !song_id.is_empty() && t.song_id.as_deref() == Some(song_id);
            let match_disc = discovery_track_id
                .filter(|d| !d.is_empty())
                .is_some_and(|did| t.id == did);
            !(match_song || match_disc)
        });
    }

    fn drop_standing(&self, track: &PlayerTrack) -> DropStanding {
        drop_standing(&self.pending_drops.peek(), |key| self.undo.is_open(key), track)
    }

    /// A Discovery song leaves at once and can be brought back for five seconds. For a library
    /// song the delete guard asks first.
    pub fn drop_track(&mut self, auth: Auth, player: PlayerContext, track: PlayerTrack) {
        if track.is_discovery {
            self.remove_with_undo(auth, player, track, Removal::Drop);
            return;
        }

        if track.id.is_empty() || self.pending_drops.peek().waits(&PendingDropItem::from(&track)) {
            return;
        }
        let mut studio = *self;
        let song_id = track.id.clone();
        studio.guard_modal.set(Some(GuardModalState {
            track,
            preview: None,
        }));
        spawn(async move {
            let checked = auth.call(api::curation_guard_preview(song_id.clone())).await;
            // Cancelled, or another song is asked for by now.
            if !studio
                .guard_modal
                .peek()
                .as_ref()
                .is_some_and(|asked| asked.track.id == song_id && asked.preview.is_none())
            {
                return;
            }
            match checked {
                Ok(preview) => {
                    if let Some(asked) = studio.guard_modal.write().as_mut() {
                        asked.preview = Some(preview);
                    }
                }
                Err(e) => {
                    studio.guard_modal.set(None);
                    studio.show_toast(format!("Guard check failed: {}", friendly_error(&e)));
                }
            }
        });
    }

    /// Hides the song and takes it out of the queue. The server hears of it when Undo is over.
    fn remove_with_undo(
        &mut self,
        auth: Auth,
        player: PlayerContext,
        track: PlayerTrack,
        removal: Removal,
    ) {
        let mut studio = *self;
        let item = PendingDropItem::from(&track);
        let user_id = auth.peek_user_id().unwrap_or_default();
        let (user, leaving) = (user_id.clone(), user_id.clone());
        let (undone, sent, left) = (item.clone(), item.clone(), item.clone());
        let removals = SongRemovals {
            player,
            undo: self.undo,
            waiting: self.pending_drops,
            listener: move || auth.peek_user_id().unwrap_or_default(),
        };
        let offered = removals.offer(
            &item,
            removal,
            current_translator(),
            move || {
                waiting_removals::forget(&user, &undone);
                studio.unhide_song(&undone, removal);
                studio.show_toast(current_translator().undo_restored(&undone.title));
            },
            move |cut| async move {
                match removal {
                    Removal::Drop | Removal::Delete => {
                        studio.send_drop(auth, player, sent, removal, cut).await;
                    }
                    Removal::Hide => studio.send_hide(auth, player, sent, cut).await,
                }
            },
            move |may_send| {
                let taken = match removal {
                    _ if !may_send => false,
                    Removal::Drop | Removal::Delete => {
                        crate::beacon::send("/api/curation/drop", &drop_request(&left, removal))
                    }
                    Removal::Hide => {
                        let (star, rate) = hide_requests(&left);
                        crate::beacon::send("/api/curation/star", &star)
                            & crate::beacon::send("/api/curation/rate", &rate)
                    }
                };
                if !taken {
                    waiting_removals::remember(&leaving, &left, removal);
                }
                async {}
            },
        );
        match removal {
            _ if !offered => {}
            Removal::Drop => waiting_removals::remember(&user_id, &item, removal),
            Removal::Delete => self.mark_song_deleted(&item.song_id),
            Removal::Hide => {}
        }
    }

    fn unhide_song(&mut self, item: &PendingDropItem, removal: Removal) {
        self.pending_drops.write().show(item);
        if removal == Removal::Delete {
            self.deleted_song_ids.write().retain(|id| *id != item.song_id);
        }
    }

    /// Nothing was removed, so the song is back in the lists and in the queue it left.
    fn bring_back(
        &mut self,
        player: PlayerContext,
        item: &PendingDropItem,
        removal: Removal,
        cut: Option<QueueCut>,
    ) {
        self.unhide_song(item, removal);
        if let Some(cut) = cut {
            player.restore_to_queue(cut);
        }
    }

    async fn send_drop(
        mut self,
        auth: Auth,
        player: PlayerContext,
        item: PendingDropItem,
        removal: Removal,
        cut: Option<QueueCut>,
    ) {
        let user_id = auth.peek_user_id().unwrap_or_default();
        let sent = auth
            .call(api::curation_drop(drop_request(&item, removal)))
            .await;
        let unheard = sent.as_ref().is_err_and(may_still_arrive);
        if unheard && removal == Removal::Drop {
            let t = current_translator();
            self.show_toast(t.undo_drop_waiting(&item.title));
            return;
        }
        if !unheard {
            waiting_removals::forget(&user_id, &item);
        }
        match sent {
            // Kept somewhere else in the meantime.
            Ok(result) if result.action == CurationAction::ConfirmationRequired => {
                self.bring_back(player, &item, removal, cut);
                self.show_toast(current_translator().undo_not_dropped(&item.title));
            }
            Ok(result) => {
                let t = current_translator();
                match result.action {
                    CurationAction::DeletedFromLibrary => {
                        self.starred_tracks.write().retain(|t| t.id != item.song_id);
                        self.show_toast(t.undo_deleted(&item.title));
                    }
                    CurationAction::ProtectedAndUnstarred => {
                        self.unhide_song(&item, removal);
                        self.lower_song(player, &item.song_id);
                        self.show_toast(t.undo_kept_for_others(&item.title));
                    }
                    _ => {
                        self.prune_triage_entry(&item.song_id, item.discovery_track_id.as_deref());
                    }
                }
                self.notify_mix_drop_committed(&item.song_id, item.discovery_track_id.as_deref());
                if removal == Removal::Drop {
                    self.close_inspected_pick(&item.song_id, item.discovery_track_id.as_deref());
                }
                self.pending_drops.write().show(&item);
            }
            Err(e) => {
                if auth.session_ended() {
                    // The page leaves for the login, and its message with it.
                    waiting_removals::remember(&user_id, &item, removal);
                }
                self.bring_back(player, &item, removal, cut);
                let t = current_translator();
                self.show_toast(removal.failure(t, &item.title, &failure_reason(&e, t)));
            }
        }
    }

    async fn send_hide(
        mut self,
        auth: Auth,
        player: PlayerContext,
        item: PendingDropItem,
        cut: Option<QueueCut>,
    ) {
        let user_id = auth.peek_user_id().unwrap_or_default();
        let (star, rate) = hide_requests(&item);
        let unstarred = auth.call(api::curation_star(star)).await;
        let rated = auth.call(api::curation_rate(rate)).await;
        let sent = unstarred.and(rated);
        if !sent.as_ref().is_err_and(may_still_arrive) {
            waiting_removals::forget(&user_id, &item);
        }
        match sent {
            Ok(_) => {
                self.unhide_song(&item, Removal::Hide);
                self.lower_song(player, &item.song_id);
                self.notify_mix_drop_committed(&item.song_id, item.discovery_track_id.as_deref());
            }
            Err(e) => {
                if auth.session_ended() {
                    waiting_removals::remember(&user_id, &item, Removal::Hide);
                }
                self.bring_back(player, &item, Removal::Hide, cut);
                let t = current_translator();
                self.show_toast(Removal::Hide.failure(t, &item.title, &failure_reason(&e, t)));
            }
        }
    }

    /// No favorite any more and one star, as the server has it now.
    fn lower_song(&mut self, player: PlayerContext, song_id: &str) {
        player
            .state_signal()
            .write()
            .apply_curation_update(song_id, Some(false), Some(1), false);
        self.record_curation_override(song_id, Some(false), Some(1));
        self.starred_tracks.write().retain(|t| t.id != song_id);
    }

    /// The page goes away. What is still open leaves with it, and a deletion without an answer is
    /// written down so that the next start can say if it got lost.
    pub(super) fn leave_removals(self, user_id: &str) {
        for (item, removal) in self.pending_drops.peek().waiting() {
            if *removal == Removal::Delete {
                waiting_removals::remember(user_id, item, *removal);
            }
        }
        drop(self.undo.leave());
    }

    /// Ends the session after sending what can still be undone. What did not get through is given
    /// up, and `told` says so on the page that follows.
    pub async fn sign_out(mut self, mut auth: Auth, told: Notices) -> Result<(), ServerFnError> {
        let user_id = auth.peek_user_id().unwrap_or_default();
        for (item, removal) in self.pending_drops.peek().waiting() {
            waiting_removals::remember(&user_id, item, *removal);
        }
        self.undo.flush().await;
        // A deletion may have arrived without an answer. All are asked about in the same second, and
        // without a word from the server the note stays for this listener.
        let asked = waiting_removals::of_listener(&user_id).0.into_iter().map(|(item, removal)| async move {
            let there = match removal {
                Removal::Delete => {
                    let asked = Box::pin(server_still_has(auth, &item.song_id));
                    match select(asked, Box::pin(ui::sleep_ms(1_000))).await {
                        Either::Left((there, _)) => there,
                        Either::Right(_) => None,
                    }
                }
                _ => Some(true),
            };
            (item, removal, there)
        });
        let mut unsent = Vec::new();
        for (item, removal, there) in join_all(asked).await {
            match there {
                Some(true) => unsent.push((item, removal)),
                Some(false) => {
                    waiting_removals::forget(&user_id, &item);
                }
                None => {}
            }
        }
        // Offline sign-out never blocks, hence the short timeout.
        crate::push_bridge::best_effort_unregister_push_on_server(1500).await;
        let ended = auth.logout().await;
        if ended.is_err() {
            // The session goes on, and so do its Drops.
            for (item, removal) in waiting_removals::of_listener(&user_id).0 {
                if removal != Removal::Drop {
                    waiting_removals::forget(&user_id, &item);
                }
            }
            return ended;
        }
        unsent.retain(|(item, _)| waiting_removals::forget(&user_id, item));
        self.pending_drops.set(Default::default());
        crate::push_bridge::unsubscribe_local_best_effort();
        super::clear_persisted_web_session();
        if let Some(text) = not_removed_notice(current_translator(), &unsent) {
            told.show(text);
        }
        ended
    }

    /// Runs whenever the server can be reached again. Drops that did not get through go out now.
    /// Deletions never do: the listener only hears which ones did not happen.
    pub(super) async fn settle_waiting_removals(mut self, auth: Auth, player: PlayerContext) {
        let Some(user_id) = auth.peek_user_id() else {
            return;
        };
        let (found, wait) = waiting_removals::of_listener(&user_id);
        if found.is_empty() {
            return;
        }
        let is_open = |item: &PendingDropItem| self.undo.is_open(&item.undo_key());
        for (item, removal) in &found {
            if *removal == Removal::Drop && !is_open(item) {
                self.pending_drops.write().hide(item.clone(), *removal);
            }
        }
        ui::sleep_ms(wait).await;
        let (due, _) = waiting_removals::of_listener(&user_id);
        let mut lost = Vec::new();
        for (item, removal) in found {
            if auth.peek_user_id().as_ref() != Some(&user_id) {
                return;
            }
            if self.undo.is_open(&item.undo_key()) {
                continue;
            }
            if removal == Removal::Drop {
                if due.contains(&(item.clone(), removal)) {
                    self.send_drop(auth, player, item, removal, None).await;
                } else {
                    self.pending_drops.write().show(&item);
                }
                continue;
            }
            // The page may only have missed the answer. Then the song is gone.
            let there = match removal {
                Removal::Delete => server_still_has(auth, &item.song_id).await,
                _ => Some(true),
            };
            let Some(there) = there else { continue };
            // Another tab may have asked as well. The one that takes the note away says it.
            let is_mine = waiting_removals::forget(&user_id, &item);
            if there {
                self.unhide_song(&item, removal);
                if is_mine {
                    lost.push((item, removal));
                }
            } else {
                self.pending_drops.write().show(&item);
            }
        }
        if let Some(text) = not_removed_notice(current_translator(), &lost) {
            self.show_toast(text);
        }
    }

    /// Carries out what the delete guard found for the song. Songs other listeners keep are only
    /// lowered for this one, so nothing can reach the file.
    pub fn confirm_guard_modal(&mut self, auth: Auth, player: PlayerContext) {
        // Nothing can be confirmed before the check has answered.
        let Some(asked) = self.guard_modal.peek().clone() else {
            return;
        };
        let (mut track, Some(preview)) = (asked.track, asked.preview) else {
            return;
        };
        self.guard_modal.set(None);
        let removal = match classify_guard_mode(&preview) {
            GuardModalMode::HardBlocked => return,
            GuardModalMode::ListenerProtected => Removal::Hide,
            GuardModalMode::PermanentDelete => Removal::Delete,
            GuardModalMode::PendingDiscovery => Removal::Drop,
        };
        if track.discovery_track_id.is_none() {
            track.discovery_track_id = preview.discovery_track_id;
        }
        self.remove_with_undo(auth, player, track, removal);
    }

    pub fn mark_song_deleted(&mut self, song_id: &str) {
        if song_id.is_empty() {
            return;
        }
        let mut ids = self.deleted_song_ids.write();
        if !ids.iter().any(|existing| existing == song_id) {
            ids.push(song_id.to_string());
            if ids.len() > 256 {
                let excess = ids.len() - 256;
                ids.drain(0..excess);
            }
        }
    }

    pub fn mark_album_deleted(&mut self, album_id: &str) {
        if album_id.is_empty() {
            return;
        }
        let mut ids = self.deleted_album_ids.write();
        if !ids.iter().any(|existing| existing == album_id) {
            ids.push(album_id.to_string());
            if ids.len() > 128 {
                let excess = ids.len() - 128;
                ids.drain(0..excess);
            }
        }
        drop(ids);
        self.recent_albums.write().retain(|a| a.id != album_id);
    }

    /// Evaluates Soulbeet's Multi-Listener Delete Guard across every track in `album_id` and opens
    /// the global `AlbumDeleteGuardModal` for confirmation.
    pub fn drop_album(
        &mut self,
        t: Translator,
        auth: Auth,
        album_id: String,
        album_name: String,
        artist: String,
    ) {
        if album_id.trim().is_empty() {
            return;
        }
        let mut studio = *self;
        studio.album_guard_modal.set(Some(AlbumDeletion {
            album_id: album_id.clone(),
            album_name,
            artist,
            preview: None,
            busy: false,
        }));
        spawn(async move {
            let checked = auth
                .call(api::curation_album_guard_preview(album_id.clone()))
                .await;
            // Cancelled, or another album is asked for by now.
            if !studio
                .album_guard_modal
                .peek()
                .as_ref()
                .is_some_and(|asked| asked.album_id == album_id && asked.preview.is_none())
            {
                return;
            }
            match checked {
                Ok(preview) => {
                    if let Some(asked) = studio.album_guard_modal.write().as_mut() {
                        asked.preview = Some(preview);
                    }
                }
                Err(e) => {
                    warn!("album check failed: {e}");
                    studio.album_guard_modal.set(None);
                    studio.show_toast(t.guard_check_failed());
                }
            }
        });
    }

    /// Executes the confirmed action from `AlbumDeleteGuardModal`.
    pub fn confirm_album_guard_modal(&mut self, auth: Auth, player: PlayerContext) {
        let Some(current_modal) = self.album_guard_modal.peek().clone() else {
            return;
        };
        let Some(preview) = current_modal.preview.filter(|_| !current_modal.busy) else {
            return;
        };
        let mode = classify_album_guard_mode(&preview);
        if mode == AlbumGuardModalMode::HardBlocked {
            self.album_guard_modal.set(None);
            return;
        }

        if let Some(m) = self.album_guard_modal.write().as_mut() {
            m.busy = true;
        }

        let mut studio = *self;
        let album_id = preview.album_id;
        let protect_only = mode == AlbumGuardModalMode::ProtectAll;
        spawn(async move {
            let req = DropAlbumRequest {
                album_id: album_id.clone(),
                confirm_delete: true,
                protect_only,
                reason: None,
            };
            match auth.call(api::curation_drop_album(req)).await {
                Ok(res) => {
                    studio.album_guard_modal.set(None);
                    for sid in &res.deleted_song_ids {
                        studio.mark_song_deleted(sid);
                        studio.starred_tracks.write().retain(|t| t.id != *sid);
                        player.remove_track_from_queue(sid);
                        studio.notify_mix_drop_committed(sid, None);
                    }
                    for sid in &res.protected_song_ids {
                        player.state_signal().write().apply_curation_update(
                            sid,
                            Some(false),
                            Some(1),
                            false,
                        );
                        studio.record_curation_override(sid, Some(false), Some(1));
                        studio.starred_tracks.write().retain(|t| t.id != *sid);
                        if player.is_track_current(sid) {
                            player.next();
                        }
                        studio.notify_mix_drop_committed(sid, None);
                    }
                    if res.protected_tracks == 0
                        && res.blocked_tracks == 0
                        && (res.deleted_tracks > 0 || res.dropped_discovery_tracks > 0)
                    {
                        studio.mark_album_deleted(&res.album_id);
                    }
                    studio.show_toast(res.message);
                }
                Err(e) => {
                    if let Some(m) = studio.album_guard_modal.write().as_mut() {
                        m.busy = false;
                    }
                    studio.show_toast(format!("Album deletion failed: {}", friendly_error(&e)));
                }
            }
        });
    }
}
