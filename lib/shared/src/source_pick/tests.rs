use super::test_support::{song, source};
use super::*;
use crate::download::{
    DownloadState, EnqueueStatus, QueuedDownload, SentFile, SentFileState, MAX_SENT_FILES,
};
use crate::transfers::TransferProblem;

mod ended;
mod once;
mod order;
mod other;
mod page;
mod record;

use page::Page;

const ARCHIVE: &str = crate::archive::BACKEND_ID;
const SOULSEEK: &str = crate::slskd::BACKEND_ID;
const YOUTUBE: &str = crate::ytdlp::BACKEND_ID;

fn on(backend: &str, mut item: DownloadableItem) -> DownloadableItem {
    item.backend = backend.into();
    item
}

/// Three songs on Soulseek, the recommended source, and the same three on Internet Archive.
fn page() -> Page {
    let mut pick = Page::default();
    pick.search_started(SearchFor::Page, [SOULSEEK, ARCHIVE]);
    let files = |backend, owner| {
        let song = |id: &str| on(backend, song(owner, id));
        vec![song("1"), song("2"), song("3")]
    };
    let archive = source(0.7, files(ARCHIVE, "item"));
    pick.search_found(SearchFor::Page, ARCHIVE, "in-archive", vec![archive], true);
    let soulseek = source(0.9, files(SOULSEEK, "peer"));
    pick.search_found(
        SearchFor::Page,
        SOULSEEK,
        "in-soulseek",
        vec![soulseek],
        true,
    );
    pick
}

const PEER: &str = "slskd::peer::Driftwood Codes";
const ITEM: &str = "archive::item::Driftwood Codes";

fn peer_song(id: &str) -> String {
    song_key(&song("peer", id))
}

fn item_song(id: &str) -> String {
    song_key(&on(ARCHIVE, song("item", id)))
}

fn sent_all(pick: &mut Page) -> Vec<SendRequest> {
    pick.toggle_all(PEER);
    pick.send_ticked(0, [])
}

fn lines(request: &SendRequest, statuses: Vec<EnqueueStatus>) -> Vec<QueuedDownload> {
    (request.items.iter().zip(statuses))
        .map(|(item, status)| QueuedDownload {
            id: item.id.clone(),
            source: item.source.clone(),
            item: item.id.clone(),
            size: 0,
            status,
        })
        .collect()
}

fn failed(code: FailureCode, retry: RetryAdvice) -> EnqueueStatus {
    EnqueueStatus::Failed(Failure::new(
        code,
        Stage::Enqueue,
        retry,
        "said by the server",
    ))
}

fn not_shared() -> EnqueueStatus {
    failed(
        FailureCode::TransferRejectedNotShared,
        RetryAdvice::OtherSource,
    )
}

fn busy() -> EnqueueStatus {
    failed(
        FailureCode::TransferRejectedPeerBusy,
        RetryAdvice::SameSourceLater,
    )
}

/// The three songs of the peer, sent and answered with `statuses` at 0 ms.
fn answered(statuses: Vec<EnqueueStatus>) -> Page {
    let mut pick = page();
    let requests = sent_all(&mut pick);
    let answer = lines(&requests[0], statuses);
    pick.answered(&requests[0], Ok(answer), 0);
    pick
}

fn result(pick: &Page, now_ms: i64) -> PickResult {
    match pick.view(now_ms).bar {
        PickBar::Result(result) => result,
        other => panic!("{other:?}"),
    }
}

fn download(pick: &Page) -> (usize, Vec<String>, bool) {
    match pick.view(0).bar {
        PickBar::Choose {
            songs,
            services,
            name_services,
            ..
        } => (songs, services, name_services),
        other => panic!("{other:?}"),
    }
}

fn states(pick: &Page, card: &str) -> Vec<SongState> {
    let view = pick.view(0);
    let card = view.cards.iter().find(|shown| shown.key == card).unwrap();
    card.songs.iter().map(|song| song.state).collect()
}

fn heading(kind: HeadingKind, queued: usize, songs: usize) -> Heading {
    Heading {
        kind,
        queued,
        songs,
    }
}

fn reason(kind: ReasonKind, title: &str) -> Reason {
    Reason {
        kind,
        title: Some(title.into()),
        songs: 1,
        wait: None,
    }
}

fn row(item: &DownloadableItem, id: &str, state: DownloadState) -> DownloadProgress {
    let mut row =
        DownloadProgress::queued(id.into(), item.source.clone(), item.id.clone(), 30_000_000);
    row.state = state;
    row
}

const EMPTY: SongState = SongState::Box { ticked: false };
const TICKED: SongState = SongState::Box { ticked: true };
const QUEUED: SongState = SongState::Answered(SongAnswer::Queued);

#[test]
fn it_opens_with_the_recommended_source_open_and_nothing_ticked() {
    let view = page().view(0);
    let cards: Vec<(&str, bool, bool)> = (view.cards.iter())
        .map(|card| (card.key.as_str(), card.open, card.best))
        .collect();
    assert_eq!(cards, [(PEER, true, true), (ITEM, false, false)]);
    assert_eq!(
        (view.sources, view.searching, view.nothing_found),
        (2, false, false)
    );
    assert_eq!(states(&page(), PEER), [EMPTY; 3]);
    assert_eq!(download(&page()), (0, vec![], false));
}

#[test]
fn one_box_ticks_every_song_of_a_source_and_unticks_them_again() {
    let mut pick = page();
    let all = |pick: &Page| pick.view(0).cards[0].all;
    assert_eq!(all(&pick), AllTicked::None);
    pick.toggle_song(&peer_song("2"));
    assert_eq!(all(&pick), AllTicked::Some);
    pick.toggle_all(PEER);
    assert_eq!(
        (all(&pick), states(&pick, PEER)),
        (AllTicked::All, vec![TICKED; 3])
    );
    assert_eq!(
        states(&pick, ITEM),
        [EMPTY; 3],
        "another source is never ticked along"
    );
    pick.toggle_all(PEER);
    assert_eq!(
        (all(&pick), states(&pick, PEER)),
        (AllTicked::None, vec![EMPTY; 3])
    );
}

#[test]
fn a_source_with_one_song_needs_no_second_box() {
    let pick = Page::with_found("s", vec![source(1.0, vec![song("peer", "1")])]);
    let view = pick.view(0);
    assert_eq!(
        (view.cards[0].all, view.cards[0].best),
        (AllTicked::NoBox, false)
    );
}

