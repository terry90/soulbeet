//! The favorites of the listener: how they are loaded, and what a press on a heart shows, sends
//! and takes back.

use std::collections::HashSet;
use std::future::Future;

use dioxus::fullstack::RequestError;
use dioxus::logger::tracing::warn;
use dioxus::prelude::*;
use shared::client::{CurationResult, NavidromeSessionInfo, StarTrackRequest};
use shared::failure::{Failure, FailureCode, RetryAdvice, Service};
use ui::{
    current_translator, hearts_back_text, Auth, HeartBack, HeartReason, PlayerContext, PlayerTrack,
};

use super::hearts::{self, favorite_of, heart_key, Heart};
use super::session::now_epoch_ms;
use super::studio_context::WebStudioContext;
use super::types::triage_guard_keys;
use crate::navidrome_web::fetch_starred_tracks;

/// Seconds between two tries to send what waits for the server.
const FIRST_WAIT: u32 = 10;
const LONGEST_WAIT: u32 = 300;

/// What is known about the list of favorites.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FavoritesState {
    /// The songs shown are those of the server.
    pub known: bool,
    /// The last time they could not be fetched.
    pub failed: bool,
    pub busy: bool,
}

fn failure_of(error: &ServerFnError) -> Option<Failure> {
    let ServerFnError::ServerError { details, .. } = error else {
        return None;
    };
    serde_json::from_value(details.clone()?).ok()
}

/// The server or the music server was not reached, or the session ended, so nothing was said
/// about the song itself. Soulbeet has no 404 for a song, that is the answer of a proxy while it
/// restarts.
fn may_work_later(error: &ServerFnError) -> bool {
    let later = |code: u16| matches!(code, 401 | 403 | 404 | 408 | 429) || code >= 500;
    match error {
        ServerFnError::Request(RequestError::Status(_, code)) => later(*code),
        // Something else than Soulbeet answered, such as the sign-in page of a proxy.
        ServerFnError::Request(_) | ServerFnError::Deserialization(_) => true,
        ServerFnError::ServerError { code, .. } => {
            later(*code)
                || failure_of(error)
                    .is_some_and(|failure| failure.retry == RetryAdvice::SameSourceLater)
        }
        _ => false,
    }
}

fn account(info: &NavidromeSessionInfo) -> (String, String) {
    (info.base_url.clone(), info.username.clone())
}

/// Loads the favorites of whoever is signed in, and sends what waits for the server as soon as
/// it can be reached.
pub(super) fn use_favorites(auth: Auth, studio: WebStudioContext, player: PlayerContext) {
    let linked_account = use_memo(move || {
        let session = (studio.session_gen)();
        let boot = studio.bootstrap.read();
        let info = boot.as_ref()?.navidrome.as_ref()?;
        Some((session, account(info)))
    });
    use_effect(move || {
        let mut studio = studio;
        if linked_account().is_some() {
            studio.starred_tracks.set(Vec::new());
            studio.favorites.set(FavoritesState::default());
            studio.bring_back_hearts(auth, player);
            spawn(studio.load_favorites(auth));
        }
    });
    use_effect(move || {
        let mut studio = studio;
        // Nobody can tell yet whether a music server is linked.
        if (studio.bootstrap_loaded)() && studio.bootstrap.read().is_none() {
            studio.favorites.write().failed = true;
        }
    });
    use_effect(move || {
        let known = studio.favorites.read().known;
        if known && (studio.ws_connected)() && !player.offline_only() {
            studio.in_provider(studio.send_waiting_hearts(auth, player));
        }
    });
    use_future(move || async move {
        let mut wait = FIRST_WAIT;
        loop {
            ui::sleep_ms(wait * 1_000).await;
            let studio = studio;
            if studio.hearts.peek().waiting().is_empty() {
                wait = FIRST_WAIT;
            } else {
                studio.send_waiting_hearts(auth, player).await;
                wait = (wait * 2).min(LONGEST_WAIT);
            }
        }
    });
}

