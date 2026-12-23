//! Track and album curation mutations (`decide`, `rate_track`, delete guard modals, and
//! pending-drop queue operations) on `WebStudioContext`.

use dioxus::core::spawn_forever;
use dioxus::logger::tracing::warn;
use dioxus::prelude::*;
use shared::client::{
    CurationAction, DropAlbumRequest, DropTrackRequest, KeepTrackRequest,
    RateTrackRequest, StarTrackRequest,
};
use soulbeet_i18n::Translator;
use ui::{
    album_deletion_words, classify_album_guard_mode, classify_guard_mode, current_translator,
    deletion_error, deletion_failure_words, deletion_looks, deletion_progress, friendly_error_in,
    is_gone, leaves_open_what_happened, server_is_away, sleep_ms, song_ids, AlbumDeletion,
    AlbumGuardModalMode, Auth, DecisionSong, GuardModalMode, PendingDropItem, PlayerContext,
    PlayerTrack, Removal, SongDecision, SongRemovals,
};

use super::studio_context::{spawn_with_state, WebStudioContext};
use super::triage::{drop_standing, DropStanding};
use super::types::GuardModalState;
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
    /// Every button, key and menu entry that decides about a song ends here.
    pub fn decide(
        &mut self,
        auth: Auth,
        player: PlayerContext,
        track: PlayerTrack,
        decision: SongDecision,
    ) {
        if !DecisionSong::from(&track).is_ready() {
            self.show_toast(current_translator().discover_preview_pending());
            return;
        }
        if self.says_device_is_away(player, &track) {
            return;
        }
        let ids = song_ids(track.discovery_track_id.as_deref(), &track.id);
        // Keeping a song that was just dropped takes the Drop back first.
        let undoes = matches!(decision, SongDecision::Keep | SongDecision::FavoriteAndKeep)
            && matches!(self.drop_standing(&track), DropStanding::Undoable(_));
        if !undoes && !self.decisions.takes(&ids, decision) {
            return;
        }
        match decision {
            SongDecision::Drop if track.is_discovery => self.drop_pick(auth, player, track),
            SongDecision::Drop | SongDecision::Remove => self.ask_to_remove(auth, track),
            SongDecision::Keep => self.keep_pick(auth, player, track, false),
            SongDecision::FavoriteAndKeep => self.keep_pick(auth, player, track, true),
            SongDecision::Favorite(true) if track.is_discovery => {
                self.keep_pick(auth, player, track, true)
            }
            SongDecision::Favorite(on) => self.star_track(auth, player, track, on),
            SongDecision::Radio => self.start_radio(auth, player, track),
        }
    }

    /// The song plays on a device that cannot be reached. Then nothing is decided about it.
    fn says_device_is_away(mut self, player: PlayerContext, track: &PlayerTrack) -> bool {
        let Some(device) = player.waits_for_device_of(track) else {
            return false;
        };
        self.show_toast(current_translator().player_connect_not_reached(&device));
        true
    }

    /// Keeps a Discovery song, `favorite` also as a favorite. The song counts as kept only after
    /// the server has said so.
    fn keep_pick(
        &mut self,
        auth: Auth,
        player: PlayerContext,
        track: PlayerTrack,
        favorite: bool,
    ) {
        match self.drop_standing(&track) {
            DropStanding::None => {}
            DropStanding::Undoable(key) if self.undo.undo(&key) => {}
            DropStanding::Undoable(_) | DropStanding::Sent => return,
        }
        let decision = if favorite {
            SongDecision::FavoriteAndKeep
        } else {
            SongDecision::Keep
        };
        let ids = song_ids(track.discovery_track_id.as_deref(), &track.id);
        if !self.decisions.begin(&ids, decision) {
            return;
        }
        let user = auth.peek_user_id();
        let mut studio = *self;
        // The task runs above the provider of the language.
        let t = current_translator();
        spawn_forever(async move {
            let (song_id, discovery_track_id) = (track.id.clone(), track.discovery_track_id.clone());
            let sent = if favorite {
                let req = StarTrackRequest { song_id, starred: true, discovery_track_id };
                auth.call(api::curation_star(req)).await
            } else {
                let req = KeepTrackRequest {
                    song_id,
                    discovery_track_id,
                    target_folder_id: None,
                };
                auth.call(api::curation_keep(req)).await
            };
            if auth.peek_user_id() != user || studio.decisions.is_gone() {
                return;
            }
            match sent {
                Ok(kept) => {
                    studio.show_kept(player, &track, &kept.song_id, favorite);
                    studio.decisions.end_kept(&ids);
                    studio.decisions.say(if favorite { t.player_favorited() } else { t.player_kept() });
                }
                Err(e) => {
                    studio.decisions.end_refused(&ids);
                    let reason = friendly_error_in(&e, t);
                    studio.show_toast(t.player_keep_failed(&track.title, &reason));
                }
            }
        });
    }

    /// The song is a library song now, everywhere it is shown.
    fn show_kept(
        &mut self,
        player: PlayerContext,
        track: &PlayerTrack,
        kept_id: &str,
        favorite: bool,
    ) {
        let pick = track.discovery_track_id.as_deref();
        let ids = song_ids(Some(kept_id), &track.id);
        let starred = favorite.then_some(true);
        for id in &ids {
            {
                let mut state = player.state_signal();
                let mut state = state.write();
                state.apply_curation_update(id, starred, None, true);
                state.finalize_promoted_discovery(id, pick);
            }
            self.record_curation_override_with_discovery(id, starred, None, Some(false));
        }
        let kept_id = ids.first().map_or("", String::as_str);
        if favorite {
            self.sync_starred_list(track, kept_id, true, None);
        }
        self.finalize_inspected_promoted_discovery(kept_id, &track.id, pick);
        self.prune_triage_entry(kept_id, pick);
    }

    fn star_track(
        &mut self,
        auth: Auth,
        player: PlayerContext,
        track: PlayerTrack,
        starred: bool,
    ) {
        let song_id = track.id.clone();
        if song_id.is_empty() {
            return;
        }
        let mut studio = *self;
        let req = StarTrackRequest {
            song_id: song_id.clone(),
            starred,
            discovery_track_id: track.discovery_track_id.clone(),
        };
        player
            .state_signal()
            .write()
            .apply_curation_update(&song_id, Some(starred), None, false);
        studio.record_curation_override_with_discovery(&song_id, Some(starred), None, None);

        let user = auth.peek_user_id();
        let t = current_translator();
        spawn_forever(async move {
            let sent = auth.call(api::curation_star(req)).await;
            if auth.peek_user_id() != user || studio.decisions.is_gone() {
                return;
            }
            match sent {
                Ok(res) if res.promoted_discovery => {
                    studio.show_kept(player, &track, &res.song_id, true);
                }
                Ok(res) => {
                    let starred = res.starred.unwrap_or(starred);
                    for id in song_ids(Some(&res.song_id), &song_id) {
                        player
                            .state_signal()
                            .write()
                            .apply_curation_update(&id, Some(starred), None, false);
                        studio.record_curation_override_with_discovery(&id, Some(starred), None, None);
                    }
                    studio.sync_starred_list(&track, &song_id, starred, None);
                    if starred {
                        studio.decisions.say(t.player_favorited());
                    }
                }
                Err(e) => {
                    player
                        .state_signal()
                        .write()
                        .apply_curation_update(&song_id, Some(!starred), None, false);
                    studio.record_curation_override_with_discovery(
                        &song_id,
                        Some(!starred),
                        None,
                        None,
                    );
                    let reason = friendly_error_in(&e, t);
                    studio.show_toast(t.player_favorite_failed(&track.title, &reason));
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
        if self.says_device_is_away(player, &track) {
            return;
        }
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

        let t = current_translator();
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
                    let reason = friendly_error_in(&e, t);
                    studio.show_toast(t.player_rating_failed(&track.title, &reason));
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

    /// A Discovery song leaves at once and can be brought back for five seconds.
    fn drop_pick(&mut self, auth: Auth, player: PlayerContext, track: PlayerTrack) {
        let ids = song_ids(track.discovery_track_id.as_deref(), &track.id);
        // A second press must not cut short the time to undo the first.
        if self.drop_standing(&track) == DropStanding::None
            && self.decisions.begin(&ids, SongDecision::Drop)
        {
            self.remove_with_undo(auth, player, track, Removal::Drop);
        }
    }

    /// For a library song the delete guard asks first.
    fn ask_to_remove(&mut self, auth: Auth, track: PlayerTrack) {
        if track.id.is_empty() || self.pending_drops.peek().waits(&PendingDropItem::from(&track)) {
            return;
        }
        let mut studio = *self;
        let song_id = track.id.clone();
        studio.guard_modal.set(Some(GuardModalState {
            track,
            preview: None,
        }));
        let t = current_translator();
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
                    studio.show_toast(t.guard_song_check_failed());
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
        if let Some(device) = removals.plays_on(&item).filter(|d| !self.reaches_device(&d.id)) {
            self.show_toast(current_translator().player_connect_not_reached(&device.name));
            return;
        }
        let t = current_translator();
        let offered = removals.offer(
            &item,
            removal,
            t,
            move |in_queue, there| {
                waiting_drops::forget(&user, &undone);
                studio.unhide_song(&undone, removal);
                let in_queue = there
                    .map_or(in_queue, |device| studio.bring_back(&undone.song_id, &device));
                let ids = song_ids(undone.discovery_track_id.as_deref(), &undone.song_id);
                studio.decisions.undone(&ids);
                studio.show_toast(removal.undone(t, &undone.title, in_queue));
            },
            move |_| async move {
                match removal {
                    Removal::Drop | Removal::Delete => {
                        studio.send_drop(auth, player, sent, removal, t).await;
                    }
                    Removal::Hide => studio.send_hide(auth, player, sent, t).await,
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
            Removal::Drop => {
                waiting_drops::remember(&user_id, &item);
                self.mark_song_deleted(&item.song_id);
            }
            Removal::Delete => self.mark_song_deleted(&item.song_id),
            Removal::Hide => {}
        }
    }

    fn unhide_song(&mut self, item: &PendingDropItem, removal: Removal) {
        self.pending_drops.write().show(item);
        if removal != Removal::Hide {
            self.deleted_song_ids.write().retain(|id| *id != item.song_id);
        }
        self.decisions.came_back();
    }

    /// The server did not take it.
    fn keep_song(&mut self, player: PlayerContext, item: &PendingDropItem, removal: Removal) {
        item.ids().for_each(|id| player.song_is_back(id));
        self.unhide_song(item, removal);
    }

    async fn send_drop(
        mut self,
        auth: Auth,
        player: PlayerContext,
        item: PendingDropItem,
        removal: Removal,
        t: Translator,
    ) {
        let user_id = auth.peek_user_id().unwrap_or_default();
        let sent = auth
            .call(api::curation_drop(drop_request(&item, removal)))
            .await;
        if removal == Removal::Drop && sent.as_ref().is_err_and(may_still_arrive) {
            self.show_toast(t.undo_drop_waiting(&item.title));
            return;
        }
        waiting_drops::forget(&user_id, &item);
        match sent {
            Ok(result) if result.action == CurationAction::ConfirmationRequired => {
                self.keep_song(player, &item, removal);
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
                    self.show_toast(match result.action {
                        CurationAction::ProtectedAndUnstarred => t.library_kept_hidden_toast(&item.title),
                        _ => t.library_album_deleted_toast(&item.title),
                    });
                }
            }
            Err(e) => {
                self.keep_song(player, &item, removal);
                let reason = deletion_error(&e, t);
                self.show_toast(removal.failure(t, &item.title, &reason));
            }
        }
    }

    async fn send_hide(
        mut self,
        auth: Auth,
        player: PlayerContext,
        item: PendingDropItem,
        t: Translator,
    ) {
        let (star, rate) = hide_requests(&item);
        let unstarred = auth.call(api::curation_star(star)).await;
        let rated = auth.call(api::curation_rate(rate)).await;
        match unstarred.and(rated) {
            Ok(_) => {
                self.unhide_song(&item, Removal::Hide);
                self.lower_song(player, &item.song_id);
                self.notify_mix_drop_committed(&item.song_id, item.discovery_track_id.as_deref());
            }
            Err(e) => {
                self.keep_song(player, &item, Removal::Hide);
                let reason = deletion_error(&e, t);
                self.show_toast(Removal::Hide.failure(t, &item.title, &reason));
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
        let t = current_translator();
        let undo = self.undo;
        let is_open = |item: &PendingDropItem| undo.is_open(&item.undo_key());
        for item in found.iter().filter(|item| !is_open(item)) {
            self.pending_drops.write().hide(item.clone(), Removal::Drop);
            self.mark_song_deleted(&item.song_id);
        }
        ui::sleep_ms(wait).await;
        if auth.peek_user_id().as_ref() != Some(&user_id) {
            return;
        }
        let (due, _) = waiting_drops::waiting(&user_id);
        for item in found {
            if !due.contains(&item) {
                self.unhide_song(&item, Removal::Drop);
            } else if !self.undo.is_open(&item.undo_key()) {
                self.send_drop(auth, player, item, Removal::Drop, t).await;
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
        player.song_is_gone(song_id);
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
                        player.song_is_gone(sid);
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
            let words = deletion_failure_words(t, &album_name, &deletion_error(&err, t), still_there);
            studio.show_toast(words);
        });
    }
}