#[test]
fn ticks_stay_when_a_filter_hides_their_source_and_the_bar_names_it() {
    let mut pick = page();
    pick.toggle_song(&peer_song("1"));
    assert_eq!(download(&pick), (1, vec!["Soulseek".into()], false));
    pick.set_service(Some(ARCHIVE.into()));
    let view = pick.view(0);
    assert_eq!(
        view.cards
            .iter()
            .map(|card| (&*card.key, card.open))
            .collect::<Vec<_>>(),
        [(ITEM, true)]
    );
    assert_eq!(view.filters.active, 1);
    assert_eq!(download(&pick), (1, vec!["Soulseek".into()], true));
    pick.toggle_song(&item_song("3"));
    let both = vec!["Internet Archive".to_string(), "Soulseek".to_string()];
    assert_eq!(download(&pick), (2, both, true));
    pick.toggle_all(ITEM);
    let one = vec!["Internet Archive".to_string()];
    assert_eq!(download(&pick), (3, one, false), "no song is ticked twice");
}

#[test]
fn best_match_belongs_to_the_recommended_source_in_every_order() {
    let mut pick = page();
    let quick = |mut item: DownloadableItem| {
        item.facts.source_upload_speed = Some(9_000_000);
        on(ARCHIVE, item)
    };
    let group = source(0.7, vec![quick(song("item", "1"))]);
    pick.search_found(SearchFor::Page, ARCHIVE, "in-archive", vec![group], true);
    pick.set_sort(SourceSort::Fastest);
    let view = pick.view(0);
    let cards: Vec<(&str, bool)> = view
        .cards
        .iter()
        .map(|card| (&*card.key, card.best))
        .collect();
    assert_eq!(cards, [(ITEM, false), (PEER, true)]);
    assert_eq!(view.filters.active, 1);
}

#[test]
fn a_service_that_did_not_answer_is_named_and_can_be_asked_again() {
    let mut pick = page();
    pick.search_started(SearchFor::Page, [YOUTUBE]);
    assert!(pick.view(0).searching);
    pick.search_failed(SearchFor::Page, YOUTUBE);
    let view = pick.view(0);
    let names: Vec<&str> = view
        .unavailable
        .iter()
        .map(|service| &*service.name)
        .collect();
    assert_eq!((names, view.searching), (vec!["YouTube Music"], false));
    assert_eq!(
        view.filters.services.len(),
        2,
        "no filter for a service without sources"
    );
    pick.search_started(SearchFor::Page, [YOUTUBE]);
    let view = pick.view(0);
    assert_eq!((view.unavailable.len(), view.searching), (0, true));
}

#[test]
fn a_search_that_could_ask_nobody_says_why() {
    let mut pick = Page::default();
    pick.set_left_out(Some(LeftOut::Lossy));
    pick.search_started(SearchFor::Page, []);
    let view = pick.view(0);
    assert_eq!(
        (view.nothing_found, view.no_answer, view.left_out),
        (false, Some(NoAnswer::NoneFits), Some(LeftOut::Lossy))
    );
    pick.set_left_out(Some(LeftOut::NoneOn));
    assert_eq!(pick.view(0).no_answer, Some(NoAnswer::NoneOn));
}

type End = fn(&mut Page, &str);

/// A search with nothing found, in which each service ended as `ends` says.
fn ended(ends: &[(&str, End)]) -> Page {
    let mut pick = Page::default();
    pick.search_opened(SearchFor::Page);
    pick.search_started(SearchFor::Page, ends.iter().map(|end| end.0));
    for (service, end) in ends {
        assert_eq!(pick.view(0).no_answer, None, "not before the last one");
        end(&mut pick, service);
    }
    pick
}

fn has_nothing(pick: &mut Page, service: &str) {
    pick.search_found(SearchFor::Page, service, "s", vec![], true);
}

fn is_late(pick: &mut Page, service: &str) {
    pick.search_found(SearchFor::Page, service, "s", vec![], false);
    pick.search_timed_out(SearchFor::Page, service);
}

fn fails(pick: &mut Page, service: &str) {
    pick.search_failed(SearchFor::Page, service);
}

#[test]
fn services_that_did_not_answer_never_mean_that_there_is_nothing() {
    let says = |pick: Page| {
        let view = pick.view(0);
        (view.no_answer, view.nothing_found, view.unavailable.len())
    };
    assert_eq!(
        says(ended(&[(SOULSEEK, fails), (ARCHIVE, fails)])),
        (Some(NoAnswer::Failed), false, 2)
    );
    assert_eq!(
        says(ended(&[(SOULSEEK, is_late), (ARCHIVE, is_late)])),
        (Some(NoAnswer::TimedOut), false, 2)
    );
    assert_eq!(
        says(ended(&[(SOULSEEK, is_late), (ARCHIVE, fails)])),
        (Some(NoAnswer::Failed), false, 2)
    );
    assert_eq!(
        says(ended(&[(SOULSEEK, has_nothing), (ARCHIVE, fails)])),
        (None, true, 1)
    );
}

#[test]
fn a_service_that_ran_out_of_time_keeps_what_it_found() {
    let mut pick = page();
    pick.toggle_song(&item_song("2"));
    pick.search_started(SearchFor::Page, [ARCHIVE, YOUTUBE]);
    pick.search_timed_out(SearchFor::Page, ARCHIVE);
    pick.search_timed_out(SearchFor::Page, YOUTUBE);
    let view = pick.view(0);
    let names: Vec<&str> = (view.unavailable.iter())
        .map(|service| &*service.name)
        .collect();
    assert_eq!(names, ["YouTube Music"], "the other one has sources here");
    assert_eq!((view.sources, view.no_answer), (2, None));
    assert_eq!(states(&pick, ITEM)[1], TICKED, "nothing is unticked");
}

