//! Hearts on the desktop: the favorites change at the press, a heart taken off in their list waits
//! for Undo, and what the server did not take is shown as it was, with a sentence that says why.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use client_core::error::CoreResult;
use client_core::models::{OutboxMutation, RefusedDecision};
use client_core::{
    DeletionRefusal, HeartRefusal, RatingRefusal, RefusedDeletion, RefusedHeart, RefusedRating,
    SoulbeetCore,
};
use dioxus::prelude::*;
use ui::{
    heart_undo_key, hearts_back_text, keep_failed, song_ids, HeartBack, HeartReason, PendingDropItem,
    PlayerContext, PlayerTrack, Removal, SongDecision, Translator,
};

use super::{
    load_pending_discovery_tracks, load_tracks_by_ids, spawn_studio_task, AccountTasks,
    DesktopStudio, SyncUiStatus,
};

/// Hearts pressed since the sign-in. With those that a read of the favorites does not have yet, a
/// list is right without reading all of them again.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PressedHearts {
    presses: Vec<Press>,
    clock: u64,
}

#[derive(Debug, Clone, PartialEq)]
struct Press {
    number: u64,
    track: PlayerTrack,
    starred: bool,
    /// When the local copy got it.
    saved: Option<u64>,
}

impl PressedHearts {
    fn tick(&mut self) -> u64 {
        self.clock += 1;
        self.clock
    }

    /// Notes a press, the last one of its song counts, and returns its number.
    pub(super) fn press(&mut self, track: &PlayerTrack, starred: bool) -> u64 {
        self.forget(&track.id);
        let number = self.tick();
        self.presses.push(Press {
            number,
            track: track.clone(),
            starred,
            saved: None,
        });
        number
    }

    pub(super) fn saved(&mut self, number: u64) {
        let now = self.tick();
        for press in &mut self.presses {
            if press.number == number {
                press.saved = Some(now);
            }
        }
    }

    fn forget(&mut self, song: &str) {
        self.presses.retain(|press| press.track.id != song);
    }

    /// Takes a press back that could not be saved. False when its song was pressed again since.
    pub(super) fn take_back(&mut self, number: u64) -> bool {
        let before = self.presses.len();
        self.presses.retain(|press| press.number != number);
        self.presses.len() < before
    }

    /// When a read of the favorites begins that has everything saved so far.
    pub fn now(&self) -> u64 {
        self.clock
    }

    /// `favorites` as they were read at `began`, with the presses they do not have.
    fn over(&self, favorites: &[PlayerTrack], began: u64) -> Vec<PlayerTrack> {
        let mut pressed: HashMap<&str, &Press> = (self.presses.iter())
            .filter(|press| press.saved.is_none_or(|saved| saved > began))
            .map(|press| (press.track.id.as_str(), press))
            .collect();
        if pressed.is_empty() {
            return favorites.to_vec();
        }
        let stay: Vec<PlayerTrack> = (favorites.iter())
            .filter(|song| {
                pressed
                    .remove(song.id.as_str())
                    .is_none_or(|press| press.starred)
            })
            .cloned()
            .collect();
        let new: HashSet<&str> = pressed.into_keys().collect();
        (self.presses.iter().rev())
            .filter(|press| press.starred && new.contains(press.track.id.as_str()))
            .map(|press| PlayerTrack {
                starred: true,
                ..press.track.clone()
            })
            .chain(stay)
            .collect()
    }
}

fn back(heart: &RefusedHeart) -> HeartBack {
    HeartBack {
        title: heart.title.clone(),
        starred: heart.starred,
        reason: match heart.reason {
            HeartRefusal::Gone => HeartReason::Gone,
            HeartRefusal::Refused => HeartReason::Refused,
            HeartRefusal::Unsent => HeartReason::Unsent,
        },
    }
}

pub(super) fn unsaved_text(track: &PlayerTrack, starred: bool, t: Translator) -> String {
    let back = HeartBack {
        title: track.title.clone(),
        starred,
        reason: HeartReason::Unsaved,
    };
    hearts_back_text(t, &[back]).unwrap_or_default()
}

/// One notice for all songs that were not deleted at the same time.
fn undeleted_text(t: Translator, songs: &[RefusedDeletion]) -> Option<String> {
    let first = songs.first()?;
    let is_common = songs.iter().all(|song| song.reason == first.reason);
    let reason = match first.reason {
        _ if !is_common => t.player_heart_reason_refused(),
        DeletionRefusal::NotRemoved => t.errors_code_delete_failed(),
        DeletionRefusal::Refused => t.player_heart_reason_refused(),
        DeletionRefusal::Unsent => t.player_heart_reason_unsent(),
    };
    Some(match songs {
        [song] => Removal::Delete.failure(t, &song.title, reason),
        _ => t.undo_deletes_failed(songs.len() as u64, reason),
    })
}

