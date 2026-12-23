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

/// The first song of an album, as a source names it.
fn intro(owner: &str, album: &str, seconds: Option<u32>) -> DownloadableItem {
    DownloadableItem {
        title: "Intro".into(),
        album: album.into(),
        duration: seconds,
        ..song(owner, &format!("{album}/01 - Intro.flac"))
    }
}

fn album(items: Vec<DownloadableItem>) -> Page {
    Page::with_found("album", vec![source(0.9, items)])
}

/// The states of all songs of a page, in the order of its cards.
fn all_states(pick: &Page) -> Vec<SongState> {
    let cards = pick.view(0).cards;
    (cards.iter().flat_map(|card| &card.songs))
        .map(|song| song.state)
        .collect()
}

#[test]
fn the_intro_of_the_next_album_is_another_song() {
    for (first, second) in [
        (Some(62), Some(65)),
        (Some(62), None),
        (None, Some(62)),
        (None, None),
    ] {
        let mut codes = album(vec![intro("peer", "Codes", first), song("peer", "2")]);
        codes.toggle_all("slskd::peer::Driftwood Codes");
        let requests = codes.send_ticked(0, []);
        let queued = lines(&requests[0], vec![EnqueueStatus::Enqueued; 2]);
        codes.answered(&requests[0], Ok(queued), 0);
        assert_eq!(all_states(&codes), [QUEUED; 2]);

        let of_dusk = intro("peer", "Dusk", second);
        let mut dusk = codes.beside(album(vec![of_dusk.clone(), song("peer", "7")]));
        assert_eq!(all_states(&dusk), [EMPTY; 2], "{first:?} {second:?}");
        dusk.toggle_all("slskd::peer::Driftwood Codes");
        let requests = dusk.send_ticked(1_000, []);
        assert!(requests[0].items.contains(&of_dusk), "{first:?} {second:?}");
    }
}

#[test]
fn a_song_another_page_sent_is_known_by_its_file_or_by_its_album_and_length() {
    let sent = intro("peer", "Codes", Some(62));
    let mut first = album(vec![sent.clone()]);
    first.toggle_song(&song_key(&sent));
    let requests = first.send_ticked(0, []);
    first.answered(
        &requests[0],
        Ok(lines(&requests[0], vec![EnqueueStatus::Enqueued])),
        0,
    );
    for (file, state) in [
        (sent, QUEUED),
        (intro("other", "Codes", Some(65)), QUEUED),
        (intro("other", "Codes (Deluxe Edition)", Some(62)), QUEUED),
        (intro("other", "", Some(62)), QUEUED),
        (intro("other", "Codes", None), EMPTY),
        (intro("other", "Codes", Some(70)), EMPTY),
        (intro("other", "Dusk", Some(62)), EMPTY),
    ] {
        let later = first.beside(album(vec![file.clone()]));
        assert_eq!(all_states(&later), [state], "{file:?}");
    }
}

#[test]
fn on_one_page_a_song_without_a_length_is_the_same_from_every_source() {
    let files = [
        intro("peer", "Codes", None),
        intro("other", "Codes [FLAC]", None),
    ];
    let sources = |files: &[DownloadableItem]| {
        (files.iter())
            .map(|file| source(0.9, vec![file.clone()]))
            .collect()
    };
    let mut pick = Page::with_found("album", sources(&files));
    pick.toggle_song(&song_key(&files[0]));
    let requests = pick.send_ticked(0, []);
    pick.answered(&requests[0], Ok(lines(&requests[0], vec![not_shared()])), 0);
    let refused = all_states(&pick);
    assert_eq!(refused[1], EMPTY);

    // Another page gets the very file that was refused here.
    let mut direct = pick.beside(album(files[..1].to_vec()));
    direct.toggle_song(&song_key(&files[0]));
    let requests = direct.send_ticked(1_000, []);
    direct.answered(
        &requests[0],
        Ok(lines(&requests[0], vec![EnqueueStatus::Enqueued])),
        1_100,
    );
    assert_eq!(all_states(&pick), [QUEUED; 2]);
    assert!(pick.retry(2_000, []).is_empty() && !pick.choose_other_source());
}
