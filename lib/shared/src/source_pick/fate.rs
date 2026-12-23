//! What became of the songs the server gave no answer for. Transfers may show them, and the
//! server is asked. Only its word makes one "not sent": Transfers lists nothing that is over, so
//! a song missing there may have been downloaded meanwhile.

use std::collections::{HashMap, HashSet};

use super::answer::{Doubt, Help, Refusal, RefusalReason, SongAnswer};
use super::same::Identity;
use super::{Sent, SourcePick, Try};
use crate::download::{DownloadProgress, SentFile, SentFileState, MAX_SENT_FILES};
use crate::failure::Failure;
use crate::transfers::song_name;

/// How long a request without an answer may still reach the server, before it is asked what
/// became of its files. The pause doubles while the server cannot be reached.
const ASK_AFTER_MS: i64 = 10_000;
const ASK_AT_LEAST_EACH_MS: i64 = 60_000;
/// An older server never says what became of them, and Transfers has long shown what it will.
const GIVE_UP_AFTER_MS: i64 = 600_000;

const NEVER_ARRIVED: SongAnswer = SongAnswer::Refused(Refusal {
    reason: RefusalReason::NeverArrived,
    help: Help::Retry,
    retry_after_seconds: None,
});

/// Files of one request that the server is asked about, as its answer never came.
#[derive(Debug, Clone, PartialEq)]
pub struct Unanswered {
    pub search_id: String,
    pub files: Vec<SentFile>,
    songs: Vec<AskedFor>,
}

/// One of the sent songs, and which of its answers the question is about.
#[derive(Debug, Clone, Copy, PartialEq)]
struct AskedFor {
    song: usize,
    tries: usize,
    answered_at_ms: i64,
}

/// Songs one page sent that are on their way or may be, for the other pages.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OnTheirWay {
    songs: Vec<Sent>,
    listed_before: HashSet<String>,
}

impl OnTheirWay {
    pub fn is_empty(&self) -> bool {
        self.songs.is_empty()
    }
}

impl Sent {
    fn is_unanswered(&self) -> bool {
        !self.pending && self.answer() == Some(SongAnswer::Unconfirmed(Doubt::NoAnswer))
    }

    /// The listener was never told by the server itself, so Transfers may know better.
    fn is_unsure(&self) -> bool {
        let is_refused = matches!(self.answer(), Some(SongAnswer::Refused(_)));
        self.is_unanswered() || !self.pending && self.last().learnt && is_refused
    }

    /// When the server is asked for it next.
    fn ask_at_ms(&self) -> Option<i64> {
        self.last().ask_at_ms.filter(|_| !self.pending)
    }

    /// Whether anybody may still say something new of it on their own.
    fn waits(&self, now_ms: i64) -> bool {
        let is_recent = now_ms - self.last().answered_at_ms < GIVE_UP_AFTER_MS;
        self.ask_at_ms().is_some() || self.is_unsure() && is_recent
    }

    fn is_the_song_of(&self, other: &Self) -> bool {
        (other.tries.iter()).any(|theirs| {
            self.tries.iter().any(|tried| tried.key == theirs.key)
                || self.is_surely(&theirs.identity)
        })
    }
}

impl Try {
    pub(super) fn is_answered(&mut self, answer: SongAnswer, now_ms: i64) {
        (self.answer, self.answered_at_ms) = (Some(answer), now_ms);
        (self.learnt, self.heard) = (false, false);
        let is_lost = answer == SongAnswer::Unconfirmed(Doubt::NoAnswer);
        self.ask_at_ms = is_lost.then_some(now_ms + ASK_AFTER_MS);
        self.asked_since_ms = now_ms;
    }

    fn is_file_of(&self, row: &DownloadProgress) -> bool {
        self.item.id == row.item && self.item.source == row.source
    }
}

impl SourcePick {
    /// Whether the page changes on its own: a source is waited for, or news of a song.
    pub fn waits(&self, now_ms: i64) -> bool {
        self.counts_down(now_ms) || self.sent.iter().any(|song| song.waits(now_ms))
    }

    /// Whether Transfers may tell what became of a song.
    pub fn is_unsure(&self) -> bool {
        self.sent.iter().any(Sent::is_unsure)
    }

