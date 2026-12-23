//! One record for every page: what one of them sent, another one knows, whichever came first.

use super::*;

/// A page of its own with one song of `owner`.
fn of_one_song(beside: &Page, owner: &str, id: &str) -> Page {
    let found = source(0.9, vec![song(owner, id)]);
    beside.beside(Page::with_found("own", vec![found]))
}

/// The song is ticked and Download is pressed.
fn sends(page: &mut Page, key: &str, now_ms: i64) -> SendRequest {
    page.toggle_song(key);
    let mut requests = page.send_ticked(now_ms, []);
    assert_eq!(requests.len(), 1, "{key}");
    requests.remove(0)
}

fn gets(page: &mut Page, request: &SendRequest, status: EnqueueStatus, now_ms: i64) {
    let answer = lines(request, vec![status; request.items.len()]);
    page.answered(request, Ok(answer), now_ms);
}

/// The song is sent from a page of its own and answered with `status`.
fn taken_beside(beside: &Page, id: &str, status: EnqueueStatus, now_ms: i64) -> Page {
    let mut own = of_one_song(beside, "peer", id);
    let request = sends(&mut own, &peer_song(id), now_ms);
    gets(&mut own, &request, status, now_ms);
    own
}

/// The server says `state` of everything it is asked about.
fn hears(page: &mut Page, state: SentFileState, now_ms: i64) -> usize {
    let asked = page.ask(now_ms);
    for asked in &asked {
        page.told(asked, &vec![state.clone(); asked.files.len()], now_ms);
    }
    asked.iter().map(|asked| asked.files.len()).sum()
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
const SENDING: SongState = SongState::Sending;
const NOT_SHARED: SongState = SongState::Answered(SongAnswer::Refused(Refusal {
    reason: RefusalReason::NotShared,
    help: Help::OtherSource,
    retry_after_seconds: None,
}));

fn queued() -> EnqueueStatus {
    EnqueueStatus::Enqueued
}

#[test]
fn a_page_opened_later_knows_what_was_sent() {
    let mut first = answered(vec![queued(), EnqueueStatus::AlreadyRunning, busy()]);
    first.put_away();
    let mut later = first.beside(page());
    assert_eq!(states(&later, PEER), [QUEUED, RUNNING, EMPTY]);
    assert_eq!(states(&later, ITEM), [QUEUED, RUNNING, EMPTY]);
    assert!(!later.has_open_songs());
    let requests = sent_all(&mut later);
    assert_eq!(requests[0].items, [song("peer", "3")]);
}

#[test]
fn a_page_knows_the_songs_of_others_without_counting_them() {
    let mut pick = page();
    taken_beside(&pick, "2", queued(), 0);
    let requests = sent_all(&mut pick);
    let titles: Vec<&str> = requests[0].items.iter().map(|item| &*item.title).collect();
    assert_eq!(titles, ["Song 1", "Song 3"]);
    let answer = lines(&requests[0], vec![queued(), not_shared()]);
    pick.answered(&requests[0], Ok(answer), 0);
    assert_eq!(
        result(&pick, 0).heading,
        heading(HeadingKind::NeedsSource, 1, 1)
    );
    pick.choose_other_source();
    assert_eq!(pick.view(0).other_source.unwrap().others_queued, 1);
}

#[test]
fn a_missing_song_that_another_page_got_is_queued_here_too() {
    for (status, state) in [(queued(), QUEUED), (EnqueueStatus::AlreadyRunning, RUNNING)] {
        for refused in [not_shared(), busy()] {
            let mut album = answered(vec![queued(), queued(), refused]);
            let mut chosen = album.clone();
            chosen.choose_other_source();
            for album in [&mut album, &mut chosen] {
                taken_beside(album, "3", status.clone(), 0);
                assert_eq!(states(album, PEER), [QUEUED, QUEUED, state]);
                assert_eq!(states(album, ITEM), [QUEUED, QUEUED, state]);
                assert_eq!(album.view(0).other_source, None);
                assert!(album.retry(0, []).is_empty() && !album.choose_other_source());
                assert_eq!(album.take_all_queued(), None, "the other page told it");
                assert!(!album.has_open_songs());
            }
        }
    }
}

#[test]
fn a_tick_goes_with_the_box() {
    let mut pick = page();
    pick.toggle_song(&item_song("2"));
    taken_beside(&pick, "2", queued(), 0);
    assert_eq!(download(&pick).0, 0);
    assert_eq!(pick.send_ticked(0, []), []);
}

#[test]
fn a_song_refused_on_another_page_keeps_its_box() {
    let pick = page();
    taken_beside(&pick, "2", busy(), 0);
    assert_eq!(states(&pick, PEER), [EMPTY; 3]);
}

#[test]
fn a_song_that_is_being_sent_has_no_box_on_any_other_page() {
    let mut album = page();
    album.toggle_song(&item_song("2"));
    let mut own = of_one_song(&album, "peer", "2");
    let request = sends(&mut own, &peer_song("2"), 0);
    assert_eq!(states(&own, PEER), [TICKED], "as it was, until the answer");
    for other in [&album, &own.beside(page())] {
        assert_eq!(states(other, PEER), [EMPTY, SENDING, EMPTY]);
        assert_eq!(states(other, ITEM), [EMPTY, SENDING, EMPTY]);
    }
    assert_eq!(album.send_ticked(0, []), []);
    album.toggle_all(ITEM);
    assert_eq!(download(&album).0, 2);

    let mut taken = own.clone();
    gets(&mut taken, &request, queued(), 100);
    assert_eq!(states(&taken.beside(page()), ITEM), [EMPTY, QUEUED, EMPTY]);
    gets(&mut own, &request, not_shared(), 100);
    assert_eq!(states(&album, PEER)[1], EMPTY, "refused, so it is offered");
    assert_eq!(states(&own, PEER), [NOT_SHARED]);
}

#[test]
fn every_request_counts_as_soon_as_it_is_answered() {
    let mut pick = page();
    pick.toggle_song(&peer_song("1"));
    pick.toggle_song(&item_song("2"));
    let requests = pick.send_ticked(0, []);
    assert_eq!(requests.len(), 2);
    gets(&mut pick, &requests[0], queued(), 100);
    assert_eq!(states(&pick.beside(page()), PEER), [QUEUED, SENDING, EMPTY]);
    assert!(pick.view(100).sending);
}

#[test]
fn a_song_that_failed_after_all_has_its_box_on_every_page() {
    let mut album = answered(vec![queued(), busy(), busy()]);
    let own = taken_beside(&album, "2", queued(), 0);
    let mut later = own.beside(page());
    assert_eq!(album.ask(60_000), [], "nobody asked for it");
    later.check(60_000);
    let asked = later.ask(60_000);
    let files: Vec<usize> = asked.iter().map(|asked| asked.files.len()).collect();
    assert_eq!(files, [1, 1], "each under its own search");
    assert!(!later.told(&asked[0], &[SentFileState::Queued], 60_100));
    assert!(later.told(&asked[1], &[SentFileState::Refused(offline())], 60_100));
    for page in [&later, &own.beside(page())] {
        assert_eq!(states(page, PEER), [QUEUED, EMPTY, EMPTY]);
        assert_eq!(states(page, ITEM), [QUEUED, EMPTY, EMPTY]);
    }
    let bar = result(&album, 60_100);
    assert_eq!((bar.other_source, bar.retry), (1, 1), "missing here again");
    assert_eq!(states(&album, ITEM), [QUEUED, EMPTY, EMPTY]);
    let offline = SongState::Answered(SongAnswer::of_refusal(&offline()));
    assert_eq!(states(&album, PEER)[1], offline, "what was said last");
}

#[test]
fn a_song_that_failed_after_it_was_told_as_queued_can_be_sent_again() {
    let mut pick = answered(vec![queued(); 3]);
    assert!(pick.take_all_queued().is_some());
    pick.check(60_000);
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

    let request = sends(&mut pick, &peer_song("3"), 70_000);
    assert_eq!(request.items, [song("peer", "3")]);
    gets(&mut pick, &request, queued(), 70_100);
    let done = pick.take_all_queued().unwrap();
    assert_eq!(done.queued, 1, "the others were told before");
}

#[test]
fn the_newest_try_counts_whatever_an_older_one_said() {
    // Missing on the album page, taken in Direct search, failed, taken there from another source.
    let mut album = answered(vec![queued(), queued(), not_shared()]);
    let mut direct = album.beside(page());
    let request = sends(&mut direct, &peer_song("3"), 1_000);
    gets(&mut direct, &request, queued(), 1_100);
    direct.check(60_000);
    let asked = direct.ask(60_000);
    let last = asked[0].files.len() - 1;
    let mut said = vec![SentFileState::Queued; last];
    said.push(SentFileState::Refused(offline()));
    assert!(direct.told(&asked[0], &said, 60_100));
    assert_eq!(result(&album, 60_100).other_source, 1);
    assert_eq!(states(&direct, ITEM)[2], EMPTY);

    let request = sends(&mut direct, &item_song("3"), 61_000);
    assert_eq!(states(&album, ITEM)[2], SENDING);
    gets(&mut direct, &request, queued(), 61_100);
    album.check(120_000);
    let asked = album.ask(120_000);
    let files: Vec<(&str, usize)> = (asked.iter())
        .map(|asked| (&*asked.search_id, asked.files.len()))
        .collect();
    let newest = [("in-soulseek", 2), ("in-archive", 1)];
    assert_eq!(files, newest, "nobody asks for the first tries again");
    assert_eq!(
        (states(&album, PEER), states(&album, ITEM)),
        (vec![QUEUED; 3], vec![QUEUED; 3])
    );
    assert!(!album.choose_other_source() && album.retry(120_000, []).is_empty());
    assert_eq!(album.send_ticked(120_000, []), []);

    // The other way round: refused last, it has its box although it was queued before.
    let mut own = answered(vec![queued(); 3]);
    own.check(10_000);
    hears(&mut own, SentFileState::Refused(offline()), 10_100);
    let mut later = own.beside(page());
    let request = sends(&mut later, &item_song("3"), 20_000);
    gets(&mut later, &request, busy(), 20_100);
    assert_eq!(states(&own.beside(page()), PEER), [EMPTY; 3]);
}

/// A file of a direct search, which names no artist, in a folder of its owner.
fn found(owner: &str, folder: &str) -> DownloadableItem {
    DownloadableItem {
        title: "03 - Rust and Salt".into(),
        artist: String::new(),
        album: String::new(),
        ..song(owner, &format!("{folder}/03 - Rust and Salt.flac"))
    }
}

#[test]
fn a_refused_song_is_not_missing_once_another_file_of_it_was_taken() {
    let files = [
        found("peer", "Static Harbor/Codes"),
        found("other", "Music/Codes (1998)"),
        found("third", "downloads/complete"),
    ];
    let sources = |files: &[DownloadableItem]| {
        (files.iter())
            .map(|file| source(0.9, vec![file.clone()]))
            .collect()
    };
    let state = |page: &Page, at: usize| {
        let key = song_key(&files[at]);
        (page.view(0).cards.iter().flat_map(|card| &card.songs))
            .find(|song| song.key == key)
            .unwrap()
            .state
    };
    let mut pick = Page::with_found("direct", sources(&files));
    let request = sends(&mut pick, &song_key(&files[0]), 0);
    gets(&mut pick, &request, not_shared(), 0);
    assert_eq!(
        result(&pick, 0).heading,
        heading(HeadingKind::NothingQueued, 0, 1)
    );
    assert_eq!((state(&pick, 1), state(&pick, 2)), (EMPTY, EMPTY));

    let request = sends(&mut pick, &song_key(&files[1]), 0);
    let mut refused = pick.clone();
    gets(&mut refused, &request, busy(), 0);
    assert_eq!(result(&refused, 0).heading.songs, 1, "still one song");

    gets(&mut pick, &request, queued(), 0);
    assert_eq!(download(&pick).0, 0, "nothing is missing any more");
    assert!(!pick.choose_other_source() && pick.retry(0, []).is_empty());
    let words = [state(&pick, 0), state(&pick, 1), state(&pick, 2)];
    assert_eq!(words, [NOT_SHARED, QUEUED, EMPTY], "each its own");
    assert_eq!(pick.take_all_queued().map(|done| done.queued), Some(1));
    let words = [state(&pick, 0), state(&pick, 1)];
    assert_eq!(words, [NOT_SHARED, QUEUED], "also when it is told");
}

#[test]
fn a_song_that_turns_out_to_run_outside_soulbeet_is_no_longer_called_queued() {
    let mut pick = answered(vec![queued(); 3]);
    pick.check(10_000);
    hears(&mut pick, SentFileState::AlreadyInFlight, 10_100);
    let in_flight = SongState::Answered(SongAnswer::Unconfirmed(Doubt::InFlight));
    assert_eq!(states(&pick, PEER), [in_flight; 3]);
    assert_eq!(states(&pick.beside(page()), PEER), [EMPTY; 3]);
}

#[test]
fn a_song_another_page_is_not_sure_of_has_no_box_until_the_server_says_no() {
    let mut pick = page();
    let mut own = of_one_song(&pick, "peer", "2");
    let request = sends(&mut own, &peer_song("2"), 0);
    own.answered(&request, Err(None), 0);
    assert_eq!(states(&pick, PEER), [EMPTY, UNSURE, EMPTY]);
    let mut came = pick.clone();
    assert_eq!(hears(&mut came, SentFileState::Queued, 10_000), 1);
    assert_eq!(states(&came, PEER), [EMPTY, QUEUED, EMPTY]);
    assert_eq!(hears(&mut pick, SentFileState::Unknown, 10_000), 1);
    assert_eq!(states(&pick, PEER), [EMPTY; 3], "it never got there");
    assert_eq!(pick.retry(20_000, []), [], "it is not of this page");
}

#[test]
fn opening_a_page_asks_once_and_a_change_in_transfers_no_more_often_than_that() {
    let mut pick = answered(vec![queued(); 3]);
    let mut asked_at = Vec::new();
    pick.check(5_000);
    assert_eq!(pick.ask(5_000), [], "the server has just answered");
    for second in 5..600 {
        let now_ms = second * 1_000;
        // A row of Transfers moves all the time.
        pick.transfers_changed(now_ms);
        if hears(&mut pick, SentFileState::Queued, now_ms) > 0 {
            asked_at.push(second);
        }
    }
    assert_eq!(asked_at[..5], [10, 20, 30, 50, 90]);
    let gaps = asked_at[5..].windows(2).map(|pair| pair[1] - pair[0]);
    assert!(gaps.clone().count() > 5 && gaps.clone().all(|gap| gap == 60));
    assert_eq!(states(&pick, PEER), [QUEUED; 3]);
}

#[test]
fn an_older_server_that_knows_nothing_changes_nothing_and_is_left_alone() {
    let mut pick = answered(vec![queued(); 3]);
    pick.check(60_000);
    let asked = pick.ask(60_000);
    assert!(!pick.told(&asked[0], &[const { SentFileState::Unknown }; 3], 60_100));
    assert_eq!(states(&pick, PEER), [QUEUED; 3]);

    // It does not even answer.
    let mut pick = answered(vec![queued(); 3]);
    pick.check(0);
    let mut last = 0;
    for second in 0..2_000 {
        pick.transfers_changed(second * 1_000);
        if !pick.ask(second * 1_000).is_empty() {
            last = second;
        }
    }
    assert!((540..=660).contains(&last), "{last}");
    pick.check(3_000_000);
    assert_eq!(pick.ask(3_000_000).len(), 1, "opening a page tries again");
}

#[test]
fn nothing_is_known_any_more_after_signing_out() {
    let mut pick = page();
    let requests = sent_all(&mut pick);
    pick.signs_out();
    let mut next = pick.beside(page());
    assert_eq!(states(&next, PEER), [EMPTY; 3]);
    let request = sends(&mut next, &peer_song("3"), 0);
    // The answer to the listener before comes late, and is none for this one.
    gets(&mut next, &requests[0], queued(), 100);
    assert_eq!(states(&next, PEER), [EMPTY, EMPTY, TICKED]);
    gets(&mut next, &request, busy(), 200);
    assert_eq!(result(&next, 200).retry, 1);
}

#[test]
fn a_put_away_page_keeps_what_was_sent_and_nothing_else() {
    let mut pick = answered(vec![queued(), queued(), busy()]);
    pick.put_away();
    let view = pick.view(0);
    assert!(view.has_open_songs && view.cards.is_empty() && view.sources == 0);
    assert_eq!(result(&pick, 0).retry, 1);
}

#[test]
fn a_song_asked_for_elsewhere_has_no_box_until_it_failed() {
    let by_its_arrow = |state| {
        let song = song("somebody", "2");
        let folder = format!("Static Harbor/Driftwood Codes/02 - {}.flac", song.title);
        DownloadProgress {
            item: folder,
            batch_label: Some(format!("{} - {}", song.artist, song.title)),
            ..row(&song, "t1", state)
        }
    };
    let running = SongState::Answered(SongAnswer::AlreadyRunning);
    let mut pick = page();
    pick.toggle_song(&peer_song("2"));
    assert_eq!(states(&pick, PEER), [EMPTY, TICKED, EMPTY]);
    assert!(pick.sees_others(&[by_its_arrow(DownloadState::InProgress)]));
    assert_eq!(states(&pick, PEER), [EMPTY, running, EMPTY]);
    assert!(
        !pick.sees_others(&[by_its_arrow(DownloadState::Queued)]),
        "nothing new"
    );
    // Not even together with the others, or after it was ticked.
    let sent: usize = sent_all(&mut pick)
        .iter()
        .map(|request| request.items.len())
        .sum();
    assert_eq!(sent, 2);

    let mut pick = page();
    pick.sees_others(&[by_its_arrow(DownloadState::InProgress)]);
    assert!(pick.sees_others(&[by_its_arrow(DownloadState::Failed("gone".into()))]));
    assert_eq!(states(&pick, PEER), [EMPTY; 3]);
}