impl WebStudioContext {
    /// Lives as long as the player, also when the row or the page it started on is gone.
    fn in_provider(&self, task: impl Future<Output = ()> + 'static) {
        dioxus::core::Runtime::current().in_scope(self.hearts.origin_scope(), || spawn(task));
    }

    /// Whether a music server is linked. None until that is known.
    pub fn is_linked(&self) -> Option<bool> {
        self.bootstrap
            .read()
            .as_ref()
            .map(|boot| boot.navidrome.is_some())
    }

    /// Asks again, also when the page that wants it is left before the answer.
    pub fn reload_favorites(self, auth: Auth) {
        self.in_provider(self.load_favorites(auth));
    }

    /// Asks the music server for the favorites. What is shown stays when that fails.
    pub(super) async fn load_favorites(mut self, auth: Auth) {
        let Some(user) = auth.peek_user_id() else {
            return;
        };
        let session = *self.session_gen.peek();
        let request = self.favorites_request.peek().wrapping_add(1);
        self.favorites_request.set(request);
        self.favorites.write().busy = true;
        let is_current = move || {
            *self.favorites_request.peek() == request
                && *self.session_gen.peek() == session
                && auth.peek_user_id().as_ref() == Some(&user)
        };

        if self.bootstrap.peek().is_none() {
            let boot = auth.call(api::get_client_bootstrap()).await;
            if !is_current() {
                return;
            }
            match boot {
                Ok(boot) => {
                    // With a music server, this loads the favorites as well.
                    self.favorites.set(FavoritesState::default());
                    self.bootstrap.set(Some(boot));
                }
                Err(_) => self.favorites.set(FavoritesState {
                    failed: true,
                    ..Default::default()
                }),
            }
            return;
        }

        let linked = |studio: &Self| {
            (studio.bootstrap.peek().as_ref()).and_then(|boot| boot.navidrome.clone())
        };
        let Some(info) = linked(&self) else {
            self.favorites.set(FavoritesState::default());
            return;
        };
        let read = loop {
            let before = self.hearts.peek().changes();
            let read = fetch_starred_tracks(&info).await;
            if !is_current() || linked(&self).as_ref().map(account) != Some(account(&info)) {
                return;
            }
            // A heart pressed or settled in the meantime may or may not be in the answer.
            if read.is_err() || self.hearts.peek().changes() == before {
                break read;
            }
        };
        match read {
            Ok(favorites) => self.take_favorites(auth, favorites),
            Err(error) => {
                warn!("Navidrome getStarred2 failed: {error}");
                let mut state = self.favorites.write();
                state.failed = true;
                state.busy = false;
            }
        }
    }

    fn take_favorites(&mut self, auth: Auth, mut favorites: Vec<PlayerTrack>) {
        let settled = self
            .hearts
            .write()
            .keep_in(&mut favorites, &self.starred_tracks.peek());
        for heart in settled {
            self.release_heart(auth, &heart.track);
        }
        // What was pressed here before may have been changed elsewhere since.
        let ids: HashSet<&str> = favorites.iter().map(|track| track.id.as_str()).collect();
        let outdated: Vec<(String, bool)> = {
            let hearts = self.hearts.peek();
            (self.curation_overrides.peek().iter())
                .filter(|(id, _)| hearts.get(id).is_none())
                .map(|(id, shown)| (id, shown.starred, ids.contains(id.as_str())))
                .filter(|(_, shown, now)| shown.is_some_and(|shown| shown != *now))
                .map(|(id, _, now)| (id.clone(), now))
                .collect()
        };
        for (id, starred) in outdated {
            self.record_curation_override(&id, Some(starred), None);
        }
        if *self.starred_tracks.peek() != favorites {
            self.starred_tracks.set(favorites);
        }
        let ready = FavoritesState {
            known: true,
            ..Default::default()
        };
        if *self.favorites.peek() != ready {
            self.favorites.set(ready);
        }
    }

