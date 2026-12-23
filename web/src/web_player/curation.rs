//! Track and album curation mutations (`keep_track`, `star_track`, `rate_track`,
//! `drop_track`, delete guard modals, and pending-drop queue operations) on `WebStudioContext`.

use dioxus::logger::tracing::warn;
use dioxus::prelude::*;
use shared::client::{
    CurationAction, DropAlbumRequest, DropTrackRequest, KeepTrackRequest, NavidromeSessionInfo,
    RateTrackRequest, StarTrackRequest,
};
use soulbeet_i18n::Translator;
use ui::{
    classify_album_guard_mode, classify_guard_mode, current_translator, friendly_error,
    AlbumDeletion, AlbumGuardModalMode, Auth, GuardModalMode, OneStarDeletion, PendingDropItem,
    PlayerContext, PlayerTrack, RatingEnd, RatingStep, Removal, SongRemovals,
};

use super::studio_context::WebStudioContext;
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

/// The song in the library, or the pick that has none yet.
fn rating_key(track: &PlayerTrack) -> &str {
    if track.id.is_empty() {
        track.discovery_track_id.as_deref().unwrap_or_default()
    } else {
        &track.id
    }
}

fn rate_request(track: &PlayerTrack, rating: u8) -> RateTrackRequest {
    RateTrackRequest {
        song_id: track.id.clone(),
        rating,
        discovery_track_id: track.discovery_track_id.clone(),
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
                let request = rate_request(&track, rating);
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
                        if auth.peek_user_id() == leaving_user {
                            crate::beacon::send("/api/curation/rate", &request);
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
            let answer = auth
                .call(api::curation_rate(rate_request(&track, rating)))
                .await;
            if *self.session_gen.peek() != session {
                return;
            }
            let end = match &answer {
                Ok(res) => {
                    let confirmed = res.rating.unwrap_or(rating).min(5);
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
                    // Whatever the listener chose since then is newer than this answer.
                    let final_rating = match end {
                        RatingEnd::Settled(has) => Some(has),
                        _ => None,
                    };
                    if !effective_id.is_empty() {
                        player.state_signal().write().apply_curation_update(
                            &effective_id,
                            res.starred,
                            final_rating,
                            false,
                        );
                        self.record_curation_override(&effective_id, res.starred, final_rating);
                        let mut stars = self.starred_tracks.write();
                        if let Some(slot) = stars.iter_mut().find(|t| t.id == effective_id) {
                            slot.rating = final_rating.unwrap_or(slot.rating);
                            if let Some(s) = res.starred {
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
                        self.show_toast(t.undo_rating_failed(&track.title, friendly_error(&e)));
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
                self.show_toast(result.message);
            }
            Ok(result) => {
                let mut message = result.message;
                match result.action {
                    CurationAction::DeletedFromLibrary => {
                        self.starred_tracks.write().retain(|t| t.id != item.song_id);
                    }
                    CurationAction::ProtectedAndUnstarred => {
                        self.unhide_song(&item, removal);
                        self.lower_song(player, &item.song_id);
                        if self.one_star_deletion().may_delete() {
                            message = format!("{message}. {}", current_translator().guard_one_star_may_delete());
                        }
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
                    self.show_toast(message);
                }
            }
            Err(e) => {
                self.unhide_song(&item, removal);
                let reason = friendly_error(&e);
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
                let reason = friendly_error(&e);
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