/// One notice for all ratings that waited and were not sent.
fn unsent_ratings_text(t: Translator, ratings: &[RefusedRating]) -> Option<String> {
    Some(match ratings {
        [] => return None,
        [one] if one.reason == RatingRefusal::Newer => t.player_rating_newer_kept(&one.title),
        [one] => t.player_rating_old_star_not_sent(&one.title),
        _ => t.player_ratings_not_sent(ratings.len() as u64),
    })
}

/// Shows how many changes wait and how many failed.
pub(super) async fn count_changes(
    core: &SoulbeetCore,
    mut status: Signal<SyncUiStatus>,
    current: impl Fn() -> bool,
) {
    let waiting = core.outbox().pending_count().await.unwrap_or(0);
    let failed = core
        .outbox()
        .dead_lettered()
        .await
        .map_or(0, |rows| rows.len());
    let shown = status.peek();
    let is_new = (shown.pending_outbox_count, shown.dead_letter_count) != (waiting, failed);
    drop(shown);
    if is_new && current() {
        let mut status = status.write();
        status.pending_outbox_count = waiting;
        status.dead_letter_count = failed;
    }
}

struct Refused {
    keeps: Vec<RefusedDecision>,
    hearts: Vec<RefusedHeart>,
    deletions: Vec<RefusedDeletion>,
    ratings: Vec<RefusedRating>,
}

/// What went back since the last look. The listener hears of it now, so it counts as failed no more.
async fn take_refused(
    core: &SoulbeetCore,
    status: Signal<SyncUiStatus>,
    current: impl Fn() -> bool,
) -> CoreResult<Refused> {
    let refused = Refused {
        keeps: core.take_refused_decisions().await?,
        hearts: core.take_refused_hearts().await?,
        deletions: core.take_refused_deletions().await?,
        ratings: core.take_refused_ratings().await?,
    };
    count_changes(core, status, current).await;
    Ok(refused)
}

impl DesktopStudio {
    /// The favorites as every list shows and plays them: with the hearts pressed since they were
    /// read, and without a song that waits for Undo. `began` is [`PressedHearts::now`] before that.
    pub fn favorites_now(self, read: &[PlayerTrack], began: u64) -> Vec<PlayerTrack> {
        let leaving = self.pending_drops.read();
        let mut songs = self.pressed_hearts.read().over(read, began);
        if leaving.hidden_ids().next().is_some() {
            songs.retain(|song| !leaving.waits(&PendingDropItem::from(song)));
        }
        songs
    }

    /// The local copy changed. The favorites know already and are not read again.
    pub(super) fn bump_library_for_heart(&mut self) {
        self.heart_bumps += 1;
        self.bump_library();
    }

    /// Changes whenever the favorites have to be read again.
    pub fn favorites_revision(self) -> u64 {
        (self.library_revision)().wrapping_sub((self.heart_bumps)())
    }

    /// Adds a song of the library to the favorites or takes it off.
    pub(super) fn star_track(&mut self, player: PlayerContext, track: PlayerTrack, starred: bool) {
        // A new press decides, whatever Undo still holds back.
        self.undo.withdraw(&heart_undo_key(&track.id));
        self.press_heart(player, track, starred, false);
    }