    /// Adds a song to the favorites or takes it off. It shows at once, and goes back with a
    /// reason when the server does not do it.
    pub fn star_track(
        &mut self,
        auth: Auth,
        player: PlayerContext,
        track: PlayerTrack,
        starred: bool,
    ) {
        let key = heart_key(&track).to_string();
        let guard_keys = triage_guard_keys(track.discovery_track_id.as_deref(), &track.id);
        // Keep or Drop of the same song is on its way.
        let is_decided = self.hearts.peek().get(&key).is_none()
            && (guard_keys.iter()).any(|key| self.in_flight_triage.peek().contains(key));
        if key.is_empty() || (starred && track.is_discovery && is_decided) {
            return;
        }
        // A new press decides, whatever Undo still holds back.
        self.undo.withdraw(&ui::heart_undo_key(&key));
        if self.press_heart(auth, player, &track, starred)
            && !player.state_signal().peek().offline_only
        {
            let mut studio = *self;
            self.in_provider(async move {
                if let Some(back) = studio.send_heart(auth, player, key).await {
                    studio.tell_hearts_back(&[back]);
                }
            });
        }
    }

    /// A press in a list of favorites, which the song leaves with its heart. The server hears of
    /// it when Undo is over.
    pub fn star_among_favorites(
        &mut self,
        auth: Auth,
        player: PlayerContext,
        track: PlayerTrack,
        starred: bool,
    ) {
        if starred {
            self.star_track(auth, player, track, true);
            return;
        }
        let mut studio = *self;
        let key = heart_key(&track).to_string();
        self.press_heart(auth, player, &track, false);
        self.hearts.write().hold(&key, now_epoch_ms());
        self.store_heart(auth, &track);
        let title = track.title.clone();
        let (sent, left, left_track) = (key.clone(), key.clone(), track.clone());
        ui::offer_heart_back(
            self.undo,
            &key,
            &title,
            move || studio.star_track(auth, player, track, true),
            move || async move {
                studio.hearts.write().release(&sent);
                if player.state_signal().peek().offline_only {
                    return;
                }
                if let Some(back) = studio.send_heart(auth, player, sent).await {
                    studio.tell_hearts_back(&[back]);
                }
            },
            move || {
                // It is also written down, for a page that opens before this arrives.
                let request = (studio.hearts.write().release(&left)).map(star_request);
                studio.store_heart(auth, &left_track);
                if let Some(request) =
                    request.filter(|_| !player.state_signal().peek().offline_only)
                {
                    crate::beacon::send("/api/curation/star", &request);
                }
            },
        );
    }

    /// Shows a press and writes it down. Whether the server has to be asked now.
    fn press_heart(
        &mut self,
        auth: Auth,
        player: PlayerContext,
        track: &PlayerTrack,
        starred: bool,
    ) -> bool {
        let key = heart_key(track);
        let place = (self.starred_tracks.peek().iter()).position(|song| song.id == key);
        let open = self.hearts.peek().get(key).cloned();
        let ask = self.hearts.write().press(track, starred, place);
        if self.hearts.peek().get(key).is_none() {
            // Taken back before anything was sent.
            if let Some(open) = open {
                self.release_heart(auth, &open.track);
                self.take_heart_back(player, &open);
            }
            return false;
        }
        self.show_heart(player, track, starred, 0);
        self.store_heart(auth, track);
        ask
    }

    fn store_heart(&self, auth: Auth, track: &PlayerTrack) {
        if let Some(user) = auth.peek_user_id() {
            hearts::store(&user, track, self.hearts.peek().get(heart_key(track)));
        }
    }

    /// Nothing is left to ask for this song.
    fn release_heart(&mut self, auth: Auth, track: &PlayerTrack) {
        self.store_heart(auth, track);
        if !track.is_discovery {
            return;
        }
        for key in triage_guard_keys(track.discovery_track_id.as_deref(), &track.id) {
            if self.optimistic_kept.peek().contains(&key) {
                self.optimistic_kept.write().remove(&key);
            }
            if self.in_flight_triage.peek().contains(&key) {
                self.in_flight_triage.write().remove(&key);
            }
        }
    }

