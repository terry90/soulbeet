//! Songs rated one star may be deleted at a rating sync: what the desktop knows about it, the
//! switch, and the five seconds in which one star can be taken back.

use std::sync::Arc;

use client_core::SoulbeetCore;
use dioxus::prelude::*;
use ui::{OneStarDeletion, PlayerContext, PlayerTrack, RatingEnd, RatingStep};

use super::{spawn_studio_task, DesktopStudio, OutboxMutation};

/// What became of a press on the switch. It shows what the server said last.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum OneStarSave {
    #[default]
    Idle,
    Saving,
    /// With what was asked for.
    Refused(bool),
}

/// The song in the library, or the pick that has none yet.
fn rating_key(track: &PlayerTrack) -> &str {
    if track.id.is_empty() {
        track.discovery_track_id.as_deref().unwrap_or_default()
    } else {
        &track.id
    }
}

fn mutation(track: &PlayerTrack, rating: u8) -> OutboxMutation {
    OutboxMutation::Rate {
        song_id: track.id.clone(),
        rating,
        discovery_track_id: track.discovery_track_id.clone(),
    }
}

impl DesktopStudio {
    fn adopt_one_star(&mut self, core: &SoulbeetCore) {
        if *self.one_star_save.peek() == OneStarSave::Saving {
            return;
        }
        let known = OneStarDeletion::from(core.one_star_deletion());
        if *self.one_star.peek() != known {
            self.one_star.set(known);
        }
    }

    /// Asks the server again. What it said last stands until it answers.
    pub fn check_one_star(mut self) {
        let Some(core) = self.core.peek().clone() else {
            self.one_star.set(OneStarDeletion::Unknown);
            return;
        };
        if core.is_offline_only() {
            self.adopt_one_star(&core);
            return;
        }
        if *self.one_star.peek() == OneStarDeletion::Unknown {
            self.one_star.set(OneStarDeletion::Checking);
        }
        spawn_studio_task(self.core, async move {
            if let Err(err) = core.refresh_one_star_deletion().await {
                tracing::debug!("One-star deletion could not be read: {err}");
            }
            if self.is_current_core(&core) {
                self.adopt_one_star(&core);
            }
        });
    }

    /// Saves the switch, also when the page is left meanwhile. After a refusal the server is
    /// asked what it has.
    pub fn save_one_star(mut self, on: bool) {
        let Some(core) = self.core.peek().clone() else {
            return;
        };
        if core.is_offline_only() || *self.one_star_save.peek() == OneStarSave::Saving {
            return;
        }
        self.one_star_save.set(OneStarSave::Saving);
        spawn_studio_task(self.core, async move {
            let saved = core.set_one_star_deletion(on).await;
            if let Err(err) = &saved {
                tracing::warn!("One-star deletion was not saved: {err}");
                let _ = core.refresh_one_star_deletion().await;
            }
            if self.is_current_core(&core) {
                self.one_star_save.set(match saved {
                    Ok(_) => OneStarSave::Idle,
                    Err(_) => OneStarSave::Refused(on),
                });
                self.adopt_one_star(&core);
            }
        });
    }

    /// Another account has its own setting, and nothing of the last one may be sent for it.
    pub(super) fn forget_one_star(&mut self) {
        self.ratings.forget_all();
        self.one_star.set(OneStarDeletion::Checking);
        self.one_star_save.set(OneStarSave::Idle);
    }

    pub fn rate_track(&mut self, player: PlayerContext, track: PlayerTrack, rating: u8) {
        let Some(core) = self.core.peek().clone() else {
            return;
        };
        let rating = rating.min(5);
        // A pick that waits in Discovery is never deleted for its stars.
        let deletion = (!track.is_discovery && !track.id.is_empty()).then(|| {
            let known = OneStarDeletion::from(core.one_star_deletion());
            if *self.connect_status.peek() == ui::ConnectHubStatus::Connected {
                known
            } else {
                known.or_older()
            }
        });

        // Pure 1-5 rating everywhere (never promotes or drops discovery tracks!)
        let key = rating_key(&track).to_string();
        let step = self.ratings.press(&key, track.rating, rating, deletion);
        self.show_rating(player, &track, rating);
        match (step, deletion) {
            (RatingStep::Wait, _) => {}
            (RatingStep::Hold, Some(deletion)) => {
                let mut studio = *self;
                let undone = track.clone();
                let (left, last_core) = (mutation(&track, rating), core.clone());
                self.ratings.hold(
                    &key,
                    deletion.warning(self.settings_translator(), &track.title),
                    move |before| studio.show_rating(player, &undone, before),
                    move || studio.send_rating(player, core, track),
                    move || {
                        tokio::task::block_in_place(|| {
                            let kept = last_core.enqueue_mutation(left);
                            if let Err(err) = tokio::runtime::Handle::current().block_on(kept) {
                                tracing::warn!("Failed to keep a rating while closing: {err}");
                            }
                        });
                    },
                );
            }
            _ => spawn_studio_task(self.core, self.send_rating(player, core, track)),
        }
    }

    /// Shows a rating everywhere in this window. Nothing is stored.
    fn show_rating(&mut self, player: PlayerContext, track: &PlayerTrack, rating: u8) {
        player
            .state_signal()
            .write()
            .apply_curation_update(&track.id, None, Some(rating), false);
        {
            let mut inspected = self.inspected_track.write();
            if let Some(t) = inspected.as_mut() {
                let matches = (!track.id.is_empty() && t.id == track.id)
                    || (track.discovery_track_id.is_some()
                        && t.discovery_track_id == track.discovery_track_id);
                if matches {
                    t.rating = rating;
                }
            }
        }
        self.push_mini_snapshot(player);
    }

    /// Hands the rating to the outbox, which keeps it until the server has it.
    async fn send_rating(
        mut self,
        player: PlayerContext,
        core: Arc<SoulbeetCore>,
        track: PlayerTrack,
    ) {
        let key = rating_key(&track).to_string();
        while self.is_current_core(&core) {
            let Some(rating) = self.ratings.send(&key) else {
                return;
            };
            let kept = core.enqueue_mutation(mutation(&track, rating)).await;
            if !self.is_current_core(&core) {
                return;
            }
            let end = match &kept {
                Ok(_) => self.ratings.answered(&key, rating, rating),
                Err(_) => self.ratings.refused(&key, rating),
            };
            match (kept, end) {
                (Err(err), RatingEnd::Back(before)) => {
                    tracing::warn!("A rating was not kept: {err}");
                    self.show_rating(player, &track, before);
                    let t = self.settings_translator();
                    let reason = t.errors_try_again();
                    self.notices.show(t.undo_rating_failed(&track.title, reason));
                }
                (Ok(_), _) => self.finish_curation(&core, &[]).await,
                (Err(_), _) => {}
            }
            if end != RatingEnd::Again {
                return;
            }
        }
    }
}
