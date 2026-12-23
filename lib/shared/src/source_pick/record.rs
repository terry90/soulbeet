//! What became of every file the listener sent in this session, whichever page sent it. Pages
//! read it and keep no answer of their own.
//!
//! A song is on its way, it is here, or it will not come (`RequestEnd`). One that will not come
//! stays so until a newer try, or until a row in Transfers is on its way or here. That a song
//! which was queued will not come is only for the server to say, as it may go on to another source.
//! A song missing in Transfers may have been downloaded meanwhile.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use super::answer::{read_answers, Doubt, Help, Refusal, RefusalReason, SongAnswer};
use super::same::Identity;
use super::{song_key, File, SendRequest};
use crate::download::{
    DownloadProgress, DownloadableItem, QueuedDownload, RequestEnd, SentFile, SentFileState,
    MAX_SENT_FILES,
};
use crate::failure::{Failure, FailureCode};
use crate::transfers::song_name;

/// How long a request without an answer may still reach the server, before it is asked what
/// became of its files. The pause doubles while the server cannot be reached.
const ASK_AFTER_MS: i64 = 10_000;
const ASK_AT_LEAST_EACH_MS: i64 = 60_000;
/// An older server never says what became of them, and Transfers has long shown what it will.
const GIVE_UP_AFTER_MS: i64 = 600_000;

const NO_ANSWER: SongAnswer = SongAnswer::Unconfirmed(Doubt::NoAnswer);

const NEVER_ARRIVED: SongAnswer = SongAnswer::Refused(Refusal {
    reason: RefusalReason::NeverArrived,
    help: Help::Retry,
    retry_after_seconds: None,
});

/// Which try it is. A later one has a greater number.
pub(super) type TryId = usize;

/// The key of a file, and its song.
pub(super) type Named<'a> = (&'a str, &'a Identity);

/// One file in one request.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Try {
    pub key: String,
    pub search_id: String,
    pub item: DownloadableItem,
    pub identity: Identity,
    /// None while it is being sent.
    pub answer: Option<SongAnswer>,
    pub answered_at_ms: i64,
    /// Its place among all answers, the last one first of all to be told.
    pub answered_nth: u64,
    /// The transfers there were before it.
    listed_before: Arc<HashSet<String>>,
    /// When the server is asked what became of it, if it is.
    ask_at_ms: Option<i64>,
    asked_since_ms: i64,
    asked_last_ms: i64,
    /// The server knows such questions.
    heard: bool,
}

/// Files of one request that the server is asked about.
#[derive(Debug, Clone, PartialEq)]
pub struct Unanswered {
    pub search_id: String,
    pub files: Vec<SentFile>,
    /// Which tries, and which of their answers the question is about.
    tries: Vec<(TryId, u64)>,
}

/// One for each listener and server. It goes with both.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SentRecord {
    tries: Vec<Try>,
    /// How many tries were forgotten before the first one here.
    forgotten: usize,
    answers: u64,
    /// The searches the server no longer knows, so nothing can be asked for under them.
    pub(super) expired: HashSet<String>,
    /// Songs on their way that were asked for elsewhere: by their arrow in Search, or by a rule.
    elsewhere: Vec<Identity>,
}

impl Try {
    fn is_unanswered(&self) -> bool {
        self.answer == Some(NO_ANSWER)
    }

    /// It was answered, and Transfers may show that it comes after all.
    fn is_unsure(&self) -> bool {
        self.answer.is_some_and(|answer| !answer.is_accepted())
    }

    /// It is being sent, on its way or here, so nothing may send the same song again.
    fn is_coming(&self) -> bool {
        self.answer.is_none_or(SongAnswer::is_spoken_for)
    }

    fn is_file_of(&self, row: &DownloadProgress) -> bool {
        self.item.id == row.item && self.item.source == row.source
    }