#[test]
fn what_was_said_stays_while_they_are_asked_again() {
    let mut pick = ended(&[(SOULSEEK, fails), (ARCHIVE, is_late)]);
    pick.search_opened(SearchFor::Page);
    let missed = |pick: &Page| {
        let view = pick.view(0);
        (view.no_answer, view.searching, view.nothing_found)
    };
    let again = (Some(NoAnswer::Failed), true, false);
    assert_eq!(missed(&pick), again);
    pick.search_started(SearchFor::Page, [SOULSEEK, ARCHIVE]);
    assert_eq!(missed(&pick), again);
    has_nothing(&mut pick, SOULSEEK);
    assert_eq!(missed(&pick), again);
    let found = source(0.4, vec![on(ARCHIVE, song("item", "2"))]);
    pick.search_found(SearchFor::Page, ARCHIVE, "s", vec![found], false);
    assert_eq!(missed(&pick), (None, true, false), "there is something now");
    pick.search_found(SearchFor::Page, ARCHIVE, "s", vec![], true);
    assert_eq!(missed(&pick), (None, false, false));

    let mut pick = ended(&[(SOULSEEK, fails)]);
    pick.search_opened(SearchFor::Page);
    pick.search_started(SearchFor::Page, [SOULSEEK]);
    has_nothing(&mut pick, SOULSEEK);
    assert_eq!(missed(&pick), (None, false, true));
    pick.search_opened(SearchFor::Page);
    assert_eq!(missed(&pick), (None, true, false));

    let mut pick = ended(&[(SOULSEEK, fails)]);
    pick.search_anew();
    assert_eq!(missed(&pick), (None, true, false), "other words");
}

#[test]
fn nothing_found_is_only_said_when_the_search_is_over() {
    let mut pick = Page::default();
    pick.search_opened(SearchFor::Page);
    let view = pick.view(0);
    assert!(view.searching && !view.nothing_found);
    pick.search_started(SearchFor::Page, [SOULSEEK]);
    assert!(!pick.view(0).nothing_found);
    pick.search_found(SearchFor::Page, SOULSEEK, "s", vec![], true);
    assert!(pick.view(0).nothing_found);
}

#[test]
fn songs_are_asked_for_under_the_search_that_found_them() {
    let mut pick = page();
    pick.toggle_all(PEER);
    pick.toggle_song(&item_song("2"));
    assert_eq!(
        (states(&pick, PEER), states(&pick, ITEM)),
        (vec![TICKED, EMPTY, TICKED], vec![EMPTY, TICKED, EMPTY]),
        "a song comes from one source only"
    );
    let requests = pick.send_ticked(0, []);
    let sent: Vec<(&str, usize)> = (requests.iter())
        .map(|request| (&*request.search_id, request.items.len()))
        .collect();
    assert_eq!(sent, [("in-soulseek", 2), ("in-archive", 1)]);
}

#[test]
fn a_song_a_source_has_in_two_formats_is_ticked_once() {
    let file = |name: &str, title: &str, quality_score| DownloadableItem {
        title: title.into(),
        quality_score,
        ..song("peer", &format!("Codes/{name}"))
    };
    let files = vec![
        file("01 - One.mp3", "One", 0.4),
        file("01 - One.flac", "One", 1.0),
        file("02 - Two.flac", "Two", 1.0),
    ];
    let mut pick = Page::with_found("s", vec![source(1.0, files)]);
    pick.toggle_all(PEER);
    assert_eq!(states(&pick, PEER), [EMPTY, TICKED, TICKED]);
    assert_eq!(pick.view(0).cards[0].all, AllTicked::All);
    assert_eq!(download(&pick).0, 2);
    pick.toggle_all(PEER);
    assert_eq!(states(&pick, PEER), [EMPTY; 3]);
}

#[test]
fn nothing_can_be_ticked_or_sent_twice_while_an_answer_is_awaited() {
    let mut pick = page();
    let requests = sent_all(&mut pick);
    assert!(pick.view(0).sending);
    assert_eq!(states(&pick, PEER), [TICKED; 3]);
    assert_eq!(download(&pick).0, 3, "the bar stays as it was");
    pick.toggle_song(&peer_song("1"));
    pick.toggle_all(ITEM);
    assert_eq!(pick.send_ticked(0, []), []);
    assert_eq!(
        (states(&pick, PEER), states(&pick, ITEM)),
        (vec![TICKED; 3], vec![EMPTY; 3])
    );
    pick.choose_other_source();
    let answer = lines(&requests[0], vec![EnqueueStatus::Enqueued; 3]);
    pick.answered(&requests[0], Ok(answer), 0);
    assert!(!pick.view(0).sending);
}

#[test]
fn a_song_no_longer_shared_needs_another_source_and_only_it_is_sent_again() {
    let queued = EnqueueStatus::Enqueued;
    let mut pick = answered(vec![queued.clone(), queued.clone(), not_shared()]);
    let bar = result(&pick, 0);
    assert_eq!(bar.heading, heading(HeadingKind::NeedsSource, 2, 1));
    assert_eq!(bar.reasons, [reason(ReasonKind::NotShared, "Song 3")]);
    assert_eq!((bar.retry, bar.other_source, bar.transfers), (0, 1, true));
    assert_eq!(pick.retry(0, []), [], "its source has nothing to retry");
    assert_eq!(pick.take_all_queued(), None);

    assert!(!pick.choose_other_source(), "the archive has it already");
    let view = pick.view(0);
    assert_eq!(view.other_source.unwrap().title.as_deref(), Some("Song 3"));
    let songs: Vec<(&str, bool, Vec<SongState>)> = (view.cards.iter())
        .map(|card| {
            (
                &*card.key,
                card.open,
                card.songs.iter().map(|s| s.state).collect(),
            )
        })
        .collect();
    assert_eq!(songs, [(ITEM, true, vec![TICKED])]);

    let requests = pick.send_ticked(0, []);
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].search_id, "in-archive");
    assert_eq!(requests[0].items, [on(ARCHIVE, song("item", "3"))]);
    assert_eq!(
        pick.view(0).cards.len(),
        1,
        "it stays in sight while it is sent"
    );
    pick.answered(&requests[0], Ok(lines(&requests[0], vec![queued])), 0);
    assert_eq!(states(&pick, PEER), [QUEUED; 3]);
    let done = pick.take_all_queued().unwrap();
    assert_eq!((done.queued, done.already_running), (3, 0));
    assert_eq!(done.album.as_deref(), Some("Driftwood Codes"));
    assert_eq!(done.services, ["Soulseek", "Internet Archive"]);
    assert_eq!(pick.take_all_queued(), None, "it is told once");
}

