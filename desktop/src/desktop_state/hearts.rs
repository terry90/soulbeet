//! Hearts that the server did not take, shown as they were before with a sentence that says why.

use client_core::{HeartRefusal, RefusedHeart};
use dioxus::prelude::*;
use ui::{PlayerContext, Translator};

use super::DesktopStudio;

fn refused_text(heart: &RefusedHeart, t: Translator) -> String {
    let reason = match heart.reason {
        HeartRefusal::Gone => t.player_heart_reason_gone(),
        HeartRefusal::Refused => t.player_heart_reason_refused(),
        HeartRefusal::Unsent => t.player_heart_reason_unsent(),
    };
    heart_failed_text(&heart.title, heart.starred, reason, t)
}

pub(super) fn heart_failed_text(title: &str, starred: bool, reason: &str, t: Translator) -> String {
    if starred {
        t.player_heart_add_failed(title, reason)
    } else {
        t.player_heart_remove_failed(title, reason)
    }
}

impl DesktopStudio {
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
            if refused.is_empty() || !studio.is_current_core(&core) {
                return;
            }
            for heart in &refused {
                player.state_signal().write().apply_curation_update(
                    &heart.song_id,
                    Some(!heart.starred),
                    None,
                    false,
                );
                if let Some(track) = studio.inspected_track.write().as_mut() {
                    if track.id == heart.song_id {
                        track.starred = !heart.starred;
                    }
                }
                let text = refused_text(heart, studio.settings_translator());
                studio.notices.show(text);
            }
            studio.push_mini_snapshot(player);
            studio.bump_library();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ui::Locale;

    #[test]
    fn a_refused_heart_names_the_song_and_the_reason() {
        let mut heart = RefusedHeart {
            song_id: "s1".into(),
            title: "Night Drive".into(),
            starred: true,
            reason: HeartRefusal::Gone,
        };
        let t = Translator(Locale::En);
        assert_eq!(
            refused_text(&heart, t),
            "Couldn’t add “Night Drive” to favorites. It is no longer in your library."
        );
        heart.starred = false;
        heart.reason = HeartRefusal::Refused;
        assert_eq!(
            refused_text(&heart, t),
            "Couldn’t remove “Night Drive” from favorites. Your server didn’t accept the change."
        );
    }
}
