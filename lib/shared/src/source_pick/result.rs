//! What the bar says once the server answered.

use super::answer::{read_answers, Doubt, Help, RefusalReason, SongAnswer};
use crate::download::{DownloadableItem, QueuedDownload};
use crate::failure::{Failure, FailureCode};
use crate::transfers::TransferProblem;

/// One song the server was asked for.
pub(super) struct Answered {
    pub title: String,
    pub answer: SongAnswer,
    /// Seconds until its source takes it again.
    pub wait: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickResult {
    pub heading: Heading,
    pub reasons: Vec<Reason>,
    /// How many songs Retry sends, now or once `wait` is over.
    pub retry: usize,
    /// Seconds until Retry can be pressed.
    pub wait: Option<u32>,
    /// How many songs need another source.
    pub other_source: usize,
    /// Whether Transfers has something to show for it.
    pub transfers: bool,
}

/// How many songs are new in the queue, and how many are not there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Heading {
    pub kind: HeadingKind,
    /// None is said when it is 0.
    pub queued: usize,
    pub songs: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeadingKind {
    NeedsSource,
    NotSent,
    NotConfirmed,
    NothingQueued,
}

/// Why some songs are not in the queue. The same reason is said once for all of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reason {
    pub kind: ReasonKind,
    /// The song, when it is only one.
    pub title: Option<String>,
    pub songs: usize,
    /// Seconds until their source takes them again.
    pub wait: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReasonKind {
    NotShared,
    Busy,
    MayBeOnItsWay,
    OtherListener,
    Problem(TransferProblem),
    Code(FailureCode),
    NotInTransfers,
}

impl ReasonKind {
    fn of(answer: SongAnswer) -> Option<Self> {
        Some(match answer {
            SongAnswer::Queued | SongAnswer::AlreadyRunning => return None,
            SongAnswer::Unconfirmed(Doubt::OtherListener) => Self::OtherListener,
            SongAnswer::Unconfirmed(Doubt::NoAnswer | Doubt::InFlight) => Self::MayBeOnItsWay,
            SongAnswer::Refused(refusal) => match refusal.reason {
                RefusalReason::NotShared => Self::NotShared,
                RefusalReason::Busy => Self::Busy,
                RefusalReason::Problem(problem) => Self::Problem(problem),
                RefusalReason::Code(code) => Self::Code(code),
                RefusalReason::NotInTransfers => Self::NotInTransfers,
            },
        })
    }
}

/// None while no song is left to do something about.
pub(super) fn result_of(songs: &[Answered]) -> Option<PickResult> {
    let count = |is: &dyn Fn(SongAnswer) -> bool| songs.iter().filter(|s| is(s.answer)).count();
    let queued = count(&|answer| answer == SongAnswer::Queued);
    let accepted = count(&SongAnswer::is_accepted);
    if accepted == songs.len() {
        return None;
    }
    let refused: Vec<&Answered> = (songs.iter())
        .filter(|song| matches!(song.answer, SongAnswer::Refused(_)))
        .collect();
    let helped_by = |song: &Answered, wanted: Help| match song.answer {
        SongAnswer::Refused(refusal) => refusal.help == wanted,
        _ => false,
    };
    let only_the_source = refused.iter().all(|song| match song.answer {
        SongAnswer::Refused(refusal) => {
            refusal.help == Help::OtherSource && !matches!(refusal.reason, RefusalReason::Code(_))
        }
        _ => false,
    });
    let kind = if refused.is_empty() {
        HeadingKind::NotConfirmed
    } else if refused.len() == songs.len() {
        HeadingKind::NothingQueued
    } else if only_the_source {
        HeadingKind::NeedsSource
    } else {
        HeadingKind::NotSent
    };

    let retryable = || songs.iter().filter(|song| helped_by(song, Help::Retry));
    let ready = retryable().filter(|song| song.wait.is_none()).count();
    let wait = match ready {
        0 => retryable().filter_map(|song| song.wait).min(),
        _ => None,
    };
    Some(PickResult {
        heading: Heading {
            kind,
            queued,
            songs: match refused.len() {
                0 => songs.len() - accepted,
                refused => refused,
            },
        },
        reasons: reasons_of(songs),
        retry: match ready {
            0 => retryable().filter(|song| song.wait == wait).count(),
            ready => ready,
        },
        wait,
        other_source: songs
            .iter()
            .filter(|song| helped_by(song, Help::OtherSource))
            .count(),
        transfers: refused.len() < songs.len(),
    })
}

/// What the server did with a song sent alone, and why it is not on its way.
pub fn answer_for_song(
    item: &DownloadableItem,
    answer: Result<&[QueuedDownload], Option<&Failure>>,
) -> (SongAnswer, Option<Reason>) {
    let answer = match answer {
        Ok(lines) => read_answers(std::slice::from_ref(item), lines)[0],
        Err(Some(failure)) => SongAnswer::of_refusal(failure),
        Err(None) => SongAnswer::Unconfirmed(Doubt::NoAnswer),
    };
    let title = item.title.clone();
    let wait = None;
    let song = Answered {
        title,
        answer,
        wait,
    };
    (answer, reasons_of(&[song]).pop())
}

fn reasons_of(songs: &[Answered]) -> Vec<Reason> {
    let mut reasons: Vec<Reason> = Vec::new();
    for song in songs {
        let Some(kind) = ReasonKind::of(song.answer) else {
            continue;
        };
        match reasons.iter_mut().find(|reason| reason.kind == kind) {
            Some(reason) => {
                reason.title = None;
                reason.songs += 1;
                reason.wait = reason.wait.max(song.wait);
            }
            None => reasons.push(Reason {
                kind,
                title: Some(song.title.clone()),
                songs: 1,
                wait: song.wait,
            }),
        }
    }
    reasons
}