    /// `undone` puts a heart back that was taken off a moment ago.
    fn press_heart(&mut self, player: PlayerContext, track: PlayerTrack, starred: bool, undone: bool) {
        let Some(core) = self.core.peek().clone().filter(|_| !track.id.is_empty()) else {
            return;
        };
        self.show_heart(player, &track.id, starred);
        let number = self.pressed_hearts.write().press(&track, starred);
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
                tracing::warn!("Could not save a favorite: {err}");
                // A newer press of the same song decides.
                if studio.pressed_hearts.write().take_back(number) {
                    studio.show_heart(player, &track.id, !starred);
                    studio.notices.show(unsaved_text(&track, starred, t));
                }
                return;
            }
            studio.pressed_hearts.write().saved(number);
            if starred {
                studio.decisions.say(t.player_favorited());
            }
            // The song goes back to a place only the local copy knows.
            if undone {
                studio.bump_library();
            } else {
                studio.bump_library_for_heart();
            }
            studio.send_curation(&core).await;
        });
    }

    /// A press in a list of favorites, which the song leaves with its heart. The server hears of
    /// it when Undo is over.
    pub fn star_among_favorites(
        &mut self,
        player: PlayerContext,
        track: PlayerTrack,
        starred: bool,
    ) {
        let core = self.core.peek().clone();
        let Some(core) = core.filter(|_| !starred && !track.id.is_empty()) else {
            self.decide(player, track, SongDecision::Favorite(starred));
            return;
        };
        if self.says_device_is_away(player, &track) {
            return;
        }
        let mut studio = *self;
        self.show_heart(player, &track.id, false);
        let number = self.pressed_hearts.write().press(&track, false);

        let (saving, pressed) = (core.clone(), track.clone());
        spawn_studio_task(self.core, async move {
            let saved = saving.take_heart_off_with_undo(&pressed.id).await;
            if !studio.is_current_core(&saving) {
                return;
            }
            match saved {
                Ok(()) => {
                    studio.pressed_hearts.write().saved(number);
                    studio.bump_library_for_heart();
                }
                Err(err) => {
                    tracing::warn!("Could not save a favorite: {err}");
                    if studio.pressed_hearts.write().take_back(number) {
                        studio.undo.withdraw(&heart_undo_key(&pressed.id));
                        studio.show_heart(player, &pressed.id, true);
                        let t = studio.settings_translator();
                        studio.notices.show(unsaved_text(&pressed, false, t));
                    }
                }
            }
        });

        let (song, title) = (track.id.clone(), track.title.clone());
        let (sent, left) = ((core.clone(), song.clone()), (core, song.clone()));
        ui::offer_heart_back(
            self.undo,
            &song,
            &title,
            move || studio.press_heart(player, track, true, true),
            move || async move {
                let (core, song) = sent;
                if let Err(err) = core.send_heart(&song).await {
                    tracing::warn!("A favorite is sent a little later: {err}");
                }
                if studio.is_current_core(&core) {
                    studio.send_curation(&core).await;
                }
            },
            move || async move {
                let (core, song) = left;
                if let Err(err) = core.send_heart(&song).await {
                    tracing::warn!("A favorite is sent a little later: {err}");
                }
            },
        );
    }

    fn show_heart(&mut self, player: PlayerContext, song: &str, starred: bool) {
        self.change_players(player, |state| {
            state.apply_curation_update(song, Some(starred), None, false);
        });
        if let Some(track) = self.inspected_track.write().as_mut() {
            if track.id == song {
                track.starred = starred;
            }
        }
        self.push_mini_snapshot(player);
    }

    /// The queue of changes has put the songs back already, this shows it and says why. Every kind
    /// is asked for here and nowhere else, so each refused change is told once. True if there was one.
    pub(super) async fn tell_refused_changes(mut self, core: &Arc<SoulbeetCore>) -> bool {
        let telling = self.telling.peek().clone();
        let _alone = telling.lock().await;
        if !self.is_current_core(core) {
            return false;
        }
        let notes = self.notes();
        let taken = take_refused(core, self.sync_status, || self.is_current_core(core)).await;
        let Refused { keeps, hearts, deletions, ratings } = match taken {
            Ok(refused) => refused,
            Err(err) => {
                tracing::warn!("Could not read which changes were refused: {err}");
                return false;
            }
        };
        // A song that its Keep or its heart was to keep waits for a decision again, or leaves with
        // its season.
        let ids: Vec<String> = keeps
            .iter()
            .map(|keep| &keep.song_id)
            .chain(hearts.iter().map(|heart| &heart.song_id))
            .cloned()
            .collect();
        let mut picks = Vec::new();
        if !ids.is_empty() {
            picks.extend(load_pending_discovery_tracks(core, false).await.into_iter().map(|(pick, _)| pick));
            let seasonal = load_tracks_by_ids(core, &ids).await.into_iter();
            picks.extend(seasonal.filter(PlayerTrack::leaves_with_season));
        }
        if !self.is_current_core(core) {
            return false;
        }
        let player = self.player();
        let pick = |song: &str| picks.iter().find(|pick| pick.id == song);
        for keep in &keeps {
            self.show_given_back(player, &keep.song_id, pick(&keep.song_id), None);
            let ids = song_ids(keep.discovery_track_id.as_deref(), &keep.song_id);
            self.decisions.end_refused(&ids);
        }
        for heart in &hearts {
            self.pressed_hearts.write().forget(&heart.song_id);
            let pick = pick(&heart.song_id);
            self.show_given_back(player, &heart.song_id, pick, Some(!heart.starred));
            if let Some(pick) = pick {
                let ids = song_ids(pick.discovery_track_id.as_deref(), &pick.id);
                self.decisions.end_refused(&ids);
            }
        }
        for song in &deletions {
            notes.forget_deletion(&song.song_id);
            player.song_is_back(&song.song_id);
            let cut = self.taken_out.write().remove(&song.song_id);
            if let Some(cut) = cut {
                player.restore_to_queue(cut);
            }
        }
        for song in &ratings {
            self.show_kept_rating(player, song);
        }
        let t = self.settings_translator();
        let hearts: Vec<HeartBack> = hearts.iter().map(back).collect();
        let not_kept = match keeps.as_slice() {
            [] => None,
            [one] => Some(match pick(&one.song_id) {
                Some(track) => keep_failed(t, track, t.errors_try_again()),
                None => t.player_keep_failed(&one.title, t.errors_try_again()),
            }),
            _ => Some(t.player_decisions_failed().to_string()),
        };
        let told = [
            undeleted_text(t, &deletions),
            not_kept,
            hearts_back_text(t, &hearts),
            unsent_ratings_text(t, &ratings),
        ];
        let told: Vec<String> = told.into_iter().flatten().collect();
        if told.is_empty() {
            return false;
        }
        self.push_mini_snapshot(player);
        self.tell_outcome(ids, told.join(" "), true);
        self.bump_library();
        self.fetch_missing(core, &deletions).await;
        true
    }

    /// The rows of deleted songs left the library here. What the server did not give back at once
    /// comes with a sync, on its own because this may run at the end of another one.
    async fn fetch_missing(self, core: &Arc<SoulbeetCore>, deletions: &[RefusedDeletion]) {
        let mut is_missing = false;
        for song in deletions {
            is_missing |= matches!(core.get_track(&song.song_id).await, Ok(None));
        }
        if !is_missing {
            return;
        }
        let (mut studio, core) = (self, core.clone());
        spawn_studio_task(self.core, async move {
            if core.sync_now(false).await.is_ok() && studio.is_current_core(&core) {
                studio.bump_library();
            }
        });
    }

    /// Asks the server again. The line above the list says how that went.
    pub fn refresh_favorites(&self) {
        let Some(core) = self.core.peek().clone() else {
            return;
        };
        if core.is_offline_only() || (self.refreshing_favorites)() {
            return;
        }
        let mut studio = *self;
        studio.refreshing_favorites.set(true);
        AccountTasks::run(self.account_tasks, async move {
            let is_read = studio.sync_silently(&core).await;
            studio.refreshing_favorites.set(false);
            if is_read {
                studio.refresh_cache_and_playlists().await;
                studio.bump_library();
            }
        });
    }
}

