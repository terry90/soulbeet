//! A song that will not come has its box, and one that is on its way or in the library has none.

use super::*;
use crate::download::{IndexState, SkipKind};

fn failure(code: FailureCode, stage: Stage) -> Failure {
    Failure::new(code, stage, RetryAdvice::OtherSource, "said by the server")
}

fn skipped(row: DownloadProgress, skip: SkipKind, code: FailureCode) -> DownloadProgress {
    DownloadProgress {
        skip: Some(skip),
        ..row
            .with_state(DownloadState::ImportSkipped)
            .with_failure(failure(code, Stage::Import))
    }
}

/// The rows of a file that did not come.
fn lost(file: &DownloadableItem) -> [DownloadProgress; 5] {
    let row = |state| row(file, "t3", state);
    [
        skipped(
            row(DownloadState::Queued),
            SkipKind::NothingToImport,
            FailureCode::ImportNothingToImport,
        ),
        skipped(
            row(DownloadState::Queued),
            SkipKind::NoMatch { candidates: None },
            FailureCode::ImportNoMatch,
        ),
        row(DownloadState::Queued)
            .failed_with(failure(FailureCode::ImportBeetsFailed, Stage::Import)),
        row(DownloadState::Queued).failed_with(failure(FailureCode::PeerOffline, Stage::Transfer)),
        row(DownloadState::Cancelled),
    ]
}

/// The rows of a file that is on its way or there.
fn coming(file: &DownloadableItem) -> [DownloadProgress; 5] {
    let row = |state| row(file, "t9", state);
    let not_listed = failure(FailureCode::ImportBeetsFailed, Stage::Index);
    [
        row(DownloadState::InProgress),
        DownloadProgress {
            retryable: true,
            ..skipped(
                row(DownloadState::Queued),
                SkipKind::NoMatch { candidates: None },
                FailureCode::ImportNoMatch,
            )
        },
        row(DownloadState::Imported),
        DownloadProgress {
            index: Some(IndexState::Failed(not_listed)),
            ..row(DownloadState::Imported)
        },
        skipped(
            row(DownloadState::Queued),
            SkipKind::AlreadyInLibrary,
            FailureCode::ImportAlreadyInLibrary,
        ),
    ]
}

/// The server said of the third song that it failed after it was queued.
fn failed_later() -> Page {
    let mut pick = answered(vec![EnqueueStatus::Enqueued; 3]);
    pick.take_all_queued();
    pick.check(60_000);
    let asked = pick.ask(60_000);
    let said = [
        SentFileState::Queued,
        SentFileState::Queued,
        SentFileState::Refused(failure(FailureCode::PeerOffline, Stage::Transfer)),
    ];
    assert!(pick.told(&asked[0], &said, 60_100));
    assert_eq!(states(&pick, PEER), [QUEUED, QUEUED, EMPTY]);
    pick
}

#[test]
fn the_row_of_a_song_that_did_not_come_never_makes_it_queued_again() {
    let file = song("peer", "3");
    for old in lost(&file) {
        let mut pick = failed_later();
        assert!(!pick.compare_with_transfers([&old], 61_000), "{old:?}");
        for now_ms in [120_000, 180_000] {
            pick.check(now_ms);
            for asked in pick.ask(now_ms) {
                let queued = vec![SentFileState::Queued; asked.files.len()];
                pick.told(&asked, &queued, now_ms);
            }
            pick.compare_with_transfers([&old], now_ms);
            assert_eq!(states(&pick, PEER), [QUEUED, QUEUED, EMPTY], "{old:?}");
        }
        pick.toggle_song(&peer_song("3"));
        assert_eq!(pick.send_ticked(200_000, [&old]).len(), 1, "{old:?}");
    }
}

#[test]
fn a_song_that_is_on_its_way_or_there_after_all_has_no_box() {
    let file = song("peer", "3");
    let refused_at_once = |status| {
        answered(vec![
            EnqueueStatus::Enqueued,
            EnqueueStatus::Enqueued,
            status,
        ])
    };
    for listed in coming(&file) {
        for mut pick in [
            failed_later(),
            refused_at_once(busy()),
            refused_at_once(not_shared()),
        ] {
            assert!(pick.compare_with_transfers([&listed], 61_000), "{listed:?}");
            for page in [&pick, &pick.beside(page())] {
                assert_eq!(states(page, PEER), [QUEUED; 3], "{listed:?}");
                assert_eq!(states(page, ITEM), [QUEUED; 3], "{listed:?}");
            }
            assert_eq!(pick.retry(62_000, [&listed]), []);
        }
    }
}

#[test]
fn a_song_nobody_answered_for_stands_as_its_row_says() {
    let file = song("peer", "3");
    for listed in lost(&file) {
        let mut pick = unanswered();
        assert!(pick.compare_with_transfers([&listed], 1_000), "{listed:?}");
        assert_eq!(states(&pick.beside(page()), PEER)[2], EMPTY, "{listed:?}");
        let bar = result(&pick, 1_000);
        assert_eq!(bar.retry + bar.other_source, 1, "{listed:?}");
    }
    for listed in coming(&file) {
        let mut pick = unanswered();
        assert!(pick.compare_with_transfers([&listed], 1_000), "{listed:?}");
        assert_eq!(states(&pick, PEER), [QUEUED; 3], "{listed:?}");
    }
}

#[test]
fn an_older_try_that_comes_after_all_counts_too() {
    // Refused from both sources, then another device gets the first file.
    let mut pick = answered(vec![
        EnqueueStatus::Enqueued,
        EnqueueStatus::Enqueued,
        busy(),
    ]);
    pick.toggle_song(&item_song("3"));
    let requests = pick.send_ticked(0, []);
    pick.answered(&requests[0], Ok(lines(&requests[0], vec![not_shared()])), 0);
    let listed = row(&song("peer", "3"), "t9", DownloadState::InProgress);
    assert!(pick.compare_with_transfers([&listed], 1_000));
    for page in [&pick, &pick.beside(page())] {
        assert_eq!(states(page, PEER), [QUEUED; 3]);
        assert_eq!(states(page, ITEM), [QUEUED; 3]);
    }
    assert!(pick.retry(2_000, []).is_empty() && !pick.choose_other_source());

    // And fails like any other.
    pick.check(60_000);
    for asked in pick.ask(60_000) {
        let offline = failure(FailureCode::PeerOffline, Stage::Transfer);
        let refused = vec![SentFileState::Refused(offline); asked.files.len()];
        pick.told(&asked, &refused, 60_000);
    }
    assert_eq!(states(&pick.beside(page()), ITEM), [EMPTY; 3]);
}