#[test]
fn retry_sends_only_the_songs_whose_source_takes_them_later() {
    let mut pick = answered(vec![EnqueueStatus::Enqueued, not_shared(), busy()]);
    let bar = result(&pick, 0);
    assert_eq!(bar.heading, heading(HeadingKind::NotSent, 1, 2));
    assert_eq!(
        bar.reasons,
        [
            reason(ReasonKind::NotShared, "Song 2"),
            reason(ReasonKind::Busy, "Song 3")
        ]
    );
    assert_eq!((bar.retry, bar.other_source), (1, 1));
    let requests = pick.retry(0, []);
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].items, [song("peer", "3")]);
    assert_eq!(
        result(&pick, 0),
        bar,
        "the bar keeps its words while it is sent"
    );
    pick.answered(
        &requests[0],
        Ok(lines(&requests[0], vec![EnqueueStatus::Enqueued])),
        0,
    );
    let bar = result(&pick, 0);
    assert_eq!(bar.heading, heading(HeadingKind::NeedsSource, 2, 1));
    assert_eq!((bar.retry, bar.other_source), (0, 1));
}

#[test]
fn retry_waits_as_long_as_the_source_asks() {
    let wait = Failure::new(
        FailureCode::TransferRejectedPeerBusy,
        Stage::Enqueue,
        RetryAdvice::SameSourceLater,
        "busy",
    )
    .with_retry_after(30);
    let queued = EnqueueStatus::Enqueued;
    let mut pick = answered(vec![queued.clone(), queued, EnqueueStatus::Failed(wait)]);
    assert_eq!(
        (result(&pick, 0).wait, result(&pick, 0).retry),
        (Some(30), 1)
    );
    assert_eq!(result(&pick, 12_300).reasons[0].wait, Some(18));
    assert_eq!(pick.retry(12_300, []), []);
    assert_eq!(
        (result(&pick, 30_000).wait, result(&pick, 30_000).retry),
        (None, 1)
    );
    assert!(pick.counts_down(29_999) && !pick.counts_down(30_000));
    assert_eq!(pick.retry(30_000, []).len(), 1);
}

#[test]
fn an_accepted_song_never_gets_a_box_again() {
    let mut pick = answered(vec![
        EnqueueStatus::Enqueued,
        EnqueueStatus::AlreadyRunning,
        busy(),
    ]);
    pick.set_sort(SourceSort::Fastest);
    pick.set_service(Some(SOULSEEK.into()));
    pick.set_service(None);
    pick.toggle_all(PEER);
    pick.toggle_song(&peer_song("1"));
    let running = SongState::Answered(SongAnswer::AlreadyRunning);
    assert_eq!(states(&pick, PEER)[..2], [QUEUED, running]);
    assert_eq!(pick.send_ticked(0, []), []);
    assert_eq!(
        result(&pick, 0).heading,
        heading(HeadingKind::NotSent, 1, 1)
    );
}

#[test]
fn a_song_accepted_from_one_source_has_no_box_in_the_others() {
    let pick = answered(vec![
        EnqueueStatus::Enqueued,
        EnqueueStatus::AlreadyRunning,
        busy(),
    ]);
    let running = SongState::Answered(SongAnswer::AlreadyRunning);
    assert_eq!(states(&pick, ITEM), [QUEUED, running, EMPTY]);

    let mut pick = page();
    let mut live = on(ARCHIVE, song("item", "1"));
    live.title = "Song 1 (Live)".into();
    let extra = source(0.5, vec![live]);
    pick.search_found(SearchFor::Page, ARCHIVE, "in-archive", vec![extra], true);
    let requests = sent_all(&mut pick);
    let answer = lines(&requests[0], vec![EnqueueStatus::Enqueued; 3]);
    pick.answered(&requests[0], Ok(answer), 0);
    assert_eq!(states(&pick, ITEM), [EMPTY], "nobody can be sure of it");
}

#[test]
fn a_ticked_song_brings_the_download_back_and_an_unticked_one_the_result() {
    let queued = EnqueueStatus::Enqueued;
    let mut pick = answered(vec![queued.clone(), queued, busy()]);
    let before = result(&pick, 0);
    assert!(pick.view(0).has_open_songs);
    pick.toggle_song(&item_song("3"));
    assert_eq!(download(&pick).0, 1);
    assert!(
        pick.view(0).has_open_songs,
        "the page still knows what was sent"
    );
    pick.toggle_song(&item_song("3"));
    assert_eq!(result(&pick, 0), before);
}

#[test]
fn a_missing_song_taken_from_another_card_is_no_longer_missing() {
    let queued = || EnqueueStatus::Enqueued;
    for refused in [not_shared(), busy()] {
        let mut pick = answered(vec![queued(), queued(), refused]);
        pick.toggle_song(&item_song("3"));
        let requests = pick.send_ticked(0, []);
        assert_eq!(requests[0].items, [on(ARCHIVE, song("item", "3"))]);
        assert_eq!(download(&pick).0, 1, "until the answer is there");
        pick.answered(&requests[0], Ok(lines(&requests[0], vec![queued()])), 0);
        assert_eq!(
            (states(&pick, PEER), states(&pick, ITEM)),
            (vec![QUEUED; 3], vec![QUEUED; 3])
        );
        assert_eq!(pick.retry(0, []), []);
        assert!(!pick.choose_other_source() && pick.view(0).other_source.is_none());
        let done = pick.take_all_queued().unwrap();
        assert_eq!((done.queued, done.already_running), (3, 0));
        assert!(!pick.view(0).has_open_songs);
    }
    // Refused there too, it is still one missing song.
    let mut pick = answered(vec![queued(), queued(), not_shared()]);
    pick.toggle_song(&item_song("3"));
    let requests = pick.send_ticked(0, []);
    pick.answered(&requests[0], Ok(lines(&requests[0], vec![busy()])), 0);
    let bar = result(&pick, 0);
    assert_eq!(bar.heading, heading(HeadingKind::NotSent, 2, 1));
    assert_eq!((bar.retry, bar.other_source), (1, 0));
}

#[test]
fn a_search_for_the_same_still_knows_what_was_sent() {
    let queued = || EnqueueStatus::Enqueued;
    let mut pick = answered(vec![queued(), queued(), busy()]);
    pick.set_sort(SourceSort::Fastest);
    pick.search_anew();
    assert!(pick.view(0).searching && pick.view(0).cards.is_empty());
    let again = source(0.9, ["1", "2", "3"].map(|id| song("peer", id)).to_vec());
    pick.search_started(SearchFor::Page, [SOULSEEK]);
    pick.search_found(SearchFor::Page, SOULSEEK, "anew", vec![again], true);
    assert_eq!(states(&pick, PEER)[..2], [QUEUED; 2]);
    assert_eq!(result(&pick, 0).retry, 1);
    assert_eq!(pick.view(0).filters.active, 0);
}