    /// What tells its song from another one.
    pub fn named(&self) -> Named<'_> {
        (&self.key, &self.identity)
    }

    /// The time of the next question grows with the time it was asked for already.
    fn next_question_ms(&self) -> i64 {
        let waited = self.asked_last_ms - self.asked_since_ms;
        self.asked_last_ms + waited.clamp(ASK_AFTER_MS, ASK_AT_LEAST_EACH_MS)
    }

    fn may_be_asked(&self, now_ms: i64) -> bool {
        self.heard || now_ms - self.asked_since_ms < GIVE_UP_AFTER_MS
    }
}

impl SentRecord {
    /// Every page has to be forgotten with it. An answer that comes later finds nothing.
    pub fn forget(&mut self) {
        *self = Self {
            forgotten: self.forgotten + self.tries.len(),
            ..Self::default()
        };
    }

    pub(super) fn at(&self, id: TryId) -> &Try {
        &self.tries[id - self.forgotten]
    }

    fn at_mut(&mut self, id: TryId) -> Option<&mut Try> {
        self.tries.get_mut(id.checked_sub(self.forgotten)?)
    }

    fn all(&self) -> impl DoubleEndedIterator<Item = (TryId, &Try)> {
        (self.tries.iter().enumerate()).map(|(at, tried)| (at + self.forgotten, tried))
    }

    /// The tries of any of `files`, or of surely the same song, the newest first.
    pub(super) fn tries_of(&self, files: &[Named]) -> Vec<(TryId, &Try)> {
        let is_it = |tried: &Try| {
            (files.iter()).any(|(key, identity)| {
                tried.key == *key || tried.identity.is_surely_anywhere(identity)
            })
        };
        (self.all().rev().filter(|(_, tried)| is_it(tried))).collect()
    }

    // Sending

    /// A request with `file` starts.
    pub(super) fn starts(&mut self, file: File, listed: &Arc<HashSet<String>>) -> TryId {
        self.enters(
            file.found.search_id.clone(),
            file.item.clone(),
            file.identity.clone(),
            listed,
        )
    }

    /// The file of an earlier try is sent once more.
    pub(super) fn starts_again(&mut self, id: TryId, listed: &Arc<HashSet<String>>) -> TryId {
        let Try {
            search_id,
            item,
            identity,
            ..
        } = self.at(id).clone();
        self.enters(search_id, item, identity, listed)
    }

    fn enters(
        &mut self,
        search_id: String,
        item: DownloadableItem,
        identity: Identity,
        listed: &Arc<HashSet<String>>,
    ) -> TryId {
        self.tries.push(Try {
            key: song_key(&item),
            search_id,
            item,
            identity,
            answer: None,
            answered_at_ms: 0,
            answered_nth: 0,
            listed_before: listed.clone(),
            ask_at_ms: None,
            asked_since_ms: 0,
            asked_last_ms: 0,
            heard: false,
        });
        self.forgotten + self.tries.len() - 1
    }

    /// The server's answer to a request: a line for each song it says something of, its refusal
    /// of all of them, or nothing when the request ended without an answer.
    pub fn answered(
        &mut self,
        request: &SendRequest,
        answer: Result<Vec<QueuedDownload>, Option<Failure>>,
        now_ms: i64,
    ) {
        let answers = match answer {
            Ok(lines) => read_answers(&request.items, &lines),
            Err(Some(failure)) => {
                if matches!(
                    failure.code,
                    FailureCode::ExpiredHandle | FailureCode::UnknownHandle
                ) {
                    self.expired.insert(request.search_id.clone());
                }
                vec![SongAnswer::of_refusal(&failure); request.items.len()]
            }
            Err(None) => vec![NO_ANSWER; request.items.len()],
        };
        for (&id, answer) in request.tries.iter().zip(answers) {
            self.is_answered(id, answer, now_ms);
        }
    }

    fn is_answered(&mut self, id: TryId, answer: SongAnswer, now_ms: i64) {
        self.answers += 1;
        let nth = self.answers;
        let Some(tried) = self.at_mut(id) else { return };
        tried.answer = Some(answer);
        (tried.answered_at_ms, tried.answered_nth) = (now_ms, nth);
        (tried.asked_since_ms, tried.asked_last_ms) = (now_ms, now_ms);
        tried.ask_at_ms = tried.is_unanswered().then_some(tried.next_question_ms());
    }

