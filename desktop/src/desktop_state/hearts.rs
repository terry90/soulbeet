//! Hearts on the desktop: the favorites change at the press, a heart taken off in their list waits
//! for Undo, and what the server did not take is shown as it was, with a sentence that says why.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use client_core::{HeartRefusal, RefusedHeart, SoulbeetCore};
use dioxus::prelude::*;
use ui::{
    heart_undo_key, hearts_back_text, HeartBack, HeartReason, PendingDropItem, PlayerContext,
    PlayerTrack, Translator,
};

use super::silent_sync::sync_silently;
use super::{spawn_studio_task, AccountTasks, DesktopStudio};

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

    /// Adds a song to the favorites or takes it off.
    pub fn star_track(&mut self, player: PlayerContext, track: PlayerTrack, starred: bool) {
        // A new press decides, whatever Undo still holds back.
        self.undo.withdraw(&heart_undo_key(&track.id));
        self.press_heart(player, track, starred, false);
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
            self.star_track(player, track, starred);
            return;
        };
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
                    studio.send_curation(&core, &[]).await;
                }
            },
            move || {
                let (core, song) = left;
                tokio::task::block_in_place(|| {
                    tokio::runtime::Handle::current().block_on(async {
                        if let Err(err) = core.send_heart(&song).await {
                            tracing::warn!("A favorite is sent a little later: {err}");
                        }
                    })
                });
            },
        );
    }

    fn show_heart(&mut self, player: PlayerContext, song: &str, starred: bool) {
        player
            .state_signal()
            .write()
            .apply_curation_update(song, Some(starred), None, false);
        if let Some(track) = self.inspected_track.write().as_mut() {
            if track.id == song {
                track.starred = starred;
            }
        }
        self.push_mini_snapshot(player);
    }

    /// The queue of changes has put the songs back already, this shows it.
    pub(super) fn show_refused_hearts(&self, player: PlayerContext) {
        let Some(core) = self.core.peek().clone() else {
            return;
        };
        let mut studio = *self;
        spawn(async move {
            let refused = match core.take_refused_hearts().await {
                Ok(refused) => refused,
                Err(err) => {
                    tracing::warn!("Could not read which favorites were refused: {err}");
                    return;
                }
            };
            if !studio.is_current_core(&core) {
                return;
            }
            let back: Vec<HeartBack> = refused.iter().map(back).collect();
            let Some(text) = hearts_back_text(studio.settings_translator(), &back) else {
                return;
            };
            for heart in &refused {
                studio.show_heart(player, &heart.song_id, !heart.starred);
                studio.pressed_hearts.write().forget(&heart.song_id);
            }
            studio.notices.show(text);
            studio.bump_library();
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
            let current = || studio.is_current_core(&core) && !core.is_offline_only();
            let ready = sync_silently(&core, studio.sync_status, current).await;
            studio.refreshing_favorites.set(false);
            if ready {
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