/// The three songs of the peer, sent without an answer for the last one at 0 ms.
fn unanswered() -> Page {
    let mut pick = page();
    let requests = sent_all(&mut pick);
    let mut answer = lines(&requests[0], vec![EnqueueStatus::Enqueued; 3]);
    answer.pop();
    pick.answered(&requests[0], Ok(answer), 0);
    pick
}

const UNSURE: SongState = SongState::Answered(SongAnswer::Unconfirmed(Doubt::NoAnswer));

#[test]
fn a_song_nobody_answered_for_is_looked_up_in_transfers() {
    let mut pick = unanswered();
    let bar = result(&pick, 0);
    assert_eq!(bar.heading, heading(HeadingKind::NotConfirmed, 2, 1));
    assert_eq!(bar.reasons, [reason(ReasonKind::MayBeOnItsWay, "Song 3")]);
    assert_eq!((bar.retry, bar.other_source, bar.transfers), (0, 0, true));
    assert_eq!(pick.retry(0, []), [], "it may be on its way");
    assert_eq!(states(&pick, ITEM)[2], UNSURE, "from another source too");

    let listed = row(&song("peer", "3"), "t3", DownloadState::InProgress);
    assert!(pick.compare_with_transfers([&listed], 1_000));
    assert_eq!(states(&pick, PEER), [QUEUED; 3]);
    assert_eq!(pick.take_all_queued().map(|done| done.queued), Some(3));
}

#[test]
fn a_song_missing_in_transfers_is_not_called_not_sent() {
    let mut pick = unanswered();
    assert!(!pick.compare_with_transfers([], 3_600_000));
    assert_eq!(states(&pick, PEER)[2], UNSURE);
    assert_eq!(pick.retry(3_600_000, []), []);
}

#[test]
fn the_server_is_asked_what_became_of_a_song_it_never_answered_for() {
    let mut pick = unanswered();
    assert_eq!(pick.asks_at_ms(), Some(10_000));
    assert_eq!(pick.ask(9_999), [], "it may still arrive");
    let asked = pick.ask(10_000);
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].search_id, "in-soulseek");
    let file = SentFile {
        source: "peer".into(),
        item: "3".into(),
    };
    assert_eq!(asked[0].files, [file]);
    assert_eq!(pick.ask(10_001), [], "one question at a time");
    assert_eq!(pick.asks_at_ms(), Some(20_000), "the server may be gone");
    assert!(!pick.told(&asked[0], &[SentFileState::Undecided], 10_100));
    assert_eq!(states(&pick, PEER)[2], UNSURE);

    let told = |state| {
        let mut pick = pick.clone();
        assert!(pick.told(&asked[0], &[state], 10_100));
        assert_eq!(pick.asks_at_ms(), None);
        pick
    };
    assert_eq!(states(&told(SentFileState::Queued), PEER), [QUEUED; 3]);
    let running = SongState::Answered(SongAnswer::AlreadyRunning);
    assert_eq!(
        states(&told(SentFileState::AlreadyRunning), PEER)[2],
        running
    );

    let mut never_arrived = told(SentFileState::Unknown);
    let bar = result(&never_arrived, 10_100);
    assert_eq!(bar.heading, heading(HeadingKind::NotSent, 2, 1));
    assert_eq!(bar.reasons, [reason(ReasonKind::NeverArrived, "Song 3")]);
    assert_eq!(bar.retry, 1);
    let listed = row(&song("peer", "3"), "t3", DownloadState::InProgress);
    assert!(
        never_arrived.compare_with_transfers([&listed], 20_000),
        "it came after all"
    );
    assert_eq!(states(&never_arrived, PEER), [QUEUED; 3]);

    let gone = Failure::new(
        FailureCode::TransferRejectedNotShared,
        Stage::Enqueue,
        RetryAdvice::OtherSource,
        "File not shared.",
    );
    let refused = told(SentFileState::Refused(gone));
    assert_eq!(result(&refused, 0).other_source, 1);
}

#[test]
fn an_older_server_is_not_asked_for_ever() {
    let mut pick = unanswered();
    let mut last = 0;
    while let Some(at) = pick.asks_at_ms() {
        assert!(pick.waits(at));
        pick.ask(at);
        last = at;
    }
    assert!((600_000..=660_000).contains(&last), "{last}");
    assert!(!pick.waits(last));
    assert_eq!(states(&pick, PEER)[2], UNSURE);

    // One that says it is not decided yet is asked until it is.
    let mut pick = unanswered();
    while let Some(at) = pick.asks_at_ms().filter(|&at| at < 3_600_000) {
        let asked = pick.ask(at);
        pick.told(&asked[0], &[SentFileState::Undecided], at);
    }
    assert!(pick.waits(3_600_000));
}

#[test]
fn a_file_that_runs_outside_soulbeet_means_the_same_later_as_at_once() {
    let mut pick = unanswered();
    let asked = pick.ask(10_000);
    assert!(pick.told(&asked[0], &[SentFileState::AlreadyInFlight], 10_100));
    let in_flight = SongState::Answered(SongAnswer::Unconfirmed(Doubt::InFlight));
    assert_eq!(states(&pick, PEER)[2], in_flight);
    assert!(!pick.choose_other_source());
    assert!(!pick.waits(10_100), "nobody can say more");
}

#[test]
fn more_files_than_one_question_takes_are_asked_for_in_two() {
    let ids: Vec<String> = (0..MAX_SENT_FILES + 1).map(|n| n.to_string()).collect();
    let files = ids.iter().map(|id| song("peer", id)).collect();
    let mut pick = Page::with_found("s", vec![source(1.0, files)]);
    pick.toggle_all(PEER);
    let requests = pick.send_ticked(0, []);
    pick.answered(&requests[0], Err(None), 0);
    let asked = pick.ask(10_000);
    let files: Vec<usize> = asked.iter().map(|asked| asked.files.len()).collect();
    assert_eq!(files, [MAX_SENT_FILES, 1]);
    assert!(pick.told(&asked[1], &[SentFileState::Queued], 10_100));
}

