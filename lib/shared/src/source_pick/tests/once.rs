//! Whatever the listener does, in whatever order, a song the server took is never sent again.

use super::*;
use crate::download::{IndexState, SkipKind};

type Becomes = fn(DownloadProgress) -> DownloadProgress;

/// What can become of a file the server took, and whether its song comes or is there.
const BECOMES: [(Becomes, bool); 12] = [
    (|row| row.with_state(DownloadState::Importing), true),
    (|row| row.with_state(DownloadState::Imported), true),
    // Navidrome does not list it in time.
    (
        |row| DownloadProgress {
            index: Some(IndexState::Failed(not_added())),
            ..row.with_state(DownloadState::Imported)
        },
        true,
    ),
    (|row| skipped(row, SkipKind::AlreadyInLibrary), true),
    // The files are kept, so the listener can still add them.
    (
        |row| DownloadProgress {
            retryable: true,
            ..skipped(row, SkipKind::NoMatch { candidates: None })
        },
        true,
    ),
    (
        |row| DownloadProgress {
            retryable: true,
            ..row.failed_with(not_added())
        },
        true,
    ),
    (|row| skipped(row, SkipKind::NothingToImport), false),
    (
        |row| skipped(row, SkipKind::NoMatch { candidates: None }),
        false,
    ),
    (|row| row.failed_with(not_added()), false),
    (|row| row.failed_with(offline()), false),
    (
        |row| row.with_state(DownloadState::Failed("Per-track timeout".into())),
        false,
    ),
    (|row| row.with_state(DownloadState::Cancelled), false),
];

fn is_moving(row: &DownloadProgress) -> bool {
    row.in_flight() || row.retryable
}

fn skipped(row: DownloadProgress, skip: SkipKind) -> DownloadProgress {
    DownloadProgress {
        skip: Some(skip),
        ..row.with_state(DownloadState::ImportSkipped)
    }
}

fn not_added() -> Failure {
    Failure::new(
        FailureCode::ImportBeetsFailed,
        Stage::Import,
        RetryAdvice::SameSourceLater,
        "beets failed",
    )
}

fn offline() -> Failure {
    Failure::new(
        FailureCode::PeerOffline,
        Stage::Transfer,
        RetryAdvice::OtherSource,
        "peer is offline",
    )
}

/// A file the server was asked for.
struct Slot {
    title: String,
    row: DownloadProgress,
    /// Its song comes or is there.
    comes: bool,
}

/// The server, which knows what it took also when its answer is lost.
#[derive(Default)]
struct Server {
    /// The newest of a file only.
    slots: Vec<Slot>,
    /// What Transfers lists.
    rows: Vec<DownloadProgress>,
    transfers: usize,
}

impl Server {
    fn comes(&self, title: &str) -> bool {
        (self.slots.iter()).any(|slot| slot.comes && slot.title == title)
    }

    fn gets(&mut self, request: &SendRequest, statuses: &[EnqueueStatus]) -> Vec<QueuedDownload> {
        for (item, status) in request.items.iter().zip(statuses) {
            assert!(
                !self.comes(&item.title),
                "{} is sent again, from {}",
                item.title,
                item.backend
            );
            let row = match status {
                EnqueueStatus::Failed(failure) => {
                    row(item, &item.id, DownloadState::Queued).failed_with(failure.clone())
                }
                _ => row(item, &self.new_transfer(), DownloadState::InProgress),
            };
            let is_other =
                |known: &DownloadProgress| (&known.source, &known.item) != (&item.source, &item.id);
            self.slots.retain(|slot| is_other(&slot.row));
            self.rows.retain(is_other);
            self.rows.push(row.clone());
            self.slots.push(Slot {
                title: item.title.clone(),
                row,
                comes: !matches!(status, EnqueueStatus::Failed(_)),
            });
        }
        lines(request, statuses.to_vec())
    }

    fn new_transfer(&mut self) -> String {
        self.transfers += 1;
        format!("t{}", self.transfers)
    }

