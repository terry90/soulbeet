//! What becomes of a song asked for in Search once it ended, seen or missed after a break in the
//! connection.

use shared::download::AcquireAndPlayStage;
use shared::transfers::{misses_in_library, TransferProblem};
use ui::{problem_text, AcquireRefusal, Translator};

#[derive(Debug, Clone, PartialEq)]
pub(super) enum SongEnd {
    /// As its request asked for.
    Play {
        song_id: Option<String>,
        codec: Option<String>,
    },
    /// It is in the library. Its end was missed, and the listener may do something else by now.
    Show,
    /// Its download is on the list, and says the rest.
    Listed,
    /// Its sources are there to choose from.
    Choose,
    Fail(AcquireRefusal),
}

/// What to do with a song that ended. None while it did not.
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
            Some(SongEnd::Fail(untold(t.track_row_ambiguous_match())))
        }
        AcquireAndPlayStage::NeedsManualChoice { .. } => Some(SongEnd::Choose),
        AcquireAndPlayStage::Failed { failure } if misses_in_library(failure) => {
            Some(SongEnd::Listed)
        }
        AcquireAndPlayStage::Failed { failure } => Some(SongEnd::Fail(AcquireRefusal {
            reason: problem_text(t, TransferProblem::of(failure)).to_string(),
            failure: Some(failure.clone()),
        })),
        _ => None,
    }
}

fn untold(reason: &str) -> AcquireRefusal {
    AcquireRefusal {
        reason: reason.into(),
        failure: None,
    }
}

/// What a song says whose end nobody knows.
pub(super) fn not_confirmed(t: Translator, title: &str) -> AcquireRefusal {
    let look = t.search_reason_on_its_way(title);
    untold(&format!("{}. {look}", t.search_state_not_confirmed()))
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
        ] {
            let Some(SongEnd::Fail(refusal)) = end(missed.clone()) else {
                panic!("{missed:?}");
            };
            assert!(refusal.reason.contains(why), "{refusal:?}");
        }
        let missed = failed(FailureCode::IndexNotFoundAfterScan, Stage::Index);
        assert_eq!(end(missed), Some(SongEnd::Listed), "it can be looked for there");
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
        assert_eq!(end(found(vec![source])), Some(SongEnd::Choose));
    }

    #[test]
    fn a_song_nobody_can_say_anything_about_says_where_to_look() {
        let said = not_confirmed(Translator(ui::Locale::En), "Night Prowler").reason;
        assert!(said.starts_with("Couldn’t confirm. Night Prowler"));
        assert!(said.contains("Check Transfers"));
    }
}
