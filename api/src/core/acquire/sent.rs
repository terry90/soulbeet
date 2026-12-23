//! What became of files a client sent for download, when it never got the answer.

use crate::auth::UserCtx;
use crate::core::database_failure;
use crate::ledger::store::{self, SentSlot};
use crate::ledger::JobState;
use crate::server_fns::download::enqueue::{is_already_in_slskd, nothing_enqueued};
use shared::download::{SentFile, SentFileState, MAX_SENT_FILES};
use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};
use sqlx::SqlitePool;

/// The state of each of `files`, in their order, as `ctx` last picked it from the search
/// `search_id`. It only reads the ledger, which stores a request before a backend hears of it.
pub async fn states_of_sent(
    db: &SqlitePool,
    ctx: &UserCtx,
    search_id: &str,
    files: &[SentFile],
) -> Result<Vec<SentFileState>, Failure> {
    if files.len() > MAX_SENT_FILES {
        let reason = format!("Ask for at most {MAX_SENT_FILES} files at once.");
        let (code, advice) = (FailureCode::InvalidInput, RetryAdvice::NotRetryable);
        return Err(Failure::new(code, Stage::Enqueue, advice, reason));
    }
    let slots = store::sent_slots(db, &ctx.id(), search_id)
        .await
        .map_err(|e| database_failure(Stage::Enqueue, e))?;
    // Another slot had the file, so this one was dropped at once and says nothing more.
    let was_dropped = |slot: &SentSlot| slot.state == JobState::Dismissed && slot.row.is_none();
    let dropped: Vec<&SentFile> = (files.iter())
        .filter(|file| of(&slots, file).is_some_and(was_dropped))
        .collect();
    let others = match dropped.is_empty() {
        true => Vec::new(),
        false => store::slots_with(db, &ctx.id(), &dropped)
            .await
            .map_err(|e| database_failure(Stage::Enqueue, e))?,
    };
    Ok(files
        .iter()
        .map(|file| match of(&slots, file) {
            None => SentFileState::Unknown,
            Some(slot) if was_dropped(slot) => match of(&others, file).map(state_of) {
                Some(ended @ (SentFileState::Refused(_) | SentFileState::AlreadyInFlight)) => ended,
                _ => SentFileState::AlreadyRunning,
            },
            Some(slot) => state_of(slot),
        })
        .collect())
}

/// The newest of `slots` that took `file`.
fn of<'a>(slots: &'a [SentSlot], file: &SentFile) -> Option<&'a SentSlot> {
    (slots.iter()).find(|slot| slot.item.source == file.source && slot.item.id == file.item)
}

