//! What the server did with each song sent to it, and what its listener can still do.

use crate::download::{DownloadProgress, DownloadableItem, EnqueueStatus, QueuedDownload};
use crate::failure::{Failure, FailureCode, RetryAdvice};
use crate::transfers::{transfer_cards, TransferNote, TransferProblem};

/// Where a song stands after it was sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SongAnswer {
    Queued,
    /// One of the listener's own downloads already fetches it.
    AlreadyRunning,
    Unconfirmed(Doubt),
    Refused(Refusal),
}

/// Why nobody can say whether a song is on its way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Doubt {
    /// The server did not answer for it.
    NoAnswer,
    /// The service already has a transfer of it that Soulbeet did not start.
    InFlight,
    /// Somebody else on this server downloads it.
    OtherListener,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Refusal {
    pub reason: RefusalReason,
    pub help: Help,
    pub retry_after_seconds: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefusalReason {
    NotShared,
    Busy,
    /// Told as Transfers tells it.
    Problem(TransferProblem),
    /// Told with the text for its code.
    Code(FailureCode),
    /// The server never got the request for it.
    NeverArrived,
}

/// What gets a refused song.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Help {
    Retry,
    OtherSource,
}

impl SongAnswer {
    pub fn is_accepted(self) -> bool {
        matches!(self, Self::Queued | Self::AlreadyRunning)
    }

    /// It is on its way, or may be: nothing may send the same song again.
    pub fn is_spoken_for(self) -> bool {
        self.is_accepted() || self == Self::Unconfirmed(Doubt::NoAnswer)
    }

    fn of(status: &EnqueueStatus) -> Self {
        match status {
            EnqueueStatus::Enqueued => Self::Queued,
            EnqueueStatus::AlreadyRunning => Self::AlreadyRunning,
            EnqueueStatus::AlreadyInFlight(_) => Self::Unconfirmed(Doubt::InFlight),
            EnqueueStatus::Failed(failure) => Self::of_refusal(failure),
        }
    }

    /// The answer for each song of a request the server refused as a whole.
    pub fn of_refusal(failure: &Failure) -> Self {
        if failure.code == FailureCode::AlreadyInFlightOtherUser {
            return Self::Unconfirmed(Doubt::OtherListener);
        }
        let reason = match (failure.code, failure.retry) {
            (FailureCode::TransferRejectedNotShared, _) => RefusalReason::NotShared,
            (FailureCode::TransferRejectedPeerBusy, RetryAdvice::SameSourceLater) => {
                RefusalReason::Busy
            }
            (_, RetryAdvice::OtherSource) => RefusalReason::Problem(transfer_problem(failure)),
            (code, _) => RefusalReason::Code(code),
        };
        Self::Refused(Refusal {
            reason,
            help: match failure.retry {
                RetryAdvice::SameSourceLater => Help::Retry,
                _ => Help::OtherSource,
            },
            retry_after_seconds: failure.retry_after_seconds,
        })
    }
}

/// What Transfers says of a song that failed this way.
fn transfer_problem(failure: &Failure) -> TransferProblem {
    let text = String::new;
    let row = DownloadProgress::failed(text(), text(), text(), failure.clone());
    match transfer_cards([&row]).first().and_then(|card| card.note()) {
        Some(TransferNote::Problem(problem)) => problem,
        _ => TransferProblem::DownloadFailed,
    }
}

