//! What became of the songs the server gave no answer for. Transfers may show them, and the
//! server is asked. Only its word makes one "not sent": Transfers lists nothing that is over, so
//! a song missing there may have been downloaded meanwhile.

use super::answer::{Doubt, Help, Refusal, RefusalReason, SongAnswer};
use super::same::Identity;
use super::{Sent, SourcePick};
use crate::download::{DownloadProgress, SentFile, SentFileState};
use crate::transfers::song_name;

/// How long a request without an answer may still reach the server, before it is asked what
/// became of its files. The pause doubles while the server cannot be reached.
const ASK_AFTER_MS: i64 = 10_000;
const ASK_AT_LEAST_EACH_MS: i64 = 60_000;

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
    songs: Vec<usize>,
}

impl Sent {
    fn is_unanswered(&self) -> bool {
        !self.pending && self.answer() == Some(SongAnswer::Unconfirmed(Doubt::NoAnswer))
    }

    /// The listener was never told by the server itself, so Transfers may know better.
    fn is_unsure(&self) -> bool {
        self.is_unanswered() || !self.pending && self.last().learnt && !self.is_accepted()
    }

    fn ask_at_ms(&self) -> i64 {
        self.last().ask_at_ms
    }
}

impl SourcePick {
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
        let rows: Vec<&DownloadProgress> = rows.into_iter().collect();
        (0..self.sent.len())
            .filter(|&at| self.sent[at].is_unsure())
            .filter_map(|at| Some((at, self.answer_in(&rows, at)?)))
            .filter(|(at, answer)| self.sent[*at].answer() != Some(*answer))
            .collect()
    }

    fn learn(&mut self, song: usize, answer: SongAnswer, now_ms: i64) {
        if let Some(last) = self.sent[song].tries.last_mut() {
            (last.answer, last.answered_at_ms, last.learnt) = (Some(answer), now_ms, true);
        }
    }

    fn answer_in(&self, rows: &[&DownloadProgress], song: usize) -> Option<SongAnswer> {
        let mut failure = None;
        for row in rows.iter().filter(|row| self.is_row_of(row, song)) {
            match row.never_came() {
                None => return Some(SongAnswer::Queued),
                never => failure = never,
            }
        }
        failure.as_ref().map(SongAnswer::of_refusal)
    }

    fn is_row_of(&self, row: &DownloadProgress, song: usize) -> bool {
        let new = !self.listed_before.contains(&row.id);
        let has_file_of = |sent: &Sent| {
            (sent.tries.iter()).any(|t| t.item.id == row.item && t.item.source == row.source)
        };
        let last = &self.sent[song].last().item;
        if last.id == row.item && last.source == row.source {
            return new || row.in_flight();
        }
        // The server may have gone on to another source, whose file has another name.
        let (artist, title) = song_name(row, true);
        let named = Identity::named(&artist, &title);
        let is_named = |sent: &Sent| sent.tries[0].identity.has_names_of(&named);
        new && !self.sent.iter().any(has_file_of)
            && is_named(&self.sent[song])
            && self.sent.iter().filter(|sent| is_named(sent)).count() == 1
    }

    /// When the server has to be asked, if it has to.
    pub fn asks_at_ms(&self) -> Option<i64> {
        (self.sent.iter())
            .filter(|song| song.is_unanswered())
            .map(Sent::ask_at_ms)
            .min()
    }

    /// The files to ask the server about now.
    pub fn ask(&mut self, now_ms: i64) -> Vec<Unanswered> {
        let mut asked: Vec<Unanswered> = Vec::new();
        for (at, song) in self.sent.iter_mut().enumerate() {
            if !song.is_unanswered() || song.ask_at_ms() > now_ms {
                continue;
            }
            let Some(last) = song.tries.last_mut() else {
                continue;
            };
            let waited = (now_ms - last.answered_at_ms).clamp(ASK_AFTER_MS, ASK_AT_LEAST_EACH_MS);
            last.ask_at_ms = now_ms + waited;
            let file = SentFile {
                source: last.item.source.clone(),
                item: last.item.id.clone(),
            };
            match (asked.iter_mut()).find(|known| known.search_id == last.search_id) {
                Some(known) => {
                    known.files.push(file);
                    known.songs.push(at);
                }
                None => asked.push(Unanswered {
                    search_id: last.search_id.clone(),
                    files: vec![file],
                    songs: vec![at],
                }),
            }
        }
        asked
    }

    /// What the server knows of each file it was asked about. Says whether anything changed.
    pub fn told(&mut self, asked: &Unanswered, states: &[SentFileState], now_ms: i64) -> bool {
        let mut changed = false;
        for ((&song, file), state) in asked.songs.iter().zip(&asked.files).zip(states) {
            let answer = match state {
                SentFileState::Undecided => continue,
                SentFileState::Unknown => NEVER_ARRIVED,
                SentFileState::Queued => SongAnswer::Queued,
                SentFileState::AlreadyRunning => SongAnswer::AlreadyRunning,
                SentFileState::AlreadyInFlight => SongAnswer::Unconfirmed(Doubt::InFlight),
                SentFileState::Refused(failure) => SongAnswer::of_refusal(failure),
            };
            // It may have been sent anew since, or found in Transfers.
            let sent = &self.sent[song];
            let last = &sent.last().item;
            if sent.is_unanswered() && last.id == file.item && last.source == file.source {
                self.learn(song, answer, now_ms);
                changed = true;
            }
        }
        self.let_go_of_the_queued();
        changed
    }
}

pub(super) fn first_ask_ms(answered_at_ms: i64) -> i64 {
    answered_at_ms + ASK_AFTER_MS
}