    /// The song everywhere it is shown. A heart keeps a Discovery song, too.
    fn show_heart(
        &mut self,
        player: PlayerContext,
        track: &PlayerTrack,
        starred: bool,
        place: usize,
    ) {
        let keeps = starred && track.is_discovery;
        let discovery_id = track
            .discovery_track_id
            .as_deref()
            .filter(|id| !id.is_empty());
        if !track.id.is_empty() {
            player.state_signal().write().apply_curation_update(
                &track.id,
                Some(starred),
                None,
                keeps,
            );
            self.record_curation_override_with_discovery(
                &track.id,
                Some(starred),
                None,
                keeps.then_some(false),
            );
            self.place_in_favorites(track, &track.id, starred, place);
        }
        if !keeps {
            return;
        }
        for key in triage_guard_keys(track.discovery_track_id.as_deref(), &track.id) {
            self.in_flight_triage.write().insert(key.clone());
            self.optimistic_kept.write().insert(key);
        }
        if let Some(id) = discovery_id.filter(|id| *id != track.id) {
            player
                .state_signal()
                .write()
                .apply_curation_update(id, Some(starred), None, true);
        }
        if let Some(shown) = self.inspected_track.write().as_mut() {
            let same_file = !track.id.is_empty() && shown.id == track.id;
            if same_file
                || (discovery_id.is_some() && shown.discovery_track_id.as_deref() == discovery_id)
            {
                shown.starred = starred;
                shown.is_discovery = false;
                shown.days_remaining = None;
            }
        }
    }

    fn place_in_favorites(&mut self, track: &PlayerTrack, id: &str, starred: bool, place: usize) {
        let there = self.starred_tracks.peek().iter().any(|song| song.id == id);
        // A list that is not known yet does not begin with the one song that was pressed.
        if id.is_empty() || there == starred || !self.favorites.peek().known {
            return;
        }
        let mut favorites = self.starred_tracks.write();
        if !starred {
            favorites.retain(|song| song.id != id);
            return;
        }
        let place = place.min(favorites.len());
        favorites.insert(place, favorite_of(track, id));
    }

    /// Asks the server until it has what the listener wants last. Returns a heart that went back.
    async fn send_heart(
        mut self,
        auth: Auth,
        player: PlayerContext,
        mut key: String,
    ) -> Option<HeartBack> {
        let user = auth.peek_user_id()?;
        let session = *self.session_gen.peek();
        loop {
            let heart = self.hearts.write().send(&key)?;
            let answer = auth.call(api::curation_star(star_request(&heart))).await;
            if session != *self.session_gen.peek() || auth.peek_user_id().as_ref() != Some(&user) {
                return None;
            }
            match answer {
                Ok(done) => key = self.heart_settled(auth, player, &heart, &done)?,
                Err(error) if may_work_later(&error) => {
                    warn!("A heart waits for the server: {error}");
                    self.hearts.write().lost(&key);
                    return None;
                }
                Err(error) => {
                    let back = self.hearts.write().refused(&key);
                    self.release_heart(auth, &heart.track);
                    let back = back?;
                    self.take_heart_back(player, &back);
                    return Some(HeartBack {
                        title: back.track.title,
                        starred: back.wished,
                        reason: refusal(&error),
                    });
                }
            }
        }
    }

    fn tell_hearts_back(&mut self, hearts: &[HeartBack]) {
        if let Some(text) = hearts_back_text(current_translator(), hearts) {
            self.show_toast(text);
        }
    }