    fn changes(&mut self, at: usize, row: DownloadProgress, comes: bool) {
        for listed in &mut self.rows {
            if (&listed.source, &listed.item) == (&row.source, &row.item) {
                listed.clone_from(&row);
            }
        }
        (self.slots[at].row, self.slots[at].comes) = (row, comes);
    }

    /// One of the songs that are on their way goes on or ends, also one whose files are kept.
    fn goes_on(&mut self, dice: &mut Dice) {
        let moving: Vec<usize> = (0..self.slots.len())
            .filter(|&at| is_moving(&self.slots[at].row))
            .collect();
        if !moving.is_empty() {
            let at = moving[dice.roll(moving.len())];
            let (becomes, comes) = BECOMES[dice.roll(BECOMES.len())];
            let row = DownloadProgress {
                retryable: false,
                index: None,
                ..self.slots[at].row.clone().without_failure()
            };
            self.changes(at, becomes(row), comes);
        }
    }

    /// Another device of the listener sends a file again that did not come.
    fn is_asked_elsewhere(&mut self, dice: &mut Dice, on_the_way: &[SendRequest]) {
        let is_free = |slot: &Slot| {
            let is_it = |item: &DownloadableItem| item.title == slot.title;
            !self.comes(&slot.title)
                && !(on_the_way.iter()).any(|request| request.items.iter().any(is_it))
                && self.rows.contains(&slot.row)
        };
        let over: Vec<usize> = (0..self.slots.len())
            .filter(|&at| is_free(&self.slots[at]))
            .collect();
        if !over.is_empty() {
            let at = over[dice.roll(over.len())];
            let id = self.new_transfer();
            let row = DownloadProgress {
                id,
                ..(self.slots[at].row.clone().without_failure())
                    .with_state(DownloadState::InProgress)
            };
            self.changes(at, row, true);
        }
    }

    /// The listener clears what is over.
    fn clears(&mut self) {
        self.rows.retain(is_moving);
    }

    /// Everything it took is downloaded, and its list is empty.
    fn finishes(&mut self) {
        self.rows.clear();
    }

    fn says_of(&self, asked: &Unanswered) -> Vec<SentFileState> {
        let state = |file: &SentFile| {
            let slot = (self.slots.iter())
                .find(|slot| (&slot.row.source, &slot.row.item) == (&file.source, &file.item))?;
            let failure = || slot.row.failure.clone().unwrap_or_else(offline);
            Some(match slot.comes {
                true => SentFileState::Queued,
                false => SentFileState::Refused(failure()),
            })
        };
        (asked.files.iter())
            .map(|file| state(file).unwrap_or(SentFileState::Unknown))
            .collect()
    }
}

/// Presses every button there is, also those a client would not show.
fn presses_everything(pick: &mut Page, server: &mut Server, now_ms: i64) {
    for page in 0..2 {
        let requests = pick.retry(now_ms, &server.rows);
        answer_all(pick, server, requests, now_ms);
        for card in pick.view(now_ms).cards {
            let boxes = |song: &&PickSong| matches!(song.state, SongState::Box { .. });
            for song in card.songs.iter().filter(boxes) {
                pick.toggle_song(&song.key);
            }
            let requests = pick.send_ticked(now_ms, &server.rows);
            answer_all(pick, server, requests, now_ms);
            pick.toggle_all(&card.key);
            let requests = pick.send_ticked(now_ms, &server.rows);
            answer_all(pick, server, requests, now_ms);
        }
        if page == 0 {
            pick.choose_other_source();
        }
    }
    pick.leave_other_source();
}

fn answer_all(pick: &mut Page, server: &mut Server, requests: Vec<SendRequest>, now_ms: i64) {
    for request in requests {
        let statuses = vec![EnqueueStatus::Enqueued; request.items.len()];
        let answer = server.gets(&request, &statuses);
        pick.answered(&request, Ok(answer), now_ms);
    }
}

