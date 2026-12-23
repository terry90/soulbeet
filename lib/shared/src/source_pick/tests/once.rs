//! Whatever the listener does, in whatever order, a song the server took is never sent again.

use std::collections::BTreeSet;

use super::*;

/// The server, which knows what it took also when its answer is lost.
#[derive(Default)]
struct Server {
    /// The titles of the songs it took.
    taken: BTreeSet<String>,
    rows: Vec<DownloadProgress>,
    states: HashMap<(String, String), SentFileState>,
}

impl Server {
    fn gets(&mut self, request: &SendRequest, statuses: &[EnqueueStatus]) -> Vec<QueuedDownload> {
        for (item, status) in request.items.iter().zip(statuses) {
            assert!(
                !self.taken.contains(&item.title),
                "{} is sent again, from {}",
                item.title,
                item.backend
            );
            let id = format!("t{}", self.rows.len());
            let state = match status {
                EnqueueStatus::Failed(failure) => {
                    self.rows.push(
                        row(item, &item.id, DownloadState::Queued).failed_with(failure.clone()),
                    );
                    SentFileState::Refused(failure.clone())
                }
                _ => {
                    self.taken.insert(item.title.clone());
                    self.rows.push(row(item, &id, DownloadState::InProgress));
                    SentFileState::Queued
                }
            };
            self.states
                .insert((item.source.clone(), item.id.clone()), state);
        }
        lines(request, statuses.to_vec())
    }

    /// One of the songs it took does not come after all.
    fn fails(&mut self, title: &str) {
        let failure = Failure::new(
            FailureCode::PeerOffline,
            Stage::Transfer,
            RetryAdvice::OtherSource,
            "peer is offline",
        );
        self.taken.remove(title);
        let id = title.trim_start_matches("Song ");
        for row in self.rows.iter_mut().filter(|row| row.item == id) {
            *row = row.clone().failed_with(failure.clone());
        }
        for ((_, item), state) in &mut self.states {
            if item == id {
                *state = SentFileState::Refused(failure.clone());
            }
        }
    }

    /// Everything it took is downloaded, so its list is empty.
    fn finishes(&mut self) {
        self.rows.clear();
    }

    fn says_of(&self, asked: &Unanswered) -> Vec<SentFileState> {
        let state = |file: &SentFile| {
            let key = (file.source.clone(), file.item.clone());
            self.states.get(&key).cloned()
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
fn accepted_in_any_order_of_what_a_listener_can_do_on_any_page() {
    for seed in 0..1_500 {
        let mut dice = Dice(seed);
        let mut server = Server::default();
        let first = page();
        let mut pages = vec![first.beside(page()), first.beside(page()), first];
        let mut on_the_way: Vec<SendRequest> = Vec::new();
        let mut asked: Vec<Unanswered> = Vec::new();
        for step in 0..80 {
            let now_ms = step * 3_000;
            let at = dice.roll(pages.len());
            let pick = &mut pages[at];
            let cards = pick.view(now_ms).cards;
            match dice.roll(17) {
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
                10 => server.finishes(),
                11 => asked.extend(pick.ask(now_ms)),
                // Closed, and opened again or for something else.
                12 if !pick.view(now_ms).sending => {
                    *pick = pick.beside(page());
                    pick.check(now_ms);
                }
                13 => pick.transfers_changed(now_ms),
                14 => {
                    let taken: Vec<String> = server.taken.iter().cloned().collect();
                    if !taken.is_empty() {
                        server.fails(&taken[dice.roll(taken.len())]);
                    }
                }
                _ if !asked.is_empty() => {
                    let asked = asked.remove(0);
                    pick.told(&asked, &server.says_of(&asked), now_ms);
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
        knows_the_truth(&mut pages, &mut server, on_the_way);
    }
}

/// Once every answer is there, no page shows anything the server would not say.
fn knows_the_truth(pages: &mut Vec<Page>, server: &mut Server, on_the_way: Vec<SendRequest>) {
    const LATER: i64 = 1_000_000;
    let mut new = pages[0].beside(page());
    for request in on_the_way {
        let answer = server.gets(
            &request,
            &vec![EnqueueStatus::Enqueued; request.items.len()],
        );
        new.answered(&request, Ok(answer), LATER);
    }
    new.check(LATER);
    for asked in new.ask(LATER) {
        new.told(&asked, &server.says_of(&asked), LATER);
    }
    let is_taken = |song: &PickSong| server.taken.contains(&song.title);
    for song in new.view(LATER).cards.iter().flat_map(|card| &card.songs) {
        let state = if is_taken(song) { QUEUED } else { EMPTY };
        assert_eq!(song.state, state, "{}", song.title);
    }
    for page in pages {
        page.leave_other_source();
        for song in page.view(LATER).cards.iter().flat_map(|card| &card.songs) {
            assert_eq!(song.state == QUEUED, is_taken(song), "{song:?}");
        }
        assert!(page.has_open_songs() || page.retry(LATER, []).is_empty());
    }
}
