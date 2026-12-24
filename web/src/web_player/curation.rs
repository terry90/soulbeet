//! Track and album curation mutations (`decide`, `rate_track`, delete guard modals, and
//! pending-drop queue operations) on `WebStudioContext`.

use dioxus::core::spawn_forever;
use dioxus::logger::tracing::warn;
use dioxus::prelude::*;
use futures::future::{join_all, select, Either};
use shared::client::{
    CurationAction, DropAlbumRequest, DropTrackRequest, KeepTrackRequest, NavidromeSessionInfo,
    RateTrackRequest, StarTrackRequest,
};
use soulbeet_i18n::Translator;
use shared::failure::is_from_a_proxy;
use ui::{
    album_deletion_words, classify_album_guard_mode, classify_guard_mode, current_translator,
    deletion_failure_words, deletion_looks, deletion_progress, failure_reason, friendly_error_in,
    is_gone, keep_failed, kept_notice, kept_words, known_guard_preview,
    leaves_open_what_happened, not_removed_notice, server_is_away, sleep_ms, song_ids,
    still_in_library, AlbumDeletion, AlbumGuardModalMode, Auth, DecisionSong, GuardModalMode,
    Notices, OneStarDeletion, PendingDropItem, PlayerContext, PlayerTrack, QueueCut, RatingEnd,
    RatingStep, Removal, SongDecision, SongRemovals,
};

use super::studio_context::{spawn_with_state, WebStudioContext};
use super::triage::{drop_standing, DropStanding};
use super::types::GuardModalState;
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
        replaces: None,
    };
    (star, rate)
}

/// The song in the library, or the pick that has none yet.
fn rating_key(track: &PlayerTrack) -> &str {
    if track.id.is_empty() {
        track.discovery_track_id.as_deref().unwrap_or_default()
    } else {
        &track.id
    }
}

/// One star never replaces a rating that the listener did not see.
fn rate_request(track: &PlayerTrack, rating: u8, saw: Option<u8>) -> RateTrackRequest {
    RateTrackRequest {
        song_id: track.id.clone(),
        rating,
        discovery_track_id: track.discovery_track_id.clone(),
        replaces: saw.filter(|_| rating == 1).map(|saw| vec![saw]),
    }
}

/// The rating a song has, or `None` if it did not say.
async fn read_rating(info: Option<NavidromeSessionInfo>, song_id: &str) -> Option<u8> {
    #[cfg(feature = "web")]
    if let Some(info) = info {
        let song = crate::navidrome_web::fetch_song(&info, song_id).await;
        return song.ok().flatten().map(|song| song.rating.min(5));
    }
    #[cfg(not(feature = "web"))]
    let _ = (info, song_id);
    None
}

/// The server was not reached or the session ended, so it said nothing about the song itself.
fn may_still_arrive(error: &ServerFnError) -> bool {
    match error {
        ServerFnError::Request(_) => true,
        ServerFnError::ServerError { code, .. } => {
            matches!(code, 401 | 429) || is_from_a_proxy(*code)
        }
        _ => false,
    }
}