    /// Returns the key to ask with again when the listener wants something else by now.
    fn heart_settled(
        &mut self,
        auth: Auth,
        player: PlayerContext,
        heart: &Heart,
        done: &CurationResult,
    ) -> Option<String> {
        let track = &heart.track;
        let discovery_id = track.discovery_track_id.as_deref();
        let id = if done.song_id.is_empty() {
            &track.id
        } else {
            &done.song_id
        };
        let next = self.hearts.write().answered(heart, id);
        self.release_heart(auth, track);
        if let Some(open) = (next.as_ref()).and_then(|key| self.hearts.peek().get(key).cloned()) {
            self.store_heart(auth, &open.track);
        }
        let kept = done.promoted_discovery || (heart.wished && track.is_discovery);
        // A press that is still open shows what the listener wants.
        let starred = match &next {
            Some(_) => !heart.wished,
            None => done.starred.unwrap_or(heart.wished),
        };
        if !id.is_empty() {
            player
                .state_signal()
                .write()
                .apply_curation_update(id, Some(starred), None, kept);
            self.record_curation_override_with_discovery(
                id,
                Some(starred),
                None,
                kept.then_some(false),
            );
            if track.id != *id {
                self.place_in_favorites(track, &track.id, false, 0);
            }
            self.place_in_favorites(track, id, starred, 0);
        }
        if track.is_discovery && !kept {
            // It is still up to Keep and Drop, unlike what the first press showed.
            if let Some(shown) = self.curation_overrides.write().get_mut(id) {
                shown.is_discovery = None;
            }
        }
        if kept {
            {
                let mut state = player.state_signal();
                let mut state = state.write();
                state.finalize_promoted_discovery(id, discovery_id);
                if !track.id.is_empty() && track.id != *id {
                    state.finalize_promoted_discovery(&track.id, discovery_id);
                }
            }
            self.finalize_inspected_promoted_discovery(id, &track.id, discovery_id);
            self.prune_triage_entry(id, discovery_id);
        }
        if next.is_none() {
            let t = current_translator();
            match (kept, done.archival_upgrade_queued) {
                (true, true) => self.show_toast(t.player_heart_kept_upgrade(&track.title)),
                (true, false) => self.show_toast(t.player_heart_kept(&track.title)),
                (false, true) => self.show_toast(t.player_heart_upgrade(&track.title)),
                (false, false) => {}
            }
        }
        next
    }

    /// Everything looks as before the press, and the song stands where it stood.
    fn take_heart_back(&mut self, player: PlayerContext, heart: &Heart) {
        let track = &heart.track;
        let discovery_id = track
            .discovery_track_id
            .as_deref()
            .filter(|id| !id.is_empty());
        let had_kept = track.is_discovery && heart.wished;
        let shown = PlayerTrack {
            is_discovery: false,
            ..track.clone()
        };
        self.show_heart(player, &shown, track.starred, heart.place.unwrap_or(0));
        if !had_kept {
            return;
        }
        if !track.id.is_empty() {
            self.record_curation_override_with_discovery(&track.id, None, None, Some(true));
        }
        {
            let mut state = player.state_signal();
            let mut state = state.write();
            if let Some(id) = discovery_id.filter(|_| track.id.is_empty()) {
                state.apply_curation_update(id, Some(track.starred), None, false);
            }
            state.restore_discovery_state(&track.id, discovery_id, track.days_remaining);
        }
        if let Some(shown) = self.inspected_track.write().as_mut() {
            let same_file = !track.id.is_empty() && shown.id == track.id;
            if same_file
                || (discovery_id.is_some() && shown.discovery_track_id.as_deref() == discovery_id)
            {
                shown.starred = track.starred;
                shown.is_discovery = true;
                shown.discovery_track_id = track.discovery_track_id.clone();
                shown.days_remaining = track.days_remaining;
            }
        }
    }