/// The three songs sent from the first card, of which the last one is answered with `status`.
fn first_try(server: &mut Server, status: EnqueueStatus) -> Page {
    let queued = || EnqueueStatus::Enqueued;
    let mut pick = page();
    let requests = sent_all(&mut pick);
    let answer = server.gets(&requests[0], &[queued(), queued(), status]);
    pick.answered(&requests[0], Ok(answer), 0);
    pick
}

#[test]
fn accepted_from_the_first_card() {
    let mut server = Server::default();
    let mut pick = first_try(&mut server, EnqueueStatus::Enqueued);
    presses_everything(&mut pick, &mut server, 0);
}

#[test]
fn accepted_from_the_second_card_after_the_first_refused() {
    for refused in [not_shared(), busy()] {
        let mut server = Server::default();
        let mut pick = first_try(&mut server, refused);
        pick.toggle_song(&item_song("3"));
        let requests = pick.send_ticked(0, &server.rows);
        answer_all(&mut pick, &mut server, requests, 0);
        presses_everything(&mut pick, &mut server, 0);
    }
}

#[test]
fn accepted_from_another_source() {
    let mut server = Server::default();
    let mut pick = first_try(&mut server, not_shared());
    pick.choose_other_source();
    let requests = pick.send_ticked(0, &server.rows);
    answer_all(&mut pick, &mut server, requests, 0);
    presses_everything(&mut pick, &mut server, 0);
}

#[test]
fn accepted_with_retry() {
    let mut server = Server::default();
    let mut pick = first_try(&mut server, busy());
    let requests = pick.retry(0, &server.rows);
    answer_all(&mut pick, &mut server, requests, 0);
    presses_everything(&mut pick, &mut server, 0);
}

#[test]
fn accepted_without_an_answer_and_finished_while_the_phone_slept() {
    let mut server = Server::default();
    let mut pick = page();
    let requests = sent_all(&mut pick);
    server.gets(&requests[0], &vec![EnqueueStatus::Enqueued; 3]);
    pick.answered(&requests[0], Err(None), 0);
    server.finishes();
    let later = 3_600_000;
    pick.compare_with_transfers(&server.rows, later);
    presses_everything(&mut pick, &mut server, later);
    for asked in pick.ask(later) {
        pick.told(&asked, &server.says_of(&asked), later);
    }
    assert_eq!(states(&pick, PEER), [QUEUED; 3]);
    presses_everything(&mut pick, &mut server, later);
}

/// Numbers without a pattern, the same in every run.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 = (self.0)
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        usize::try_from(self.0 >> 33).unwrap() % sides
    }
}

/// What a request with an uncertain way home may come back with.
fn answers(
    dice: &mut Dice,
    server: &mut Server,
    request: &SendRequest,
) -> Result<Vec<QueuedDownload>, Option<Failure>> {
    let statuses: Vec<EnqueueStatus> = (request.items.iter())
        .map(|_| match dice.roll(4) {
            0 => not_shared(),
            1 => busy(),
            _ => EnqueueStatus::Enqueued,
        })
        .collect();
    match dice.roll(4) {
        // The request is lost on its way, or the answer is.
        0 => Err(None),
        1 => {
            server.gets(request, &statuses);
            Err(None)
        }
        _ => Ok(server.gets(request, &statuses)),
    }
}