#[test]
fn an_answer_about_an_earlier_try_does_not_count_for_the_next_one() {
    let mut pick = unanswered();
    let asked = pick.ask(10_000);
    pick.told(&asked[0], &[SentFileState::Unknown], 10_100);
    let requests = pick.retry(11_000, []);
    assert!(!pick.told(&asked[0], &[SentFileState::Unknown], 11_100));
    let answer = lines(&requests[0], vec![EnqueueStatus::Enqueued]);
    pick.answered(&requests[0], Ok(answer), 12_000);
    assert!(!pick.told(&asked[0], &[SentFileState::Unknown], 12_100));
    assert_eq!(states(&pick, PEER), [QUEUED; 3]);
}

#[test]
fn a_failed_or_cancelled_transfer_does_not_prove_that_a_song_is_queued() {
    let file = song("peer", "3");
    let offline = Failure::new(
        FailureCode::PeerOffline,
        Stage::Enqueue,
        RetryAdvice::OtherSource,
        "peer is offline",
    );
    let failed = row(&file, "3", DownloadState::Queued).failed_with(offline);
    let mut pick = unanswered();
    assert!(pick.compare_with_transfers([&failed], 1_000));
    let bar = result(&pick, 1_000);
    let kind = ReasonKind::Problem(TransferProblem::SourceOffline);
    assert_eq!(bar.reasons, [reason(kind, "Song 3")]);
    assert_eq!((bar.retry, bar.other_source), (0, 1));
    assert_eq!(pick.take_all_queued(), None);
    let again = row(&file, "t9", DownloadState::InProgress);
    assert!(
        pick.compare_with_transfers([&failed, &again], 2_000),
        "the server went on with it"
    );
    assert_eq!(states(&pick, PEER), [QUEUED; 3]);

    let mut pick = unanswered();
    let cancelled = row(&file, "t3", DownloadState::Cancelled);
    assert!(pick.compare_with_transfers([&cancelled], 1_000));
    let kind = ReasonKind::Code(FailureCode::TransferCancelled);
    assert_eq!(result(&pick, 1_000).reasons, [reason(kind, "Song 3")]);

    // One that was downloaded and not added is there while its files are kept.
    let not_added = Failure::new(
        FailureCode::ImportBeetsFailed,
        Stage::Import,
        RetryAdvice::NeedsUser,
        "beets failed",
    );
    let kept = DownloadProgress {
        retryable: true,
        ..row(&file, "t3", DownloadState::Queued).failed_with(not_added)
    };
    let mut pick = unanswered();
    assert!(pick.compare_with_transfers([&kept], 1_000));
    assert_eq!(states(&pick, PEER), [QUEUED; 3]);
}

#[test]
fn only_a_new_transfer_with_the_same_artist_and_title_stands_for_a_song() {
    let file = song("peer", "3");
    let old = row(&file, "before", DownloadState::Cancelled);
    let mut pick = page();
    pick.toggle_song(&peer_song("3"));
    let requests = pick.send_ticked(0, [&old]);
    pick.answered(&requests[0], Err(None), 0);
    assert!(!pick.compare_with_transfers([&old], 1_000));

    let from = |path: &str| {
        let mut renamed = row(&song("another", "x"), "now", DownloadState::Queued);
        renamed.item = path.into();
        renamed
    };
    for other in [
        "x/3",
        "Another Band/Other Album/01 - Song 3.flac",
        "Static Harbor/Driftwood Codes/03 - Song 3 (Live).flac",
    ] {
        assert!(
            !pick.compare_with_transfers([&from(other)], 1_000),
            "{other}"
        );
    }
    let replaced = from("Static Harbor/Driftwood Codes/03 - Song 3.flac");
    assert!(pick.compare_with_transfers([&old, &replaced], 1_000));
}

#[test]
fn a_transfer_of_another_sent_song_does_not_count() {
    let path = |backend, owner: &str| {
        let mut file = on(backend, song(owner, "3"));
        file.id = format!("Static Harbor/{owner}/03 - Song 3.flac");
        file
    };
    let mut long = path(ARCHIVE, "item");
    long.duration = Some(215);
    let mut pick = Page::with_found("a", vec![source(0.9, vec![path(SOULSEEK, "peer")])]);
    pick.search_found(
        SearchFor::Page,
        ARCHIVE,
        "b",
        vec![source(0.7, vec![long.clone()])],
        true,
    );
    // Not surely the same song, so both can be taken.
    pick.toggle_song(&song_key(&path(SOULSEEK, "peer")));
    pick.toggle_song(&song_key(&long));
    let requests = pick.send_ticked(0, []);
    let queued = lines(&requests[0], vec![EnqueueStatus::Enqueued]);
    pick.answered(&requests[0], Ok(queued), 0);
    pick.answered(&requests[1], Err(None), 0);
    let listed = row(&path(SOULSEEK, "peer"), "t1", DownloadState::InProgress);
    assert!(!pick.compare_with_transfers([&listed], 1_000));
    assert_eq!(states(&pick, ITEM), [UNSURE]);
}

#[test]
fn a_request_without_an_answer_queues_nothing_and_refuses_nothing() {
    let mut pick = page();
    let requests = sent_all(&mut pick);
    pick.answered(&requests[0], Err(None), 0);
    let bar = result(&pick, 0);
    assert_eq!(bar.heading, heading(HeadingKind::NotConfirmed, 0, 3));
    assert_eq!((bar.reasons[0].songs, &bar.reasons[0].title), (3, &None));
    assert_eq!((bar.retry, bar.transfers), (0, true));
}

#[test]
fn a_refused_request_says_why_once_for_all_songs() {
    let mut pick = page();
    let requests = sent_all(&mut pick);
    let offline = Failure::new(
        FailureCode::PeerOffline,
        Stage::Enqueue,
        RetryAdvice::OtherSource,
        "peer is offline",
    );
    pick.answered(&requests[0], Err(Some(offline)), 0);
    let bar = result(&pick, 0);
    assert_eq!(bar.heading, heading(HeadingKind::NothingQueued, 0, 3));
    let kind = ReasonKind::Problem(TransferProblem::SourceOffline);
    assert_eq!(
        (bar.reasons.len(), bar.reasons[0].kind, bar.reasons[0].songs),
        (1, kind, 3)
    );
    assert_eq!((bar.other_source, bar.transfers), (3, false));
}