    /// Shows what an earlier page of this listener left open. It is sent once the favorites are
    /// known, because the server may have it already. What waits for Undo in another page is left
    /// to that page, and looked for again after that.
    fn bring_back_hearts(&mut self, auth: Auth, player: PlayerContext) {
        let Some(user) = auth.peek_user_id() else {
            return;
        };
        let (open, held) = hearts::stored(&user);
        for (track, starred) in open {
            if self.hearts.peek().get(heart_key(&track)).is_none() {
                self.hearts.write().press(&track, starred, None);
                self.show_heart(player, &track, starred, 0);
            }
        }
        let Some(held) = held else { return };
        let mut studio = *self;
        let session = *self.session_gen.peek();
        self.in_provider(async move {
            ui::sleep_ms(held).await;
            if session == *studio.session_gen.peek() {
                studio.bring_back_hearts(auth, player);
                studio.send_waiting_hearts(auth, player).await;
            }
        });
    }

    /// One after the other, and only until one finds that the server is still away.
    async fn send_waiting_hearts(mut self, auth: Auth, player: PlayerContext) {
        let mut back = Vec::new();
        let waiting = self.hearts.peek().waiting();
        for key in waiting {
            if player.state_signal().peek().offline_only || !self.favorites.peek().known {
                break;
            }
            back.extend(self.send_heart(auth, player, key.clone()).await);
            if self.hearts.peek().waiting().contains(&key) {
                break;
            }
        }
        self.tell_hearts_back(&back);
    }
}

fn star_request(heart: &Heart) -> StarTrackRequest {
    StarTrackRequest {
        song_id: heart.track.id.clone(),
        starred: heart.wished,
        discovery_track_id: heart.track.discovery_track_id.clone(),
    }
}

fn refusal(error: &ServerFnError) -> HeartReason {
    let is_gone = failure_of(error).is_some_and(|failure| {
        // Soulbeet looked for the song in vain, or it went before Navidrome was asked for the heart.
        failure.code == FailureCode::UnknownHandle
            || (failure.cause).is_some_and(|cause| {
                cause.service == Service::Navidrome && cause.status == Some(70)
            })
    });
    if is_gone {
        HeartReason::Gone
    } else {
        HeartReason::Refused
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use shared::failure::Stage;

    fn answer(code: u16, failure: Option<Failure>) -> ServerFnError {
        ServerFnError::ServerError {
            message: "no".into(),
            code,
            details: failure.and_then(|failure| serde_json::to_value(failure).ok()),
        }
    }

    #[test]
    fn a_song_that_is_gone_is_told_from_a_change_that_was_refused() {
        let gone = Failure::new(
            FailureCode::UnknownHandle,
            Stage::Input,
            RetryAdvice::NotRetryable,
            "This song is no longer in your library.",
        );
        assert_eq!(refusal(&answer(409, Some(gone))), HeartReason::Gone);
        let navidrome = |status| {
            let message = "Navidrome error 70: data not found";
            Failure::new(
                FailureCode::NavidromeRefused,
                Stage::LibraryCheck,
                RetryAdvice::NotRetryable,
                message,
            )
            .with_cause(Service::Navidrome, Some(status), message)
        };
        assert_eq!(
            refusal(&answer(409, Some(navidrome(70)))),
            HeartReason::Gone
        );
        assert_eq!(
            refusal(&answer(409, Some(navidrome(50)))),
            HeartReason::Refused
        );
        for failure in [navidrome(70), navidrome(50)] {
            assert!(!may_work_later(&answer(409, Some(failure))));
        }
    }

    #[test]
    fn what_a_proxy_says_while_soulbeet_restarts_takes_no_heart_back() {
        assert!(may_work_later(&ServerFnError::Deserialization(
            "expected value".into()
        )));
        for code in [404, 502, 503] {
            let status = RequestError::Status("not found".into(), code);
            assert!(may_work_later(&ServerFnError::Request(status)), "{code}");
            assert!(may_work_later(&answer(code, None)), "{code}");
        }
        let away = Failure::new(
            FailureCode::NavidromeUnreachable,
            Stage::LibraryCheck,
            RetryAdvice::SameSourceLater,
            "Navidrome did not answer.",
        );
        assert!(may_work_later(&answer(409, Some(away))));
    }
}