#[test]
fn whatever_happens_in_whatever_order_every_page_tells_the_truth() {
    for seed in 0..3_000 {
        let mut dice = Dice(seed);
        let mut server = Server::default();
        let first = page();
        let mut pages = vec![first.beside(page()), first.beside(page()), first];
        let mut on_the_way: Vec<SendRequest> = Vec::new();
        let mut asked: Vec<(Unanswered, Vec<SentFileState>)> = Vec::new();
        for step in 0..80 {
            let now_ms = step * 3_000;
            let at = dice.roll(pages.len());
            let pick = &mut pages[at];
            let cards = pick.view(now_ms).cards;
            match dice.roll(21) {
                0..=2 if !cards.is_empty() => {
                    let card = &cards[dice.roll(cards.len())];
                    pick.toggle_song(&card.songs[dice.roll(card.songs.len())].key);
                }
                3 if !cards.is_empty() => pick.toggle_all(&cards[dice.roll(cards.len())].key),
                4 | 5 => on_the_way.extend(pick.send_ticked(now_ms, &server.rows)),
                6 => on_the_way.extend(pick.retry(now_ms, &server.rows)),
                7 => _ = pick.choose_other_source(),
                8 => _ = pick.leave_other_source(),
                9 => _ = pick.compare_with_transfers(&server.rows, now_ms),
                // It takes the listener longer than an answer of the server.
                10 if asked.is_empty() => {
                    pick.compare_with_transfers(&server.rows, now_ms);
                    server.clears();
                }
                // What the server said may be old when it is heard.
                11 => asked.extend((pick.ask(now_ms).into_iter()).map(|asked| {
                    let says = server.says_of(&asked);
                    (asked, says)
                })),
                // Closed, and opened again or for something else.
                12 if !pick.view(now_ms).sending => {
                    *pick = pick.beside(page());
                    pick.check(now_ms);
                }
                13 => pick.transfers_changed(now_ms),
                14..=16 => server.goes_on(&mut dice),
                17 => server.is_asked_elsewhere(&mut dice, &on_the_way),
                _ if !asked.is_empty() => {
                    let (asked, says) = asked.remove(0);
                    pick.told(&asked, &says, now_ms);
                }
                _ => {}
            }
            if !on_the_way.is_empty() && dice.roll(2) == 0 {
                let request = on_the_way.remove(0);
                let answer = answers(&mut dice, &mut server, &request);
                pick.answered(&request, answer, now_ms);
            }
            if pick.take_all_queued().is_some() {
                assert!(!pick.has_open_songs());
            }
        }
        for request in on_the_way {
            let answer = answers(&mut dice, &mut server, &request);
            pages[0].answered(&request, answer, 240_000);
        }
        for _ in 0..20 {
            server.goes_on(&mut dice);
        }
        knows_the_truth(seed, &mut pages, &server);
    }
}

/// Once everything is over, every page says what the server says, and goes on saying it.
fn knows_the_truth(seed: u64, pages: &mut Vec<Page>, server: &Server) {
    const LATER: i64 = 1_000_000;
    pages.push(pages[0].beside(page()));
    for page in &mut *pages {
        page.leave_other_source();
    }
    let shown = |pages: &[Page]| -> Vec<Vec<PickSong>> {
        let songs = |page: &Page| {
            let cards = page.view(LATER).cards;
            cards.into_iter().flat_map(|card| card.songs).collect()
        };
        pages.iter().map(songs).collect()
    };
    let mut settled: Option<Vec<Vec<PickSong>>> = None;
    for round in 0..4 {
        let now_ms = LATER + round * 60_000;
        pages[0].check(now_ms);
        let stays = |pages: &[Page], when: &str| {
            if let Some(settled) = &settled {
                assert_eq!(&shown(pages), settled, "seed {seed}, round {round}: {when}");
            }
        };
        stays(pages, "a page is opened");
        for asked in pages[0].ask(now_ms) {
            pages[0].told(&asked, &server.says_of(&asked), now_ms);
            stays(pages, "the server says what it knows");
        }
        pages[0].compare_with_transfers(&server.rows, now_ms);
        stays(pages, "Transfers is read");
        settled = Some(shown(pages));
    }
    let shown = settled.unwrap();
    let (new, kept) = shown.split_last().unwrap();
    for song in new {
        let state = if server.comes(&song.title) {
            QUEUED
        } else {
            EMPTY
        };
        assert_eq!(song.state, state, "seed {seed}: {}", song.title);
    }
    for (page, songs) in pages.iter_mut().zip(kept) {
        for song in songs {
            let is_offered = match song.state {
                SongState::Box { .. } => true,
                SongState::Answered(answer) => !answer.is_spoken_for(),
                SongState::Sending => false,
            };
            assert_ne!(
                is_offered,
                server.comes(&song.title),
                "seed {seed}: {song:?}"
            );
        }
        assert!(page.has_open_songs() || page.retry(LATER, []).is_empty());
    }
}