fn state_of(slot: &SentSlot) -> SentFileState {
    let failure = (slot.row.as_ref()).and_then(|row| row.never_came().or(row.failure.clone()));
    match slot.state {
        JobState::Done => SentFileState::Queued,
        // The listener discarded it in Transfers.
        JobState::Dismissed => SentFileState::Refused(Failure::new(
            FailureCode::TransferCancelled,
            Stage::Transfer,
            RetryAdvice::NotRetryable,
            "Discarded",
        )),
        state if state.is_terminal() => match failure {
            Some(failure) if is_already_in_slskd(&failure) => SentFileState::AlreadyInFlight,
            failure => SentFileState::Refused(failure.unwrap_or_else(nothing_enqueued)),
        },
        _ => match &slot.row {
            Some(row) if row.never_came().is_none() => SentFileState::Queued,
            // The next source may still be tried.
            _ => SentFileState::Undecided,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::test_ctx;
    use crate::ledger::{JobEvent, JobKind, Ledger, NewJob};
    use crate::server_fns::download::enqueue::already_in_slskd;
    use crate::server_fns::download::test_support::item;
    use shared::download::{
        DownloadProgress, DownloadQuery, DownloadState, DownloadableItem, JobSlot,
    };
    use shared::failure::{Cause, Service};
    use soulbeet::ImportMode;

    async fn sends(ledger: &Ledger, folder: &str, job: &str, items: &[DownloadableItem]) {
        sends_from(ledger, folder, job, "s1", items).await;
    }

    async fn sends_from(
        ledger: &Ledger,
        folder: &str,
        job: &str,
        search: &str,
        items: &[DownloadableItem],
    ) {
        let picked = (0..).zip(items.iter().cloned()).collect();
        let job = NewJob {
            id: job.into(),
            user: test_ctx("alice").id(),
            folder_id: folder.into(),
            kind: JobKind::Track,
            wanted: DownloadQuery::new(vec![]),
            import_mode: ImportMode::Singleton,
            state: JobState::Queued,
            search_id: Some(search.into()),
            picked,
            options: None,
        };
        ledger.create(job, None).await.unwrap();
    }

    fn row(job: &str, slot: u32, item: &DownloadableItem) -> DownloadProgress {
        let id = format!("t{slot}");
        DownloadProgress::queued(id, item.source.clone(), item.id.clone(), 100).with_job(JobSlot {
            job: job.into(),
            slot,
        })
    }

    #[tokio::test]
    async fn a_client_without_an_answer_is_told_what_became_of_each_file() {
        let db = crate::db::test_db::migrated().await;
        let folder = crate::core::folder_of(&db, "alice").await;
        let ledger = Ledger::start(db.clone());
        let files = ["0", "1", "2", "3", "4", "5", "6"].map(|n| item("peer", n, n));
        sends(&ledger, &folder, "j1", &files[..6]).await;
        let gone = Failure::new(
            FailureCode::TransferRejectedNotShared,
            Stage::Enqueue,
            RetryAdvice::OtherSource,
            "File not shared.",
        );
        let slots = |state, rows| ledger.record(JobEvent::Slots { state, rows });
        slots(JobState::Downloading, vec![row("j1", 0, &files[0])]);
        let done = row("j1", 1, &files[1]).with_state(DownloadState::Imported);
        slots(JobState::Done, vec![done]);
        let refused = row("j1", 2, &files[2]).failed_with(gone.clone());
        slots(JobState::Failed, vec![refused]);
        let cancelled = row("j1", 3, &files[3]).with_state(DownloadState::Cancelled);
        slots(JobState::Cancelled, vec![cancelled]);
        ledger.record(JobEvent::Dismiss(vec![JobSlot {
            job: "j1".into(),
            slot: 4,
        }]));
        ledger.settled().await;

        let asked: Vec<SentFile> = (files.iter())
            .map(|item| SentFile {
                source: item.source.clone(),
                item: item.id.clone(),
            })
            .collect();
        let ask = |user: &str, search: &str| {
            let (db, ctx, search) = (db.clone(), test_ctx(user), search.to_string());
            let asked = asked.clone();
            async move { states_of_sent(&db, &ctx, &search, &asked).await.unwrap() }
        };
        let states = ask("alice", "s1").await;
        assert_eq!(states[..2], [SentFileState::Queued, SentFileState::Queued]);
        assert_eq!(states[2], SentFileState::Refused(gone.clone()));
        assert!(matches!(
            &states[3],
            SentFileState::Refused(failure) if failure.code == FailureCode::TransferCancelled
        ));
        assert_eq!(
            states[4..],
            [
                SentFileState::AlreadyRunning,
                SentFileState::Undecided,
                SentFileState::Unknown
            ]
        );

        // Sent once more, only that counts.
        sends(&ledger, &folder, "j2", &files[2..3]).await;
        slots(JobState::Downloading, vec![row("j2", 0, &files[2])]);
        ledger.settled().await;
        assert_eq!(ask("alice", "s1").await[2], SentFileState::Queued);

        // Refused there, but the slot still goes to its next source.
        let refused = row("j2", 0, &files[2]).failed_with(gone);
        slots(JobState::Downloading, vec![refused]);
        ledger.settled().await;
        assert_eq!(ask("alice", "s1").await[2], SentFileState::Undecided);

        // The backend fetches it for somebody else, which the direct answer calls no failure
        // either. Until the slot has ended its next source may still take the song.
        let cause = Cause::new(Service::Slskd, None, "duplicate");
        let running = row("j2", 0, &files[2]).failed_with(already_in_slskd(&cause));
        for (state, told) in [
            (JobState::Downloading, SentFileState::Undecided),
            (JobState::Failed, SentFileState::AlreadyInFlight),
        ] {
            slots(state, vec![running.clone()]);
            ledger.settled().await;
            assert_eq!(ask("alice", "s1").await[2], told);
        }

        for (user, search) in [("bob", "s1"), ("alice", "s2")] {
            let nothing = vec![SentFileState::Unknown; files.len()];
            assert_eq!(ask(user, search).await, nothing, "{user} {search}");
        }
    }

    fn import_failure(code: FailureCode) -> Failure {
        Failure::new(code, Stage::Import, RetryAdvice::NeedsUser, "Not imported.")
    }

    async fn code_of(
        db: &SqlitePool,
        item: &DownloadableItem,
    ) -> Result<SentFileState, FailureCode> {
        let file = SentFile {
            source: item.source.clone(),
            item: item.id.clone(),
        };
        match &states_of_sent(db, &test_ctx("alice"), "s1", &[file])
            .await
            .unwrap()[0]
        {
            SentFileState::Refused(failure) => Err(failure.code),
            state => Ok(state.clone()),
        }
    }

    #[tokio::test]
    async fn a_download_that_ended_without_a_song_is_refused() {
        let db = crate::db::test_db::migrated().await;
        let folder = crate::core::folder_of(&db, "alice").await;
        let ledger = Ledger::start(db.clone());
        let files = ["0", "1", "2"].map(|n| item("peer", n, n));
        sends(&ledger, &folder, "j1", &files).await;
        let code = FailureCode::ImportNoMatch;
        let row_of = |n: u32| row("j1", n, &files[n as usize]);
        let kept = row_of(0).failed_with(import_failure(code));
        let skipped = DownloadProgress {
            failure: Some(import_failure(code)),
            ..row_of(1).with_state(DownloadState::ImportSkipped)
        };
        for (state, row) in [
            (JobState::NeedsDecision, kept),
            (JobState::Failed, skipped),
            (JobState::Downloading, row_of(2)),
        ] {
            ledger.record(JobEvent::Slots {
                state,
                rows: vec![row],
            });
        }
        ledger.settled().await;
        assert_eq!(code_of(&db, &files[0]).await, Ok(SentFileState::Queued));
        assert_eq!(code_of(&db, &files[1]).await, Err(code));
        assert_eq!(code_of(&db, &files[2]).await, Ok(SentFileState::Queued));

        // Discarded in Transfers.
        let slot = |slot| JobSlot {
            job: "j1".into(),
            slot,
        };
        ledger.record(JobEvent::Dismiss(vec![slot(0), slot(2)]));
        ledger.settled().await;
        for file in [&files[0], &files[2]] {
            assert_eq!(
                code_of(&db, file).await,
                Err(FailureCode::TransferCancelled)
            );
        }
    }

    #[tokio::test]
    async fn a_file_another_batch_had_goes_the_way_of_that_batch() {
        let db = crate::db::test_db::migrated().await;
        let folder = crate::core::folder_of(&db, "alice").await;
        let ledger = Ledger::start(db.clone());
        let file = item("peer", "0", "0");
        let files = std::slice::from_ref(&file);
        let slots = |state, row| {
            ledger.record(JobEvent::Slots {
                state,
                rows: vec![row],
            })
        };
        sends_from(&ledger, &folder, "older", "s0", files).await;
        slots(JobState::Downloading, row("older", 0, &file));
        sends(&ledger, &folder, "j1", files).await;
        ledger.record(JobEvent::Dismiss(vec![JobSlot {
            job: "j1".into(),
            slot: 0,
        }]));
        ledger.settled().await;
        assert_eq!(code_of(&db, &file).await, Ok(SentFileState::AlreadyRunning));

        let offline = FailureCode::PeerOffline;
        let failed = Failure::new(
            offline,
            Stage::Transfer,
            RetryAdvice::OtherSource,
            "Peer offline.",
        );
        slots(JobState::Failed, row("older", 0, &file).failed_with(failed));
        ledger.settled().await;
        assert_eq!(code_of(&db, &file).await, Err(offline));

        // Taken once more from another search.
        sends_from(&ledger, &folder, "newer", "s2", files).await;
        slots(JobState::Downloading, row("newer", 0, &file));
        ledger.settled().await;
        assert_eq!(code_of(&db, &file).await, Ok(SentFileState::AlreadyRunning));
    }

    #[tokio::test]
    async fn more_files_than_the_limit_are_refused_with_the_reason() {
        let db = crate::db::test_db::migrated().await;
        let file = SentFile {
            source: "peer".into(),
            item: "01.flac".into(),
        };
        let ask = |files: usize| {
            let (db, files) = (db.clone(), vec![file.clone(); files]);
            async move { states_of_sent(&db, &test_ctx("alice"), "s1", &files).await }
        };
        assert_eq!(ask(MAX_SENT_FILES).await.unwrap().len(), MAX_SENT_FILES);
        let refusal = ask(MAX_SENT_FILES + 1).await.unwrap_err();
        assert_eq!(refusal.code, FailureCode::InvalidInput);
        assert_eq!(refusal.message, "Ask for at most 1000 files at once.");
    }
}
