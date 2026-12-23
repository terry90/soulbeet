//! Track and album curation mutations (`keep_track`, `star_track`, `rate_track`,
//! `drop_track`, delete guard modals, and pending-drop queue operations) on `WebStudioContext`.

use dioxus::logger::tracing::warn;
use dioxus::prelude::*;
use shared::client::{
    CurationAction, DropAlbumRequest, DropTrackRequest, KeepTrackRequest,
    RateTrackRequest, StarTrackRequest,
};
use ui::{
    album_deletion_words, classify_album_guard_mode, classify_guard_mode, current_translator,
    deletion_error, deletion_failure_words, deletion_looks, deletion_progress, friendly_error, is_gone,
    leaves_open_what_happened, server_is_away, sleep_ms, AlbumDeletion, AlbumGuardModalMode, Auth,
    GuardModalMode, PendingDropItem, PlayerContext, PlayerTrack, Removal, SongRemovals,
};

use super::studio_context::{spawn_with_state, WebStudioContext};
use super::triage::{drop_standing, DropStanding};
use super::types::{triage_guard_keys, GuardModalState};
use super::waiting_drops;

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
        spawn_with_state(self.guard_modal, async move {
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
                    warn!("song check failed: {e}");
                    studio.guard_modal.set(None);
                    studio.show_toast(current_translator().guard_check_failed());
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
        let user = user_id.clone();
        let (undone, sent, left) = (item.clone(), item.clone(), item.clone());
        let removals = SongRemovals {
            player,
            undo: self.undo,
            waiting: self.pending_drops,
        };
        let offered = removals.offer(
            &item,
            removal,
            current_translator(),
            move || {
                waiting_drops::forget(&user, &undone);
                studio.unhide_song(&undone, removal);
                studio.show_toast(current_translator().undo_restored(&undone.title));
            },
            move |_| async move {
                match removal {
                    Removal::Drop | Removal::Delete => {
                        studio.send_drop(auth, player, sent, removal).await;
                    }
                    Removal::Hide => studio.send_hide(auth, player, sent).await,
                }
            },
            move || match removal {
                Removal::Drop | Removal::Delete => {
                    let req = drop_request(&left, removal);
                    crate::beacon::send("/api/curation/drop", &req);
                }
                Removal::Hide => {
                    let (star, rate) = hide_requests(&left);
                    crate::beacon::send("/api/curation/star", &star);
                    crate::beacon::send("/api/curation/rate", &rate);
                }
            },
        );
        match removal {
            _ if !offered => {}
            Removal::Drop => waiting_drops::remember(&user_id, &item),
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

    async fn send_drop(
        mut self,
        auth: Auth,
        player: PlayerContext,
        item: PendingDropItem,
        removal: Removal,
    ) {
        let user_id = auth.peek_user_id().unwrap_or_default();
        let sent = auth
            .call(api::curation_drop(drop_request(&item, removal)))
            .await;
        if removal == Removal::Drop && sent.as_ref().is_err_and(may_still_arrive) {
            let t = current_translator();
            self.show_toast(t.undo_drop_waiting(&item.title));
            return;
        }
        waiting_drops::forget(&user_id, &item);
        match sent {
            Ok(result) if result.action == CurationAction::ConfirmationRequired => {
                self.unhide_song(&item, removal);
                let t = current_translator();
                let reason = t.errors_code_import_already_in_library();
                self.show_toast(removal.failure(t, &item.title, reason));
            }
            Ok(result) => {
                match result.action {
                    CurationAction::DeletedFromLibrary => {
                        self.starred_tracks.write().retain(|t| t.id != item.song_id);
                    }
                    CurationAction::ProtectedAndUnstarred => {
                        self.unhide_song(&item, removal);
                        self.lower_song(player, &item.song_id);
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
                if removal == Removal::Delete {
                    let t = current_translator();
                    self.show_toast(match result.action {
                        CurationAction::ProtectedAndUnstarred => t.library_kept_hidden_toast(&item.title),
                        _ => t.library_album_deleted_toast(&item.title),
                    });
                }
            }
            Err(e) => {
                self.unhide_song(&item, removal);
                let reason = deletion_error(&e);
                self.show_toast(removal.failure(current_translator(), &item.title, &reason));
            }
        }
    }

    async fn send_hide(mut self, auth: Auth, player: PlayerContext, item: PendingDropItem) {
        let (star, rate) = hide_requests(&item);
        let unstarred = auth.call(api::curation_star(star)).await;
        let rated = auth.call(api::curation_rate(rate)).await;
        self.unhide_song(&item, Removal::Hide);
        match unstarred.and(rated) {
            Ok(_) => {
                self.lower_song(player, &item.song_id);
                self.notify_mix_drop_committed(&item.song_id, item.discovery_track_id.as_deref());
            }
            Err(e) => {
                let reason = deletion_error(&e);
                self.show_toast(Removal::Hide.failure(current_translator(), &item.title, &reason));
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

    /// Sends the Drops an earlier page or a lost connection left behind.
    pub(super) async fn send_waiting_drops(mut self, auth: Auth, player: PlayerContext) {
        let Some(user_id) = auth.peek_user_id() else {
            return;
        };
        let (found, wait) = waiting_drops::waiting(&user_id);
        if found.is_empty() {
            return;
        }
        let is_open = |item: &PendingDropItem| self.undo.is_open(&item.undo_key());
        for item in found.iter().filter(|item| !is_open(item)) {
            self.pending_drops.write().hide(item.clone(), Removal::Drop);
        }
        ui::sleep_ms(wait).await;
        if auth.peek_user_id().as_ref() != Some(&user_id) {
            return;
        }
        let (due, _) = waiting_drops::waiting(&user_id);
        for item in found {
            if !due.contains(&item) {
                self.pending_drops.write().show(&item);
            } else if !self.undo.is_open(&item.undo_key()) {
                self.send_drop(auth, player, item, Removal::Drop).await;
            }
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

    fn forget_deleted_song(&mut self, player: PlayerContext, song_id: &str) {
        self.mark_song_deleted(song_id);
        self.starred_tracks.write().retain(|t| t.id != song_id);
        player.remove_track_from_queue(song_id);
        self.notify_mix_drop_committed(song_id, None);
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
        auth: Auth,
        album_id: String,
        album_name: String,
        artist: String,
    ) {
        if album_id.trim().is_empty() {
            return;
        }
        let mut studio = *self;
        let mut albums = self.album_deletions;
        if !albums.write().ask(AlbumDeletion::asked(album_id.clone(), album_name, artist)) {
            return;
        }
        spawn_with_state(albums, async move {
            let checked = auth
                .call(api::curation_album_guard_preview(album_id.clone()))
                .await;
            if let Err(e) = &checked {
                warn!("album check failed: {e}");
            }
            let failed = checked.is_err();
            if albums.write().checked(&album_id, checked.ok()) && failed {
                studio.show_toast(current_translator().guard_check_failed());
            }
        });
    }

    /// Whoever leaves the page meant to leave the question too. A deletion that runs goes on.
    pub fn leave_removal_dialogs(&mut self) {
        if self.guard_modal.peek().is_some() {
            self.guard_modal.set(None);
        }
        if self.album_deletions.peek().open().is_some() {
            self.album_deletions.write().leave();
        }
    }

    /// Executes the confirmed action from `AlbumDeleteGuardModal`.
    pub fn confirm_album_guard_modal(&mut self, auth: Auth, player: PlayerContext) {
        let mut albums = self.album_deletions;
        let Some((AlbumDeletion { album_id, album_name, .. }, preview)) = albums.write().start()
        else {
            return;
        };
        let protect_only = classify_album_guard_mode(&preview) == AlbumGuardModalMode::ProtectAll;
        let mut studio = *self;
        spawn_with_state(albums, async move {
            let req = DropAlbumRequest {
                album_id: album_id.clone(),
                confirm_delete: true,
                protect_only,
                reason: None,
            };
            let t = current_translator();
            let err = match auth.call(api::curation_drop_album(req)).await {
                Ok(res) => {
                    albums.write().answer(&album_id, None);
                    for sid in &res.deleted_song_ids {
                        studio.forget_deleted_song(player, sid);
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
                    let deleted = res.deleted_song_ids.len();
                    let kept = res.protected_song_ids.len() + res.blocked_song_ids.len();
                    if kept == 0 {
                        studio.mark_album_deleted(&album_id);
                    }
                    studio.show_toast(album_deletion_words(t, &album_name, deleted, deleted + kept));
                    return;
                }
                Err(err) => err,
            };
            let mut found = Some(preview.clone());
            let mut gone = Vec::new();
            let looks = leaves_open_what_happened(&err);
            if looks {
                albums.write().look(&album_id);
                for pause in deletion_looks(server_is_away(&err) && !protect_only) {
                    sleep_ms(*pause).await;
                    let checked = auth.call(api::curation_album_guard_preview(album_id.clone())).await;
                    let album_is_gone = checked.as_ref().is_err_and(is_gone);
                    // What the first check found can be too much by now.
                    found = checked.ok();
                    if found.is_none() && !album_is_gone {
                        continue;
                    }
                    let over;
                    (gone, over) = deletion_progress(&preview, found.as_ref());
                    if over {
                        albums.write().answer(&album_id, None);
                        for sid in &gone {
                            studio.forget_deleted_song(player, sid);
                        }
                        let songs = preview.tracks.len();
                        if gone.len() == songs {
                            studio.mark_album_deleted(&album_id);
                        }
                        studio.show_toast(album_deletion_words(t, &album_name, gone.len(), songs));
                        return;
                    }
                }
            }
            for sid in &gone {
                studio.forget_deleted_song(player, sid);
            }
            let still_there = looks && found.is_some();
            albums.write().answer(&album_id, found);
            let words = deletion_failure_words(t, &album_name, &deletion_error(&err), still_there);
            studio.show_toast(words);
        });
    }
}