/// The answer for each song of `sent`, in its order.
pub fn read_answers(sent: &[DownloadableItem], lines: &[QueuedDownload]) -> Vec<SongAnswer> {
    let mut answers: Vec<Option<SongAnswer>> = vec![None; sent.len()];
    let mut left: Vec<&QueuedDownload> = lines.iter().collect();
    let same_file = |item: &DownloadableItem, line: &QueuedDownload| item.id == line.item;
    let same_source = |item: &DownloadableItem, line: &QueuedDownload| {
        same_file(item, line) && item.source == line.source
    };
    for is_line_of in [&same_source as &dyn Fn(&_, &_) -> bool, &same_file] {
        for (item, answer) in sent.iter().zip(&mut answers) {
            if answer.is_some() {
                continue;
            }
            if let Some(at) = left.iter().position(|line| is_line_of(item, line)) {
                *answer = Some(SongAnswer::of(&left.remove(at).status));
            }
        }
    }
    // The server sends a song from another source under that source's file name, in order.
    let open: Vec<usize> = (0..sent.len())
        .filter(|&at| answers[at].is_none())
        .collect();
    if open.len() == left.len() {
        for (at, line) in open.into_iter().zip(left) {
            answers[at] = Some(SongAnswer::of(&line.status));
        }
    }
    (answers.into_iter())
        .map(|answer| answer.unwrap_or(SongAnswer::Unconfirmed(Doubt::NoAnswer)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::failure::{Cause, Service, Stage};
    use crate::source_pick::test_support::song;

    fn line(item: &DownloadableItem, status: EnqueueStatus) -> QueuedDownload {
        QueuedDownload {
            id: item.id.clone(),
            source: item.source.clone(),
            item: item.id.clone(),
            size: 0,
            status,
        }
    }

    fn refused(code: FailureCode, retry: RetryAdvice) -> EnqueueStatus {
        EnqueueStatus::Failed(Failure::new(
            code,
            Stage::Enqueue,
            retry,
            "as the server says",
        ))
    }

    fn help_of(answer: SongAnswer) -> (RefusalReason, Help) {
        match answer {
            SongAnswer::Refused(refusal) => (refusal.reason, refusal.help),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn each_refusal_names_its_reason_and_what_helps() {
        use FailureCode as Code;
        use RefusalReason as Reason;
        let same = RetryAdvice::SameSourceLater;
        let other = RetryAdvice::OtherSource;
        for (code, retry, reason, help) in [
            (
                Code::TransferRejectedNotShared,
                other,
                Reason::NotShared,
                Help::OtherSource,
            ),
            (
                Code::TransferRejectedPeerBusy,
                same,
                Reason::Busy,
                Help::Retry,
            ),
            (
                Code::TransferRejectedPeerBusy,
                other,
                Reason::Problem(TransferProblem::SourceRefused),
                Help::OtherSource,
            ),
            (
                Code::PeerOffline,
                other,
                Reason::Problem(TransferProblem::SourceOffline),
                Help::OtherSource,
            ),
            (
                Code::EnqueueFailed,
                other,
                Reason::Problem(TransferProblem::DownloadFailed),
                Help::OtherSource,
            ),
            (
                Code::BackendUnreachable,
                same,
                Reason::Code(Code::BackendUnreachable),
                Help::Retry,
            ),
            (
                Code::ImporterBroken,
                RetryAdvice::NeedsUser,
                Reason::Code(Code::ImporterBroken),
                Help::OtherSource,
            ),
            (
                Code::InvalidInput,
                RetryAdvice::NotRetryable,
                Reason::Code(Code::InvalidInput),
                Help::OtherSource,
            ),
        ] {
            let answer = SongAnswer::of(&refused(code, retry));
            assert_eq!(help_of(answer), (reason, help), "{code:?} {retry:?}");
        }
    }

    #[test]
    fn a_wait_the_server_asks_for_is_kept() {
        let failure = Failure::new(
            FailureCode::TransferRejectedPeerBusy,
            Stage::Enqueue,
            RetryAdvice::SameSourceLater,
            "busy",
        )
        .with_retry_after(30);
        match SongAnswer::of(&EnqueueStatus::Failed(failure)) {
            SongAnswer::Refused(refusal) => assert_eq!(refusal.retry_after_seconds, Some(30)),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn mixed_answers_reach_their_songs() {
        let sent = [
            song("peer", "1"),
            song("peer", "2"),
            song("peer", "3"),
            song("peer", "4"),
        ];
        let in_flight = EnqueueStatus::AlreadyInFlight(Cause::new(Service::Slskd, None, "dup"));
        let taken = refused(
            FailureCode::AlreadyInFlightOtherUser,
            RetryAdvice::NeedsUser,
        );
        // The server lists what already runs before what it queued.
        let lines = [
            line(&sent[2], EnqueueStatus::AlreadyRunning),
            line(&sent[3], taken),
            line(&sent[0], EnqueueStatus::Enqueued),
            line(&sent[1], in_flight),
        ];
        assert_eq!(
            read_answers(&sent, &lines),
            [
                SongAnswer::Queued,
                SongAnswer::Unconfirmed(Doubt::InFlight),
                SongAnswer::AlreadyRunning,
                SongAnswer::Unconfirmed(Doubt::OtherListener),
            ]
        );
    }

    #[test]
    fn a_song_queued_from_a_replacement_source_is_queued() {
        let sent = [song("peer", "1"), song("peer", "2"), song("peer", "3")];
        let replaced = song("another peer", "elsewhere/3");
        let lines = [
            line(&sent[1], EnqueueStatus::AlreadyRunning),
            line(&sent[0], EnqueueStatus::Enqueued),
            line(&replaced, EnqueueStatus::Enqueued),
        ];
        assert_eq!(
            read_answers(&sent, &lines),
            [
                SongAnswer::Queued,
                SongAnswer::AlreadyRunning,
                SongAnswer::Queued
            ]
        );
    }

    #[test]
    fn a_song_without_a_line_is_unconfirmed_and_never_queued_or_refused() {
        let sent = [song("peer", "1"), song("peer", "2")];
        let lines = [line(&sent[0], EnqueueStatus::Enqueued)];
        let unanswered = SongAnswer::Unconfirmed(Doubt::NoAnswer);
        assert_eq!(
            read_answers(&sent, &lines),
            [SongAnswer::Queued, unanswered]
        );
        assert_eq!(read_answers(&sent, &[]), [unanswered, unanswered]);
        // One line of a file nobody asked for says nothing about which of the two it is.
        let stray = [line(&song("other", "9"), EnqueueStatus::Enqueued)];
        assert_eq!(read_answers(&sent, &stray), [unanswered, unanswered]);
    }
}
