//! What one page knows of the songs that were sent from another one, and until when.

use super::*;

/// One song of the peer sent from a page of its own.
fn own_page(id: &str, status: EnqueueStatus) -> SourcePick {
    let mut pick = SourcePick::with_found("own", vec![source(0.9, vec![song("peer", id)])]);
    pick.toggle_song(&peer_song(id));
    let requests = pick.send_ticked(0, []);
    let answer = lines(&requests[0], vec![status]);
    pick.answered(&requests[0], Ok(answer), 0);
    pick
}

fn lost(id: &str) -> SourcePick {
    let mut pick = SourcePick::with_found("own", vec![source(0.9, vec![song("peer", id)])]);
    pick.toggle_song(&peer_song(id));
    let requests = pick.send_ticked(0, []);
    pick.answered(&requests[0], Err(None), 0);
    pick
}

fn offline() -> Failure {
    Failure::new(
        FailureCode::PeerOffline,
        Stage::Transfer,
        RetryAdvice::OtherSource,
        "peer is offline",
    )
}

const RUNNING: SongState = SongState::Answered(SongAnswer::AlreadyRunning);

#[test]
fn a_missing_song_that_another_page_got_is_queued_here_too() {
    let queued = || EnqueueStatus::Enqueued;
    for (status, state) in [(queued(), QUEUED), (EnqueueStatus::AlreadyRunning, RUNNING)] {
        for refused in [not_shared(), busy()] {
            let mut album = answered(vec![queued(), queued(), refused]);
            assert!(album.take_in(&own_page("3", status.clone()).on_their_way()));
            assert_eq!(states(&album, PEER), [QUEUED, QUEUED, state]);
            assert_eq!(states(&album, ITEM), [QUEUED, QUEUED, state]);
            assert_eq!(album.retry(0, []), []);
            assert!(!album.choose_other_source());
            assert_eq!(album.take_all_queued(), None, "the other page told it");
            assert!(!album.view(0).has_open_songs);
        }
    }
}

#[test]
fn a_page_knows_the_songs_of_others_without_counting_them() {
    let mut pick = page();
    assert!(pick.take_in(&own_page("2", EnqueueStatus::Enqueued).on_their_way()));
    assert_eq!(states(&pick, PEER), [EMPTY, QUEUED, EMPTY]);
    assert_eq!(states(&pick, ITEM), [EMPTY, QUEUED, EMPTY]);
    assert!(!pick.view(0).has_open_songs);
    let requests = sent_all(&mut pick);
    let titles: Vec<&str> = requests[0].items.iter().map(|item| &*item.title).collect();
    assert_eq!(titles, ["Song 1", "Song 3"]);
    let answer = lines(&requests[0], vec![EnqueueStatus::Enqueued, not_shared()]);
    pick.answered(&requests[0], Ok(answer), 0);
    assert_eq!(
        result(&pick, 0).heading,
        heading(HeadingKind::NeedsSource, 1, 1)
    );
    pick.choose_other_source();
    assert_eq!(pick.view(0).other_source.unwrap().others_queued, 1);
}

#[test]
fn a_tick_goes_with_the_box() {
    let mut pick = page();
    pick.toggle_song(&item_song("2"));
    pick.take_in(&own_page("2", EnqueueStatus::Enqueued).on_their_way());
    assert_eq!(download(&pick).0, 0);
    assert_eq!(pick.send_ticked(0, []), []);
}

#[test]
fn a_refused_song_of_another_page_keeps_its_box() {
    let theirs = own_page("2", busy());
    assert!(theirs.on_their_way().is_empty());
    let mut pick = page();
    assert!(!pick.take_in(&theirs.on_their_way()));
}

#[test]
fn a_song_another_page_is_not_sure_of_has_no_box_until_the_server_says_no() {
    let theirs = lost("2");
    let mut pick = page();
    pick.take_in(&theirs.on_their_way());
    assert_eq!(states(&pick, PEER), [EMPTY, UNSURE, EMPTY]);
    let asked = pick.ask(10_000);
    assert_eq!((asked.len(), &*asked[0].search_id), (1, "own"));

    let mut came = pick.clone();
    assert!(came.told(&asked[0], &[SentFileState::Queued], 10_100));
    assert_eq!(states(&came, PEER), [EMPTY, QUEUED, EMPTY]);

    assert!(pick.told(&asked[0], &[SentFileState::Unknown], 10_100));
    assert_eq!(states(&pick, PEER), [EMPTY; 3], "it never got there");
    assert_eq!(pick.retry(20_000, []), [], "it is not of this page");
}

#[test]
fn a_song_that_failed_after_all_can_be_sent_again() {
    let queued = || EnqueueStatus::Enqueued;
    let mut pick = answered(vec![queued(), queued(), queued()]);
    assert!(pick.take_all_queued().is_some());
    assert_eq!(pick.ask(60_000), [], "nobody asked for it");

    pick.check_again(60_000);
    assert_eq!(pick.asks_at_ms(), Some(60_000));
    let asked = pick.ask(60_000);
    assert_eq!(asked[0].files.len(), 3);
    assert_eq!(pick.ask(120_000), [], "once is enough");
    let states_now = [
        SentFileState::Queued,
        SentFileState::Undecided,
        SentFileState::Refused(offline()),
    ];
    assert!(pick.told(&asked[0], &states_now, 60_100));
    assert_eq!(states(&pick, PEER), [QUEUED, QUEUED, EMPTY]);
    assert_eq!(states(&pick, ITEM), [QUEUED, QUEUED, EMPTY]);
    assert!(!pick.choose_other_source() && pick.retry(70_000, []).is_empty());

    pick.toggle_song(&peer_song("3"));
    let requests = pick.send_ticked(70_000, []);
    assert_eq!(requests[0].items, [song("peer", "3")]);
    pick.answered(
        &requests[0],
        Ok(lines(&requests[0], vec![queued()])),
        70_100,
    );
    let done = pick.take_all_queued().unwrap();
    assert_eq!(done.queued, 1, "the others were told before");
}

#[test]
fn an_older_server_that_knows_nothing_changes_nothing() {
    let mut pick = own_page("3", EnqueueStatus::Enqueued);
    pick.check_again(60_000);
    let asked = pick.ask(60_000);
    assert!(!pick.told(&asked[0], &[SentFileState::Unknown], 60_100));
    assert_eq!(states(&pick, PEER), [QUEUED]);
}

#[test]
fn a_put_away_page_keeps_what_was_sent_and_nothing_else() {
    let queued = || EnqueueStatus::Enqueued;
    let mut pick = answered(vec![queued(), queued(), busy()]);
    pick.put_away();
    assert!(pick.has_sent() && pick.view(0).cards.is_empty());
    assert_eq!(pick.view(0).sources, 0);
    assert_eq!(result(&pick, 0).retry, 1);
}