/// A message of the server that is older than a press here says nothing about the heart.
pub(super) async fn is_older(core: &Arc<SoulbeetCore>, song: &str) -> bool {
    core.is_heart_ahead(song).await.unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use client_core::models::{CachePolicy, ClientConfig, DevicePlatform};
    use ui::Locale;

    fn song(id: &str) -> PlayerTrack {
        PlayerTrack {
            id: id.into(),
            starred: true,
            ..Default::default()
        }
    }

    fn ids(songs: &[PlayerTrack]) -> String {
        songs.iter().map(|song| song.id.as_str()).collect()
    }

    #[test]
    fn the_list_changes_at_the_press_and_keeps_every_other_place() {
        let read = [song("a"), song("b"), song("c")];
        let mut hearts = PressedHearts::default();
        let off = hearts.press(&read[1], false);
        assert_eq!(ids(&hearts.over(&read, 0)), "ac");
        hearts.press(&read[1], true);
        assert_eq!(ids(&hearts.over(&read, 0)), "abc", "back at its own place");
        assert!(!hearts.take_back(off), "a newer press decides");

        hearts.press(
            &PlayerTrack {
                starred: false,
                ..song("d")
            },
            true,
        );
        hearts.press(&song("e"), true);
        let now = hearts.over(&read, 0);
        assert_eq!(ids(&now), "edabc", "the newest first");
        assert!(now.iter().all(|song| song.starred));
    }

    #[test]
    fn a_read_that_began_before_the_press_was_saved_does_not_undo_it() {
        let read = [song("a"), song("b")];
        let mut hearts = PressedHearts::default();
        let began = hearts.now();
        let off = hearts.press(&read[0], false);
        assert_eq!(ids(&hearts.over(&read, began)), "b");
        let began = hearts.now();
        hearts.saved(off);
        assert_eq!(ids(&hearts.over(&read, began)), "b");
        // Put on again elsewhere since: what a later read says holds.
        assert_eq!(ids(&hearts.over(&read, hearts.now())), "ab");
    }

    #[tokio::test]
    async fn a_change_the_listener_was_told_of_is_counted_as_failed_no_more() {
        let dir = tempfile::tempdir().unwrap();
        let core = SoulbeetCore::init(ClientConfig {
            db_path: dir.path().join("client.db"),
            cache_dir: dir.path().join("audio"),
            cover_art_dir: dir.path().join("covers"),
            soulbeet_base_url: None,
            soulbeet_auth: None,
            navidrome: None,
            device_id: "desktop-1".into(),
            device_name: "Desktop".into(),
            platform: DevicePlatform::Desktop,
            offline_only: false,
            cache_policy: CachePolicy::default(),
        })
        .await
        .unwrap();
        sqlx::raw_sql(
            r#"INSERT INTO tracks (id, title, artist_name, album_name, duration_secs, updated_at)
               VALUES ('s1', 'One', 'A', 'B', 200, 1);
               INSERT INTO mutation_outbox (idempotency_key, kind, song_id, payload_json, created_at, dead_letter)
               VALUES ('a', 'star', 's1', '{"starred":true,"refused":"gone"}', 1, 1),
                      ('b', 'drop', 's2', '{"confirm_delete":true,"title":"Two","refused":"not_removed"}', 1, 1),
                      ('c', 'rate', 's3', '{"kind":"rate","song_id":"s3","rating":4}', 1, 1)"#,
        )
        .execute(core.pool())
        .await
        .unwrap();
        let dom = VirtualDom::new(|| rsx! {});
        let status = dom.in_scope(ScopeId::ROOT, || Signal::new(SyncUiStatus::default()));
        let failed = || status.peek().dead_letter_count;
        count_changes(&core, status, || true).await;
        assert_eq!(failed(), 3);

        let Refused { hearts, deletions, .. } = take_refused(&core, status, || true).await.unwrap();
        assert_eq!((hearts.len(), deletions.len()), (1, 1));
        assert_eq!(failed(), 1, "the rating failed and nobody was told");
    }

    #[test]
    fn a_song_that_was_not_deleted_is_named_with_the_reason() {
        let song = |title: &str, reason| RefusedDeletion {
            song_id: title.into(),
            title: title.into(),
            reason,
        };
        let text = |songs: &[RefusedDeletion]| undeleted_text(Translator(Locale::En), songs);
        let kept = song("Night Drive", DeletionRefusal::NotRemoved);
        assert_eq!(
            text(std::slice::from_ref(&kept)).unwrap(),
            "Not deleted. Could not remove the file from disk. (Night Drive)"
        );
        assert_eq!(
            text(&[kept.clone(), kept.clone()]).unwrap(),
            "Couldn’t delete 2 songs: Could not remove the file from disk."
        );
        assert_eq!(
            text(&[kept, song("Wisteria", DeletionRefusal::Unsent)]).unwrap(),
            "Couldn’t delete 2 songs: Your server didn’t accept the change."
        );
        assert_eq!(text(&[]), None);
    }

    #[test]
    fn a_refused_heart_names_the_song_and_the_reason() {
        let mut heart = RefusedHeart {
            song_id: "s1".into(),
            title: "Night Drive".into(),
            starred: true,
            reason: HeartRefusal::Gone,
        };
        let text = |hearts: &[&RefusedHeart]| {
            let hearts: Vec<HeartBack> = hearts.iter().map(|heart| back(heart)).collect();
            hearts_back_text(Translator(Locale::En), &hearts).unwrap()
        };
        assert_eq!(
            text(&[&heart]),
            "Couldn’t add “Night Drive” to favorites. It is no longer in your library."
        );
        assert_eq!(
            text(&[&heart, &heart, &heart]),
            "Couldn’t change 3 favorites. They are no longer in your library."
        );
        heart.starred = false;
        heart.reason = HeartRefusal::Refused;
        assert_eq!(
            text(&[&heart]),
            "Couldn’t remove “Night Drive” from favorites. Your server didn’t accept the change."
        );
    }
}
