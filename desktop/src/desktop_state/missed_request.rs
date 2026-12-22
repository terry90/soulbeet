//! What a song in Search says once news of it came late, after a break in the connection.

use client_core::FollowedRequest;
use dioxus::prelude::*;
use shared::download::AcquireAndPlayStage;
use ui::{AcquireStageBadge, Translator};

use super::DesktopStudio;

/// Whether the end of a song was missed. The server names every song that is ready at once.
pub(super) fn was_missed(stage: &AcquireAndPlayStage) -> bool {
    match stage {
        AcquireAndPlayStage::Ready {
            navidrome_song_id,
            already_owned,
            ..
        } => navidrome_song_id.is_none() && *already_owned,
        // The sources that were found are gone too, so the search starts again.
        AcquireAndPlayStage::NeedsManualChoice { results, .. } => results.is_empty(),
        _ => false,
    }
}

fn not_confirmed(t: Translator, title: &str) -> AcquireStageBadge {
    let look = t.search_reason_on_its_way(title);
    AcquireStageBadge::Failed {
        message: Some(format!("{}. {look}", t.search_state_not_confirmed())),
    }
}

impl DesktopStudio {
    /// Nobody could say what became of the song. News that still comes counts.
    pub(super) fn note_unconfirmed(&mut self, request: &FollowedRequest) {
        let known = self.active_acquire_requests.peek();
        let Some(row_key) = (known.get(&request.request_id)).map(|known| known.row_key.clone())
        else {
            return;
        };
        drop(known);
        let badge = not_confirmed(self.settings_translator(), &request.title);
        self.acquiring_tracks.write().insert(row_key, badge);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ready(song: Option<&str>, already_owned: bool) -> AcquireAndPlayStage {
        AcquireAndPlayStage::Ready {
            navidrome_song_id: song.map(str::to_string),
            codec: None,
            is_lossy: false,
            already_owned,
            backend_id: None,
        }
    }

    #[test]
    fn a_song_whose_end_was_missed_does_not_start_to_play() {
        assert!(was_missed(&ready(None, true)));
        assert!(!was_missed(&ready(Some("song"), true)));
        assert!(!was_missed(&ready(Some("song"), false)));
        assert!(!was_missed(&ready(None, false)), "of an older server");
        assert!(!was_missed(&AcquireAndPlayStage::Indexing));
    }

    #[test]
    fn a_song_nobody_can_say_anything_about_can_be_tried_again() {
        let badge = not_confirmed(Translator(ui::Locale::En), "Night Prowler");
        assert_eq!(badge.badge_label(), "RETRY");
        let AcquireStageBadge::Failed { message } = badge else {
            panic!("{badge:?}");
        };
        let said = message.unwrap();
        assert!(said.starts_with("Couldn’t confirm. Night Prowler"));
        assert!(said.contains("Check Transfers"));
    }
}