#[test]
fn songs_that_already_run_are_not_counted_as_queued() {
    let running = EnqueueStatus::AlreadyRunning;
    let pick = answered(vec![running.clone(), EnqueueStatus::Enqueued, not_shared()]);
    assert_eq!(
        result(&pick, 0).heading,
        heading(HeadingKind::NeedsSource, 1, 1)
    );
    let pick = answered(vec![running.clone(), running.clone(), not_shared()]);
    assert_eq!(
        result(&pick, 0).heading,
        heading(HeadingKind::NeedsSource, 0, 1)
    );
    let mut pick = answered(vec![running.clone(), running, EnqueueStatus::Enqueued]);
    let done = pick.take_all_queued().unwrap();
    assert_eq!((done.queued, done.already_running), (1, 2));
}

#[test]
fn an_older_server_gets_general_words_and_never_a_wrong_reason() {
    let unknown = failed(FailureCode::EnqueueFailed, RetryAdvice::OtherSource);
    let queued = EnqueueStatus::Enqueued;
    let pick = answered(vec![queued.clone(), queued, unknown]);
    let kind = ReasonKind::Problem(TransferProblem::DownloadFailed);
    assert_eq!(result(&pick, 0).reasons, [reason(kind, "Song 3")]);
    assert_eq!(result(&pick, 0).other_source, 1);
}

#[test]
fn a_missing_song_is_ticked_in_one_source_only() {
    let mut pick = page();
    let extra = source(0.5, vec![song("third", "2"), song("third", "3")]);
    pick.search_found(SearchFor::Page, SOULSEEK, "in-soulseek", vec![extra], true);
    let requests = sent_all(&mut pick);
    let answer = lines(
        &requests[0],
        vec![EnqueueStatus::Enqueued, not_shared(), not_shared()],
    );
    pick.answered(&requests[0], Ok(answer), 0);
    pick.choose_other_source();
    let third = "slskd::third::Driftwood Codes";
    assert_eq!(
        (states(&pick, ITEM), states(&pick, third)),
        (vec![TICKED; 2], vec![EMPTY; 2])
    );
    pick.toggle_song(&song_key(&song("third", "3")));
    assert_eq!(states(&pick, ITEM), [TICKED, EMPTY]);
    assert_eq!(states(&pick, third), [EMPTY, TICKED]);
    assert_eq!(download(&pick).0, 2);
}

#[test]
fn leaving_the_choice_keeps_the_result_and_says_where_to_go_back_to() {
    let queued = EnqueueStatus::Enqueued;
    let mut pick = answered(vec![queued.clone(), queued, not_shared()]);
    let before = pick.view(0);
    pick.choose_other_source();
    pick.toggle_card(ITEM);
    assert_eq!(pick.leave_other_source(), Some(peer_song("3")));
    assert_eq!(pick.view(0), before);
}

#[test]
fn the_choice_can_be_left_while_the_song_is_sent() {
    let queued = EnqueueStatus::Enqueued;
    let mut pick = answered(vec![queued.clone(), queued.clone(), not_shared()]);
    pick.choose_other_source();
    let requests = pick.send_ticked(0, []);
    assert_eq!(pick.leave_other_source(), Some(peer_song("3")));
    let view = pick.view(0);
    assert!(view.sending && view.other_source.is_none());
    assert_eq!(download(&pick).0, 1, "the bar says that it is sent");
    pick.answered(&requests[0], Ok(lines(&requests[0], vec![queued])), 0);
    assert_eq!(pick.take_all_queued().map(|done| done.queued), Some(3));
}

#[test]
fn a_search_starts_when_only_some_of_the_missing_songs_are_found_elsewhere() {
    let files = |ids: &[&str]| ids.iter().map(|id| song("peer", id)).collect();
    let mut pick = Page::with_found("s", vec![source(1.0, files(&["1", "2", "3"]))]);
    let one = source(0.5, vec![on(ARCHIVE, song("item", "2"))]);
    pick.search_found(SearchFor::Page, ARCHIVE, "a", vec![one], true);
    pick.toggle_all(PEER);
    let requests = pick.send_ticked(0, []);
    let answer = lines(
        &requests[0],
        vec![EnqueueStatus::Enqueued, not_shared(), not_shared()],
    );
    pick.answered(&requests[0], Ok(answer), 0);
    assert!(pick.choose_other_source());
    assert_eq!(
        states(&pick, ITEM),
        [TICKED],
        "what is known can be sent now"
    );
    let query = pick
        .other_source_query(&DownloadQuery::new(vec![]))
        .unwrap();
    let wanted: Vec<_> = query.tracks.iter().map(|track| &*track.title).collect();
    assert_eq!(wanted, ["Song 3"]);
}

#[test]
fn sources_of_a_search_the_server_forgot_are_searched_for_again() {
    let mut pick = page();
    let requests = sent_all(&mut pick);
    let expired = Failure::new(
        FailureCode::ExpiredHandle,
        Stage::Input,
        RetryAdvice::NotRetryable,
        "Search expired",
    );
    pick.answered(&requests[0], Err(Some(expired.clone())), 0);
    pick.toggle_all(ITEM);
    let requests = pick.send_ticked(0, []);
    pick.answered(&requests[0], Err(Some(expired)), 0);
    assert_eq!(result(&pick, 0).other_source, 3);
    assert!(pick.choose_other_source(), "none of them can be sent");

    let same = source(0.9, ["1", "2", "3"].map(|id| song("peer", id)).to_vec());
    pick.search_started(SearchFor::OtherSource, [SOULSEEK]);
    pick.search_found(SearchFor::OtherSource, SOULSEEK, "anew", vec![same], true);
    assert_eq!(states(&pick, PEER), [TICKED; 3]);
    let requests = pick.send_ticked(0, []);
    assert_eq!(
        (&*requests[0].search_id, requests[0].items.len()),
        ("anew", 3)
    );
    let answer = lines(&requests[0], vec![EnqueueStatus::Enqueued; 3]);
    pick.answered(&requests[0], Ok(answer), 0);
    assert_eq!(pick.take_all_queued().map(|done| done.queued), Some(3));
}