    // What Transfers shows

    /// Takes over which songs of `rows`, the transfers, are on their way without a try. Says
    /// whether anything changed.
    pub fn sees_others<'a>(
        &mut self,
        rows: impl IntoIterator<Item = &'a DownloadProgress>,
    ) -> bool {
        let is_other = |row: &&DownloadProgress| {
            matches!(row.request_end(), RequestEnd::OnItsWay)
                && !self.tries.iter().any(|tried| tried.is_file_of(row))
        };
        let mut others: Vec<Identity> = Vec::new();
        for row in rows.into_iter().filter(is_other) {
            let of_album = row.asked_album.as_ref().map(|album| album.artist.as_str());
            for (artist, title) in [song_name(row, true), song_name(row, false)] {
                for artist in [Some(artist.as_str()), of_album].into_iter().flatten() {
                    let named = Identity::named(artist, &title);
                    if !others.contains(&named) {
                        others.push(named);
                    }
                }
            }
        }
        let changed = self.elsewhere != others;
        self.elsewhere = others;
        changed
    }

    pub(super) fn is_asked_for_elsewhere(&self, song: &Identity) -> bool {
        self.elsewhere.iter().any(|other| song.is_surely(other))
    }

    /// Whether Transfers may tell what became of a song.
    pub fn is_unsure(&self) -> bool {
        self.tries.iter().any(Try::is_unsure)
    }

    /// Takes over what `rows`, the transfers, say of songs that are not queued. Says whether
    /// anything changed.
    pub fn compare_with_transfers<'a>(
        &mut self,
        rows: impl IntoIterator<Item = &'a DownloadProgress>,
        now_ms: i64,
    ) -> bool {
        let news = self.news_in(rows);
        for (id, answer) in &news {
            self.is_answered(*id, *answer, now_ms);
        }
        !news.is_empty()
    }

    fn news_in<'a>(
        &self,
        rows: impl IntoIterator<Item = &'a DownloadProgress>,
    ) -> BTreeMap<TryId, SongAnswer> {
        let mut news = BTreeMap::new();
        if !self.is_unsure() {
            return news;
        }
        for row in rows {
            let Some(id) = self.try_of(row) else { continue };
            match row.request_end() {
                RequestEnd::OnItsWay | RequestEnd::Here => _ = news.insert(id, SongAnswer::Queued),
                RequestEnd::WontCome(failure) if self.at(id).is_unanswered() => {
                    let known = news.entry(id).or_insert(NO_ANSWER);
                    if *known != SongAnswer::Queued {
                        *known = SongAnswer::of_refusal(&failure);
                    }
                }
                RequestEnd::WontCome(_) => {}
            }
        }
        news
    }

    /// The try that is not known to come and that a transfer stands for.
    fn try_of(&self, row: &DownloadProgress) -> Option<TryId> {
        let is_new = |tried: &Try| !tried.listed_before.contains(&row.id);
        let own = self.all().rev().find(|(_, tried)| tried.is_file_of(row));
        if let Some((id, tried)) = own {
            // An old row that is over tells of an earlier try.
            return (tried.is_unsure() && (is_new(tried) || !row.is_over())).then_some(id);
        }
        // The server may have gone on to another source, whose file has another name.
        let is_lost = |tried: &Try| tried.is_unanswered() && is_new(tried);
        if !self.tries.iter().any(is_lost) {
            return None;
        }
        let (artist, title) = song_name(row, true);
        let named = Identity::named(&artist, &title);
        let mut alike = (self.all())
            .filter(|(_, tried)| tried.is_coming() && tried.identity.has_names_of(&named));
        let (id, only) = alike.next()?;
        (is_lost(only) && alike.next().is_none()).then_some(id)
    }

    // What the server knows

    /// Whether anybody may still say what became of a song nobody answered for.
    pub fn waits(&self, now_ms: i64) -> bool {
        self.tries.iter().any(|tried| {
            let is_recent = now_ms - tried.answered_at_ms < GIVE_UP_AFTER_MS;
            tried.ask_at_ms.is_some() || tried.is_unanswered() && is_recent
        })
    }

    /// When the server has to be asked, if it has to.
    pub fn asks_at_ms(&self) -> Option<i64> {
        self.tries.iter().filter_map(|tried| tried.ask_at_ms).min()
    }

    /// The tries of songs that have no box.
    fn spoken_for(&mut self) -> impl Iterator<Item = &mut Try> {
        let is_it = |tried: &&mut Try| tried.answer.is_some_and(SongAnswer::is_spoken_for);
        self.tries.iter_mut().filter(is_it)
    }

    /// A page is opened. A song that failed meanwhile gets its box back, which only the server
    /// can say.
    pub fn check(&mut self, now_ms: i64) {
        for tried in self.spoken_for() {
            let due = now_ms.max(tried.asked_last_ms + ASK_AFTER_MS);
            (tried.ask_at_ms, tried.asked_since_ms) = (Some(due), due);
        }
    }

    /// As `check`, but the longer a song is on its way, the more seldom.
    pub fn transfers_changed(&mut self, now_ms: i64) {
        for tried in self.spoken_for() {
            if tried.ask_at_ms.is_none() && tried.may_be_asked(now_ms) {
                tried.ask_at_ms = Some(tried.next_question_ms().max(now_ms));
            }
        }
    }

    /// The files to ask the server about now.
    pub fn ask(&mut self, now_ms: i64) -> Vec<Unanswered> {
        let mut asked: Vec<Unanswered> = Vec::new();
        for (at, tried) in self.tries.iter_mut().enumerate() {
            if tried.ask_at_ms.is_none_or(|due| due > now_ms) {
                continue;
            }
            tried.asked_last_ms = now_ms;
            let goes_on = tried.is_unanswered() && tried.may_be_asked(now_ms);
            tried.ask_at_ms = goes_on.then_some(tried.next_question_ms());
            let has_room = |known: &&mut Unanswered| {
                known.search_id == tried.search_id && known.files.len() < MAX_SENT_FILES
            };
            let file = SentFile {
                source: tried.item.source.clone(),
                item: tried.item.id.clone(),
            };
            let about = (at + self.forgotten, tried.answered_nth);
            match asked.iter_mut().find(has_room) {
                Some(known) => {
                    known.files.push(file);
                    known.tries.push(about);
                }
                None => asked.push(Unanswered {
                    search_id: tried.search_id.clone(),
                    files: vec![file],
                    tries: vec![about],
                }),
            }
        }
        asked
    }

    /// What the server knows of each file it was asked about. Says whether anything changed.
    pub fn told(&mut self, asked: &Unanswered, states: &[SentFileState], now_ms: i64) -> bool {
        let mut changed = false;
        for (&(id, nth), state) in asked.tries.iter().zip(states) {
            // It may have been found in Transfers since.
            let Some(tried) = self.at_mut(id).filter(|tried| tried.answered_nth == nth) else {
                continue;
            };
            tried.heard = true;
            let answer = match state {
                SentFileState::Refused(failure) => SongAnswer::of_refusal(failure),
                SentFileState::AlreadyInFlight => SongAnswer::Unconfirmed(Doubt::InFlight),
                // What the server took is on its way until it says that it failed.
                _ if !tried.is_unanswered() => continue,
                SentFileState::Undecided => continue,
                SentFileState::Unknown => NEVER_ARRIVED,
                SentFileState::Queued => SongAnswer::Queued,
                SentFileState::AlreadyRunning => SongAnswer::AlreadyRunning,
            };
            self.is_answered(id, answer, now_ms);
            changed = true;
        }
        changed
    }
}

/// Where a song stands, as its `tries` say, the newest first: one of them that is being sent, on
/// its way or here, else the newest.
pub(super) fn decisive<'a>(tries: &[(TryId, &'a Try)]) -> Option<(TryId, &'a Try)> {
    let coming = tries.iter().find(|(_, tried)| tried.is_coming());
    coming.or(tries.first()).copied()
}