    /// Whether a source is waited for.
    pub fn counts_down(&self, now_ms: i64) -> bool {
        self.sent.iter().any(|song| song.wait(now_ms).is_some())
    }

    /// Takes over what `rows`, the transfers, say of songs nobody is sure of. Says whether
    /// anything changed.
    pub fn compare_with_transfers<'a>(
        &mut self,
        rows: impl IntoIterator<Item = &'a DownloadProgress>,
        now_ms: i64,
    ) -> bool {
        let news = self.news_in(rows);
        for (at, answer) in &news {
            self.learn(*at, *answer, now_ms);
        }
        self.let_go_of_the_queued();
        !news.is_empty()
    }

    /// Whether `compare_with_transfers` would change anything.
    pub fn has_news_in<'a>(&self, rows: impl IntoIterator<Item = &'a DownloadProgress>) -> bool {
        !self.news_in(rows).is_empty()
    }

    fn news_in<'a>(
        &self,
        rows: impl IntoIterator<Item = &'a DownloadProgress>,
    ) -> Vec<(usize, SongAnswer)> {
        if !self.is_unsure() {
            return Vec::new();
        }
        // Each row is read once, as Transfers can be long and each of its names has to be taken
        // apart. The first that did not fail decides, else the last one.
        let mut answers: HashMap<usize, Option<Failure>> = HashMap::new();
        for row in rows {
            if let Some(song) = self.song_of(row) {
                let failure = row.never_came();
                (answers.entry(song))
                    .and_modify(|known| {
                        if known.is_some() {
                            known.clone_from(&failure);
                        }
                    })
                    .or_insert(failure);
            }
        }
        let mut news: Vec<(usize, SongAnswer)> = (answers.into_iter())
            .map(|(song, failure)| {
                let refusal = failure.as_ref().map(SongAnswer::of_refusal);
                (song, refusal.unwrap_or(SongAnswer::Queued))
            })
            .filter(|(song, answer)| self.sent[*song].answer() != Some(*answer))
            .collect();
        news.sort_by_key(|(song, _)| *song);
        news
    }

    fn learn(&mut self, song: usize, answer: SongAnswer, now_ms: i64) {
        if let Some(last) = self.sent[song].tries.last_mut() {
            (last.answer, last.answered_at_ms, last.learnt) = (Some(answer), now_ms, true);
            last.ask_at_ms = None;
        }
    }

    /// The song nobody is sure of that a transfer stands for.
    fn song_of(&self, row: &DownloadProgress) -> Option<usize> {
        let is_new = !self.listed_before.contains(&row.id);
        let unsure = |at: &usize| self.sent[*at].is_unsure();
        let mut all = 0..self.sent.len();
        if let Some(at) = (all.clone())
            .filter(unsure)
            .find(|&at| self.sent[at].last().is_file_of(row))
        {
            return (is_new || row.in_flight()).then_some(at);
        }
        if !is_new || (self.sent.iter()).any(|sent| sent.tries.iter().any(|t| t.is_file_of(row))) {
            return None;
        }
        // The server may have gone on to another source, whose file has another name.
        let (artist, title) = song_name(row, true);
        let named = Identity::named(&artist, &title);
        let is_named = |at: usize| self.sent[at].tries[0].identity.has_names_of(&named);
        let only = all.find(|&at| is_named(at))?;
        (!all.any(is_named)).then_some(only).filter(unsure)
    }

    /// When the server has to be asked, if it has to.
    pub fn asks_at_ms(&self) -> Option<i64> {
        self.sent.iter().filter_map(Sent::ask_at_ms).min()
    }

    /// The page is opened again, or searched for again. A song that failed meanwhile gets its box
    /// back, which only the server can say.
    pub fn check_again(&mut self, now_ms: i64) {
        for song in &mut self.sent {
            if !song.pending && song.is_spoken_for() {
                if let Some(last) = song.tries.last_mut() {
                    (last.ask_at_ms, last.asked_since_ms) = (Some(now_ms), now_ms);
                }
            }
        }
    }

    /// The files to ask the server about now.
    pub fn ask(&mut self, now_ms: i64) -> Vec<Unanswered> {
        let mut asked: Vec<Unanswered> = Vec::new();
        for (at, song) in self.sent.iter_mut().enumerate() {
            if song.ask_at_ms().is_none_or(|due| due > now_ms) {
                continue;
            }
            let (is_unanswered, tries) = (song.is_unanswered(), song.tries.len());
            let Some(last) = song.tries.last_mut() else {
                continue;
            };
            let waited = now_ms - last.asked_since_ms;
            let goes_on = is_unanswered && (last.heard || waited < GIVE_UP_AFTER_MS);
            let next = now_ms + waited.clamp(ASK_AFTER_MS, ASK_AT_LEAST_EACH_MS);
            last.ask_at_ms = goes_on.then_some(next);
            let file = SentFile {
                source: last.item.source.clone(),
                item: last.item.id.clone(),
            };
            let song = AskedFor {
                song: at,
                tries,
                answered_at_ms: last.answered_at_ms,
            };
            let has_room = |known: &&mut Unanswered| {
                known.search_id == last.search_id && known.files.len() < MAX_SENT_FILES
            };
            match asked.iter_mut().find(has_room) {
                Some(known) => {
                    known.files.push(file);
                    known.songs.push(song);
                }
                None => asked.push(Unanswered {
                    search_id: last.search_id.clone(),
                    files: vec![file],
                    songs: vec![song],
                }),
            }
        }
        asked
    }

    /// What the server knows of each file it was asked about. Says whether anything changed.
    pub fn told(&mut self, asked: &Unanswered, states: &[SentFileState], now_ms: i64) -> bool {
        let mut changed = false;
        for (about, state) in asked.songs.iter().zip(states) {
            let sent = &mut self.sent[about.song];
            // It may have been sent anew since, or found in Transfers.
            let is_it = !sent.pending
                && sent.tries.len() == about.tries
                && sent.last().answered_at_ms == about.answered_at_ms;
            if !is_it {
                continue;
            }
            if let Some(last) = sent.tries.last_mut() {
                last.heard = true;
            }
            let was_accepted = sent.is_accepted();
            let answer = match state {
                SentFileState::Refused(failure) => SongAnswer::of_refusal(failure),
                // What the server took is on its way until it says that it failed.
                _ if was_accepted => continue,
                SentFileState::Undecided => continue,
                SentFileState::Unknown => NEVER_ARRIVED,
                SentFileState::Queued => SongAnswer::Queued,
                SentFileState::AlreadyRunning => SongAnswer::AlreadyRunning,
                SentFileState::AlreadyInFlight => SongAnswer::Unconfirmed(Doubt::InFlight),
            };
            self.learn(about.song, answer, now_ms);
            changed = true;
        }
        self.let_go_of_the_queued();
        changed
    }

    // Other pages

    /// The songs no other page may send again.
    pub fn on_their_way(&self) -> OnTheirWay {
        let songs: Vec<Sent> = (self.sent.iter())
            .filter(|song| !song.pending && song.is_spoken_for())
            .cloned()
            .collect();
        OnTheirWay {
            listed_before: match songs.is_empty() {
                true => HashSet::new(),
                false => self.listed_before.clone(),
            },
            songs,
        }
    }

    /// Takes over what another page sent. One that was refused here is on its way now, any other
    /// has no box and is not counted here. Says whether anything changed.
    pub fn take_in(&mut self, others: &OnTheirWay) -> bool {
        let mut changed = false;
        for song in &others.songs {
            let is_it = |sent: &&mut Sent| sent.is_the_song_of(song);
            let is_known = |sent: &Sent| {
                sent.is_the_song_of(song)
                    && (sent.pending
                        || sent.is_accepted()
                        || sent.is_spoken_for() && !song.is_accepted())
            };
            if self.sent.iter().any(is_known) {
                continue;
            }
            changed = true;
            match self.sent.iter_mut().find(is_it) {
                Some(sent) => sent.tries.push(song.last().clone()),
                None => self.sent.push(Sent {
                    settled: true,
                    from_elsewhere: true,
                    ..song.clone()
                }),
            }
        }
        if changed {
            self.listed_before
                .extend(others.listed_before.iter().cloned());
            self.let_go_of_the_queued();
            // The other page tells it.
            if !self.is_sending()
                && (self.sent.iter()).all(|song| song.settled || song.is_accepted())
            {
                self.settle();
            }
        }
        changed
    }
}