#[test]
fn a_song_no_source_has_is_searched_for_on_its_own() {
    let mut pick = Page::with_found("s", vec![source(1.0, vec![song("p", "1"), song("p", "2")])]);
    pick.toggle_all("slskd::p::Driftwood Codes");
    let requests = pick.send_ticked(0, []);
    let answer = lines(&requests[0], vec![EnqueueStatus::Enqueued, not_shared()]);
    pick.answered(&requests[0], Ok(answer), 0);
    assert!(pick.choose_other_source());

    let query = pick
        .other_source_query(&DownloadQuery::new(vec![]))
        .unwrap();
    let wanted: Vec<_> = query
        .tracks
        .iter()
        .map(|t| (&*t.title, t.duration.as_deref()))
        .collect();
    assert_eq!(wanted, [("Song 2", Some("3:20"))]);
    let direct = DownloadQuery::direct("static harbor", DirectSearchScope::Folders);
    let query = pick.other_source_query(&direct).unwrap().direct.unwrap();
    assert_eq!(
        (&*query.query, query.scope),
        ("Static Harbor Song 2", DirectSearchScope::Files)
    );

    pick.search_started(SearchFor::OtherSource, [ARCHIVE]);
    let view = pick.view(0);
    assert!(view.searching && !view.nothing_found);
    pick.search_found(SearchFor::OtherSource, ARCHIVE, "again", vec![], true);
    let view = pick.view(0);
    assert!(view.nothing_found);
    assert_eq!(view.other_source.unwrap().others_queued, 1);

    let found = source(0.4, vec![on(ARCHIVE, song("item", "2"))]);
    pick.search_started(SearchFor::OtherSource, [ARCHIVE]);
    pick.search_found(SearchFor::OtherSource, ARCHIVE, "again", vec![found], true);
    let requests = pick.send_ticked(0, []);
    assert_eq!(
        (&*requests[0].search_id, requests[0].items.len()),
        ("again", 1)
    );
}

#[test]
fn nothing_is_sent_without_a_music_folder() {
    let mut pick = page();
    pick.toggle_all(PEER);
    pick.set_folder_missing(true);
    assert_eq!(pick.send_ticked(0, []), []);
    assert!(matches!(
        pick.view(0).bar,
        PickBar::Choose {
            folder_missing: true,
            songs: 3,
            ..
        }
    ));
}

#[test]
fn a_song_sent_alone_has_the_same_reasons() {
    let item = song("peer", "2");
    let said = |status| {
        let line = QueuedDownload {
            id: item.id.clone(),
            source: item.source.clone(),
            item: item.id.clone(),
            size: 0,
            status,
        };
        answer_for_song(&item, Ok(&[line])).1
    };
    assert_eq!(said(EnqueueStatus::Enqueued), None);
    assert_eq!(said(EnqueueStatus::AlreadyRunning), None);
    assert_eq!(said(busy()), Some(reason(ReasonKind::Busy, "Song 2")));
    let unsure = Some(reason(ReasonKind::MayBeOnItsWay, "Song 2"));
    assert_eq!(answer_for_song(&item, Ok(&[])).1, unsure);
    assert_eq!(answer_for_song(&item, Err(None)).1, unsure);
}

#[test]
fn the_error_of_a_request_is_read_from_what_the_server_sent() {
    let sent = Failure::new(
        FailureCode::ImporterBroken,
        Stage::Import,
        RetryAdvice::NeedsUser,
        "beets cannot start",
    );
    let details = serde_json::to_value(&sent).unwrap();
    assert_eq!(request_failure(409, Some(&details)), Some(sent));
    let code = |status| request_failure(status, None).map(|failure| failure.code);
    assert_eq!(code(429), Some(FailureCode::RateLimited));
    assert_eq!(code(400), Some(FailureCode::EnqueueFailed));
    assert_eq!(code(504), None, "it may have been carried out");
}

#[test]
fn the_quality_line_reads_the_files_facts() {
    let label = |set: &dyn Fn(&mut DownloadableItem)| {
        let mut item = song("peer", "1");
        set(&mut item);
        facts::quality(&source(1.0, vec![item]))
    };
    let mp3 = |item: &mut DownloadableItem| item.facts.extension = Some("mp3".into());
    assert_eq!(label(&|_| {}), "FLAC");
    assert_eq!(
        label(&|item| {
            item.facts.bit_depth = Some(16);
            item.facts.sample_rate_hz = Some(44_100);
        }),
        "FLAC 16/44.1"
    );
    assert_eq!(
        label(&|item| item.facts.sample_rate_hz = Some(48_000)),
        "FLAC 48"
    );
    assert_eq!(label(&mp3), "MP3");
    assert_eq!(
        label(&|item| {
            mp3(item);
            item.facts.bitrate_kbps = Some(320);
        }),
        "MP3 320"
    );
    assert_eq!(
        label(&|item| {
            item.facts.extension = Some("opus".into());
            let facts = &mut item.facts.backend_facts;
            facts.insert("estimated_kbps".into(), 130.into());
        }),
        "OPUS ~130"
    );
    assert_eq!(
        label(&|item| {
            item.facts.extension = None;
            item.quality = "unknown".into();
        }),
        ""
    );
}

#[test]
fn sources_that_only_have_lossy_files_come_last_under_their_own_name() {
    let mut pick = page();
    let lossy = source(1.0, vec![on(YOUTUBE, song("channel", "1"))]);
    pick.search_started(SearchFor::Page, [YOUTUBE]);
    pick.search_found(SearchFor::Page, YOUTUBE, "in-youtube", vec![lossy], true);
    let view = pick.view(0);
    let starts: Vec<(&str, bool)> = (view.cards.iter())
        .map(|card| (&*card.service.name, card.starts_lossy))
        .collect();
    assert_eq!(
        starts,
        [
            ("Soulseek", false),
            ("Internet Archive", false),
            ("YouTube Music", true)
        ]
    );
}

#[test]
fn a_file_shows_its_own_name_and_its_disc() {
    let name = |id: &str| facts::file_name(&song("peer", id));
    assert_eq!(
        name(r"music\Album\03 - Song.flac").as_deref(),
        Some("03 - Song.flac")
    );
    assert_eq!(
        name("Album/CD1/03 - Song.flac").as_deref(),
        Some("CD1/03 - Song.flac")
    );
    assert_eq!(
        name("Album/Discography/03.flac").as_deref(),
        Some("03.flac")
    );
}
