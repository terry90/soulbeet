//! What becomes of a song asked for in Search once it ended, seen or missed after a break in the
//! connection.

use client_core::FollowedRequest;
use dioxus::prelude::*;
use shared::download::AcquireAndPlayStage;
use shared::transfers::TransferProblem;
use ui::{problem_text, AcquireStageBadge, Translator};

use super::DesktopStudio;

#[derive(Debug, Clone, PartialEq)]
pub(super) enum SongEnd {
    /// As its request asked for.
    Play {
        song_id: Option<String>,
        codec: Option<String>,
    },
    /// It is in the library. Its end was missed, and the listener may do something else by now.
    Show,
    Fail {
        reason: String,
    },
}

/// What to do with a song that ended. None while it did not, and while its sources are there to
/// choose from.
pub(super) fn end_of(t: Translator, stage: &AcquireAndPlayStage) -> Option<SongEnd> {
    match stage {
        // The server names every song whose end is seen.
        AcquireAndPlayStage::Ready {
            navidrome_song_id: None,
            already_owned: true,
            ..
        } => Some(SongEnd::Show),
        AcquireAndPlayStage::Ready {
            navidrome_song_id,
            codec,
            ..
        } => Some(SongEnd::Play {
            song_id: navidrome_song_id.clone(),
            codec: codec.clone(),
        }),
        // The sources that were found are gone too, so the search starts again.
        AcquireAndPlayStage::NeedsManualChoice { results, .. } if results.is_empty() => {
            Some(SongEnd::Fail {
                reason: t.track_row_ambiguous_match().to_string(),
            })
        }
        AcquireAndPlayStage::Failed { failure } => Some(SongEnd::Fail {
            reason: problem_text(t, TransferProblem::of(failure)).to_string(),
        }),
        _ => None,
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
    use shared::download::DownloadableGroup;
    use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};

    fn ready(song: Option<&str>, already_owned: bool) -> AcquireAndPlayStage {
        AcquireAndPlayStage::Ready {
            navidrome_song_id: song.map(str::to_string),
            codec: None,
            is_lossy: false,
            already_owned,
            backend_id: None,
        }
    }

    fn found(results: Vec<DownloadableGroup>) -> AcquireAndPlayStage {
        AcquireAndPlayStage::NeedsManualChoice {
            search_id: String::new(),
            results,
            best_score: 0.0,
            threshold: 0.0,
        }
    }

    fn failed(code: FailureCode, stage: Stage) -> AcquireAndPlayStage {
        let failure = Failure::new(code, stage, RetryAdvice::NotRetryable, "raw words");
        AcquireAndPlayStage::Failed { failure }
    }

    fn end(stage: AcquireAndPlayStage) -> Option<SongEnd> {
        end_of(Translator(ui::Locale::En), &stage)
    }

    #[test]
    fn a_song_plays_only_when_its_end_was_seen() {
        let play = |song: Option<&str>| {
            Some(SongEnd::Play {
                song_id: song.map(str::to_string),
                codec: None,
            })
        };
        assert_eq!(end(ready(Some("song"), true)), play(Some("song")));
        assert_eq!(end(ready(Some("song"), false)), play(Some("song")));
        assert_eq!(end(ready(None, false)), play(None), "of an older server");
        assert_eq!(end(ready(None, true)), Some(SongEnd::Show));
        for (missed, why) in [
            (found(vec![]), "pick a source"),
            (
                failed(FailureCode::TransferCancelled, Stage::Transfer),
                "did not finish",
            ),
            (
                failed(FailureCode::IndexNotFoundAfterScan, Stage::Index),
                "does not show it yet",
            ),
        ] {
            let Some(SongEnd::Fail { reason }) = end(missed.clone()) else {
                panic!("{missed:?}");
            };
            assert!(reason.contains(why), "{reason}");
        }
    }

    #[test]
    fn a_song_that_did_not_end_goes_on() {
        assert_eq!(end(AcquireAndPlayStage::Importing), None);
        assert_eq!(end(AcquireAndPlayStage::Indexing), None);
        let source = DownloadableGroup {
            source: "peer".into(),
            group_id: "folder".into(),
            title: "Highway to Hell".into(),
            artist: None,
            item_count: 0,
            expected_count: None,
            total_size: 0,
            items: vec![],
            quality: "FLAC".into(),
            score: 0.5,
        };
        assert_eq!(end(found(vec![source])), None, "the listener chooses");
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