/// Whether a deletion can have happened although it got no answer. A server that asks to slow down
/// did nothing.
fn may_be_deleted(error: &ServerFnError) -> bool {
    match error {
        ServerFnError::ServerError { code: 429, .. } => false,
        ServerFnError::Deserialization(_) => true,
        _ => may_still_arrive(error),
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
        let undoes = decision.keeps()
            && matches!(self.drop_standing(&track), DropStanding::Undoable(_));
        if !undoes && !self.decisions.takes(&ids, decision) {
            return;
        }
        match decision {
            SongDecision::Drop if track.waits_for_decision() => self.drop_pick(auth, player, track),
            SongDecision::Drop | SongDecision::Remove | SongDecision::RemoveFromMix => {
                self.ask_to_remove(auth, track)
            }
            SongDecision::Keep | SongDecision::FavoriteAndKeep | SongDecision::AddToLibrary => {
                self.keep_pick(auth, player, track, decision)
            }
            SongDecision::Favorite(true) if track.is_discovery => {
                self.keep_pick(auth, player, track, decision)
            }
            SongDecision::Favorite(on) => self.star_track(auth, player, track, on),
            SongDecision::Radio => self.start_radio(auth, player, track),
        }
    }

    /// The song plays on a device that cannot be reached. Then nothing is decided about it.
    pub(super) fn says_device_is_away(mut self, player: PlayerContext, track: &PlayerTrack) -> bool {
        let Some(device) = player.waits_for_device_of(track) else {
            return false;
        };
        self.show_toast(current_translator().player_connect_not_reached(&device));
        true
    }

    /// Keeps a song that is not in the library yet, unless `decision` is a plain one also as a
    /// favorite. The song counts as kept only after the server has said so.
    fn keep_pick(
        &mut self,
        auth: Auth,
        player: PlayerContext,
        track: PlayerTrack,
        decision: SongDecision,
    ) {
        match self.drop_standing(&track) {
            DropStanding::None => {}
            DropStanding::Undoable(key) if self.undo.undo(&key) => {}
            DropStanding::Undoable(_) | DropStanding::Sent => return,
        }
        let favorite = decision.is_a_heart();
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
                    match kept_notice(t, &track, favorite) {
                        Some(notice) => studio.show_toast(notice),
                        None => studio.decisions.say(kept_words(t, favorite)),
                    }
                }
                Err(e) => {
                    studio.decisions.end_refused(&ids);
                    let reason = friendly_error_in(&e, t);
                    studio.show_toast(keep_failed(t, &track, &reason));
                }
            }
        });
    }

    /// The song is a library song now, everywhere it is shown.
    pub(super) fn show_kept(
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
            self.hearts.write().changed_elsewhere();
            self.place_in_favorites(track, kept_id, true, 0);
        }
        self.finalize_inspected_promoted_discovery(kept_id, &track.id, pick);
        self.prune_triage_entry(kept_id, pick);
    }

    fn one_star_deletion(&self) -> OneStarDeletion {
        (self.settings).map_or(OneStarDeletion::Unknown, |settings| settings.one_star_deletion())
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
        let rating = rating.min(5);
        let key = rating_key(&track).to_string();
        // A pick that waits in Discovery is never deleted for its stars.
        let deletion =
            (!track.is_discovery && !track.id.is_empty()).then(|| self.one_star_deletion());

        // Pure 1-5 star rating everywhere (never promotes or drops discovery tracks!)
        let step = self.ratings.press(&key, track.rating, rating, deletion);
        if step == RatingStep::Same {
            return;
        }
        self.show_rating(player, &track, rating);
        match (step, deletion) {
            (RatingStep::Wait, _) => {}
            (RatingStep::Hold, Some(deletion)) => {
                let request = rate_request(&track, rating, self.ratings.replaced(&key));
                let undone = track.clone();
                let user = auth.peek_user_id();
                let leaving_user = user.clone();
                self.ratings.hold(
                    &key,
                    deletion.warning(current_translator(), &track.title),
                    move |before| studio.show_rating(player, &undone, before),
                    move || async move {
                        if auth.peek_user_id() == user {
                            studio.send_rating(auth, player, track).await;
                        }
                    },
                    move || {
                        // Another account may have taken over, and its songs are not meant.
                        if let Some(user) = leaving_user.filter(|user| auth.peek_user_id().as_ref() == Some(user)) {
                            crate::beacon::send("/api/curation/rate", &user, &request);
                        }
                    },
                );
            }
            _ => {
                let task = self.send_rating(auth, player, track);
                dioxus::core::Runtime::current()
                    .in_scope(self.session_gen.origin_scope(), || spawn(task));
            }
        }
    }

    /// Shows a rating everywhere on this page. Nothing is sent.
    fn show_rating(&mut self, player: PlayerContext, track: &PlayerTrack, rating: u8) {
        let (song_id, disc_id) = (&track.id, &track.discovery_track_id);
        let key = rating_key(track);
        if !key.is_empty() {
            player
                .state_signal()
                .write()
                .apply_curation_update(key, None, Some(rating), false);
        }
        self.record_curation_override(song_id, None, Some(rating));
        self.set_triage_rating(song_id, disc_id.as_deref(), rating);
        {
            let mut stars = self.starred_tracks.write();
            if let Some(slot) = stars
                .iter_mut()
                .find(|t| !song_id.is_empty() && t.id == *song_id)
            {
                slot.rating = rating;
            }
        }
        let mut inspected = self.inspected_track.write();
        if let Some(t) = inspected.as_mut() {
            let matches = (!song_id.is_empty() && t.id == *song_id)
                || (disc_id.is_some() && t.discovery_track_id == *disc_id);
            if matches {
                t.rating = rating;
            }
        }
    }

    /// Sends the rating the listener wants now, and again if that changed on the way.
    async fn send_rating(mut self, auth: Auth, player: PlayerContext, track: PlayerTrack) {
        let key = rating_key(&track).to_string();
        let session = *self.session_gen.peek();
        while let Some(rating) = self.ratings.send(&key) {
            let request = rate_request(&track, rating, self.ratings.replaced(&key));
            let answer = auth.call(api::curation_rate(request)).await;
            if *self.session_gen.peek() != session {
                return;
            }
            let end = match &answer {
                Ok(res) => {
                    let is_newer = res.action == CurationAction::NewerRatingKept;
                    let confirmed = res.rating.unwrap_or(if is_newer { 0 } else { rating }).min(5);
                    self.ratings.answered(&key, rating, confirmed)
                }
                Err(e) if may_still_arrive(e) && !track.id.is_empty() => {
                    let has = self.rating_without_answer(&track, &key, rating, session).await;
                    if *self.session_gen.peek() != session {
                        return;
                    }
                    match has {
                        Some(has) => self.ratings.found(&key, rating, has),
                        None => self.ratings.refused(&key, rating),
                    }
                }
                Err(_) => self.ratings.refused(&key, rating),
            };
            match answer {
                Ok(res) => {
                    let effective_id = if !res.song_id.is_empty() {
                        res.song_id.clone()
                    } else {
                        track.id.clone()
                    };
                    if res.action == CurationAction::NewerRatingKept {
                        let t = current_translator();
                        self.show_toast(t.player_rating_newer_kept(&track.title));
                    }
                    // Whatever the listener chose since then is newer than this answer.
                    let final_rating = match end {
                        RatingEnd::Settled(has) => Some(has),
                        _ => None,
                    };
                    // An open press on the heart is newer than this answer.
                    let starred = res
                        .starred
                        .filter(|_| self.hearts.peek().get(&effective_id).is_none());
                    if !effective_id.is_empty() {
                        player.state_signal().write().apply_curation_update(
                            &effective_id,
                            starred,
                            final_rating,
                            false,
                        );
                        self.record_curation_override(&effective_id, starred, final_rating);
                        let mut stars = self.starred_tracks.write();
                        if let Some(slot) = stars.iter_mut().find(|t| t.id == effective_id) {
                            slot.rating = final_rating.unwrap_or(slot.rating);
                            if let Some(s) = starred {
                                slot.starred = s;
                            }
                        }
                    }
                    if let Some(rating) = final_rating {
                        let disc_id = track.discovery_track_id.as_deref();
                        self.set_triage_rating(&effective_id, disc_id, rating);
                    }
                }
                Err(e) => match end {
                    RatingEnd::Settled(has) => self.show_rating(player, &track, has),
                    RatingEnd::Back(before) => {
                        self.show_rating(player, &track, before);
                        let t = current_translator();
                        let reason = friendly_error_in(&e, t);
                        self.show_toast(t.player_rating_failed(&track.title, &reason));
                    }
                    RatingEnd::Again | RatingEnd::Held | RatingEnd::Gone => {}
                },
            }
            if end != RatingEnd::Again {
                return;
            }
        }
    }

    /// The answer to a rating got lost. Asks the song what it has until it says so, or until the
    /// server or the listener has made that idle.
    async fn rating_without_answer(
        mut self,
        track: &PlayerTrack,
        key: &str,
        sent: u8,
        session: u64,
    ) -> Option<u8> {
        for (try_no, pause) in [1, 2, 4, 8, 15, 30, 30, 30, 30, 30].into_iter().enumerate() {
            let read = read_rating(self.navidrome_info(), &track.id).await;
            if let Some(has) = self.ratings.known_without_answer(key, sent).or(read) {
                return Some(has);
            }
            if try_no == 0 && *self.session_gen.peek() == session {
                self.show_toast(current_translator().undo_rating_waiting(&track.title));
            }
            for _ in 0..pause {
                ui::sleep_ms(1_000).await;
                if *self.session_gen.peek() != session {
                    return None;
                }
                if let Some(has) = self.ratings.known_without_answer(key, sent) {
                    return Some(has);
                }
            }
        }
        None
    }

    pub(super) fn prune_triage_entry(&mut self, song_id: &str, discovery_track_id: Option<&str>) {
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
        if track.id.is_empty()
            || self.decisions.is_locked()
            || self.pending_drops.peek().waits(&PendingDropItem::from(&track))
        {
            return;
        }
        let mut studio = *self;
        let song_id = track.id.clone();
        let preview = known_guard_preview(&track);
        let is_known = preview.is_some();
        studio.guard_modal.set(Some(GuardModalState { track, preview }));
        if is_known {
            return;
        }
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
        let (user, leaving) = (user_id.clone(), user_id.clone());
        let (undone, sent, left) = (item.clone(), item.clone(), item.clone());
        let removals = SongRemovals {
            player,
            undo: self.undo,
            waiting: self.pending_drops,
            listener: move || auth.peek_user_id().unwrap_or_default(),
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
                waiting_removals::forget(&user, &undone);
                studio.unhide_song(&undone, removal);
                let in_queue = there
                    .map_or(in_queue, |device| studio.bring_back(&undone.song_id, &device));
                let ids = song_ids(undone.discovery_track_id.as_deref(), &undone.song_id);
                studio.decisions.undone(&ids);
                studio.show_toast(removal.undone(t, &undone.title, in_queue));
            },
            move |cut| async move {
                match removal {
                    Removal::Drop | Removal::FromMix => {
                        studio.send_drop(auth, player, sent, removal, cut, t).await
                    }
                    Removal::Delete => {
                        studio.send_drop(auth, player, sent.clone(), removal, cut, t).await;
                        if studio.pending_drops.peek().waits(&sent) {
                            studio.in_provider(studio.find_out(auth, player, sent));
                        }
                    }
                    Removal::Hide => studio.send_hide(auth, player, sent, cut, t).await,
                }
            },
            move |may_send| {
                let taken = match removal {
                    _ if !may_send => false,
                    Removal::Drop | Removal::FromMix | Removal::Delete => {
                        crate::beacon::send("/api/curation/drop", &leaving, &drop_request(&left, removal))
                    }
                    Removal::Hide => {
                        let (star, rate) = hide_requests(&left);
                        crate::beacon::send("/api/curation/star", &leaving, &star)
                            & crate::beacon::send("/api/curation/rate", &leaving, &rate)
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
            Removal::Drop | Removal::FromMix => {
                waiting_removals::remember(&user_id, &item, removal);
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

    /// Nothing was removed, so the song is back in the lists and in the queue it left.
    fn bring_back_here(
        &mut self,
        player: PlayerContext,
        item: &PendingDropItem,
        removal: Removal,
        cut: Option<QueueCut>,
    ) {
        item.ids().for_each(|id| player.song_is_back(id));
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
        t: Translator,
    ) {
        let user_id = auth.peek_user_id().unwrap_or_default();
        let sent = auth
            .call(api::curation_drop(drop_request(&item, removal)))
            .await;
        let unheard = sent.as_ref().is_err_and(may_still_arrive);
        if unheard && removal.is_drop() {
            self.show_toast(match removal {
                Removal::FromMix => t.undo_remove_from_mix_waiting(&item.title),
                _ => t.undo_drop_waiting(&item.title),
            });
            return;
        }
        if removal == Removal::Delete && sent.as_ref().is_err_and(may_be_deleted) {
            waiting_removals::remember(&user_id, &item, removal);
            if let Some(cut) = cut {
                self.pending_drops.write().keep_place(&item.song_id, cut);
            }
            return;
        }
        if !unheard {
            waiting_removals::forget(&user_id, &item);
        }
        match sent {
            // Kept somewhere else in the meantime.
            Ok(result) if result.action == CurationAction::ConfirmationRequired => {
                self.bring_back_here(player, &item, removal, cut);
                let reason = t.errors_code_import_already_in_library();
                self.show_toast(removal.failure(t, &item.title, reason));
            }
            Ok(result) if result.action == CurationAction::DeletedFromLibrary => {
                self.say_deleted(&item, t);
            }
            Ok(result) => {
                match result.action {
                    CurationAction::ProtectedAndUnstarred => {
                        item.ids().for_each(|id| player.song_is_back(id));
                        self.unhide_song(&item, removal);
                        self.lower_song(player, &item.song_id);
                        let mut message = t.library_kept_hidden_toast(&item.title);
                        if self.one_star_deletion().may_delete() {
                            message = format!("{message}. {}", t.guard_one_star_may_delete());
                        }
                        self.show_toast(message);
                    }
                    _ => {
                        self.prune_triage_entry(&item.song_id, item.discovery_track_id.as_deref());
                    }
                }
                self.notify_mix_drop_committed(&item.song_id, item.discovery_track_id.as_deref());
                if removal.is_drop() {
                    self.close_inspected_pick(&item.song_id, item.discovery_track_id.as_deref());
                }
                self.pending_drops.write().show(&item);
            }
            Err(e) => {
                self.bring_back_here(player, &item, removal, cut);
                self.show_toast(removal.failure(t, &item.title, &failure_reason(&e, t)));
            }
        }
    }

    fn say_deleted(&mut self, item: &PendingDropItem, t: Translator) {
        self.starred_tracks.write().retain(|t| t.id != item.song_id);
        self.show_toast(t.library_album_deleted_toast(&item.title));
        self.notify_mix_drop_committed(&item.song_id, item.discovery_track_id.as_deref());
        self.pending_drops.write().show(item);
    }

    /// Asks about a deletion without an answer until the server tells what became of it.
    async fn find_out(self, auth: Auth, player: PlayerContext, item: PendingDropItem) {
        let pauses = ui::deletion_looks(true).iter().copied();
        for pause in pauses.chain(std::iter::repeat(30_000)) {
            ui::sleep_ms(pause).await;
            self.settle_waiting_removals(auth, player).await;
            if !self.pending_drops.peek().waits(&item) {
                return;
            }
        }
    }

    async fn send_hide(
        mut self,
        auth: Auth,
        player: PlayerContext,
        item: PendingDropItem,
        cut: Option<QueueCut>,
        t: Translator,
    ) {
        let user_id = auth.peek_user_id().unwrap_or_default();
        let (star, rate) = hide_requests(&item);
        let unstarred = auth.call(api::curation_star(star)).await;
        let now = auth.peek_user_id();
        if now.as_ref() != Some(&user_id) {
            // The one star would come from whoever signed in since.
            waiting_removals::remember(&user_id, &item, Removal::Hide);
            if let (None, Err(e)) = (now, unstarred) {
                self.bring_back_here(player, &item, Removal::Hide, cut);
                self.show_toast(Removal::Hide.failure(t, &item.title, &failure_reason(&e, t)));
            }
            return;
        }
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
                self.bring_back_here(player, &item, Removal::Hide, cut);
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
    /// written down so that the next start can say if it got lost. When somebody else signed in,
    /// the server has refused all of it, so every note stays with `user_id`.
    pub(super) fn leave_removals(self, auth: Auth, user_id: &str) {
        let is_replaced = auth.peek_user_id().is_some_and(|now| now != user_id);
        for (item, removal) in self.pending_drops.peek().waiting() {
            if removal == Removal::Delete || is_replaced {
                waiting_removals::remember(user_id, item, removal);
            }
        }
        drop(self.undo.leave());
    }

    /// Ends the session after sending what can still be undone. What did not get through is given
    /// up, and `told` says so on the page that follows.
    pub async fn sign_out(mut self, mut auth: Auth, told: Notices) -> Result<(), ServerFnError> {
        let user_id = auth.peek_user_id().unwrap_or_default();
        for (item, removal) in self.pending_drops.peek().waiting() {
            waiting_removals::remember(&user_id, item, removal);
        }
        // One star that waits for Undo could delete a file, so it is not among what is sent now.
        self.ratings.take_back_all();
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
                if !removal.is_drop() {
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
        let (mut found, wait) = waiting_removals::of_listener(&user_id);
        if found.is_empty() {
            return;
        }
        let t = current_translator();
        // What this page sent itself waits for nobody, so a deletion that did arrive is told now.
        let sent_here = |(item, removal): &(PendingDropItem, Removal)| {
            *removal == Removal::Delete
                && self.pending_drops.peek().waits(item)
                && !self.undo.is_open(&item.undo_key())
        };
        let asked: Vec<_> = found.iter().filter(|removal| sent_here(removal)).cloned().collect();
        for (item, removal) in asked {
            if server_still_has(auth, &item.song_id).await == Some(false) {
                if waiting_removals::forget(&user_id, &item) {
                    self.say_deleted(&item, t);
                }
                found.retain(|other| *other != (item.clone(), removal));
            }
        }
        let undo = self.undo;
        let is_open = |item: &PendingDropItem| undo.is_open(&item.undo_key());
        for (item, removal) in &found {
            if removal.is_drop() && !is_open(item) {
                self.pending_drops.write().hide(item.clone(), *removal);
                self.mark_song_deleted(&item.song_id);
                item.ids().for_each(|id| player.song_is_gone(id));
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
            if removal.is_drop() {
                if due.contains(&(item.clone(), removal)) {
                    self.send_drop(auth, player, item, removal, None, t).await;
                } else {
                    self.unhide_song(&item, removal);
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
                let place = self.pending_drops.write().show(&item);
                self.bring_back_here(player, &item, removal, place);
                if is_mine {
                    lost.push((item, removal));
                }
            } else if is_mine && self.pending_drops.peek().waits(&item) {
                self.say_deleted(&item, t);
            } else {
                self.pending_drops.write().show(&item);
            }
        }
        if let Some(text) = not_removed_notice(t, &lost) {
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
        // The device can have gone since the question was asked.
        if self.says_device_is_away(player, &track) {
            return;
        }
        let removal = match classify_guard_mode(&preview) {
            GuardModalMode::HardBlocked => return,
            GuardModalMode::ListenerProtected => Removal::Hide,
            GuardModalMode::PermanentDelete => Removal::Delete,
            GuardModalMode::PendingDiscovery => Removal::drop_of(&track),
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

    /// Shows the song again everywhere. Navidrome gives a file that comes back its old ID.
    pub(super) fn song_returned(&mut self, song_id: &str) {
        if self.deleted_song_ids.peek().iter().any(|id| id == song_id) {
            self.deleted_song_ids.write().retain(|id| id != song_id);
        }
    }

    /// The Library has changed. What was deleted here can be in it again, from wherever it came.
    pub(super) async fn find_returned(mut self, auth: Auth) {
        let change = *self.library_rev.peek();
        let songs = self.deleted_song_ids.peek().clone();
        for song_id in songs.iter().rev() {
            if self.pending_drops.peek().is_hidden(song_id) {
                continue;
            }
            let there = server_still_has(auth, song_id).await;
            if *self.library_rev.peek() != change {
                return;
            }
            // It can have been deleted again meanwhile.
            if there == Some(true) && !self.pending_drops.peek().is_hidden(song_id) {
                self.song_returned(song_id);
            }
        }
        let albums = self.deleted_album_ids.peek().clone();
        for album_id in albums.iter().rev() {
            let found = auth.call(api::curation_album_guard_preview(album_id.clone())).await;
            if *self.library_rev.peek() != change {
                return;
            }
            let there = found.is_ok_and(|album| {
                album.deletable_tracks + album.pending_discovery_tracks + album.protected_tracks > 0
            });
            if there {
                self.deleted_album_ids.write().retain(|id| id != album_id);
            }
        }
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
            let words = deletion_failure_words(t, &album_name, &failure_reason(&err, t), still_there);
            studio.show_toast(words);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_star_says_what_the_listener_saw() {
        let track = PlayerTrack {
            id: "a".into(),
            ..PlayerTrack::default()
        };
        assert_eq!(rate_request(&track, 1, Some(0)).replaces, Some(vec![0]));
        assert_eq!(rate_request(&track, 3, Some(0)).replaces, None);
    }
}
