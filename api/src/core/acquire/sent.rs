//! What became of files a client sent for download, when it never got the answer.

use crate::auth::UserCtx;
use crate::core::database_failure;
use crate::ledger::store::{self, SentSlot};
use crate::ledger::JobState;
use crate::server_fns::download::enqueue::nothing_enqueued;
use shared::download::{SentFile, SentFileState};
use shared::failure::{Failure, Stage};
use sqlx::SqlitePool;

/// The state of each of `files`, in their order, as `ctx` last picked it from the search
/// `search_id`. It only reads the ledger, which stores a request before a backend hears of it.
pub async fn states_of_sent(
    db: &SqlitePool,
    ctx: &UserCtx,
    search_id: &str,
    files: &[SentFile],
) -> Result<Vec<SentFileState>, Failure> {
    let slots = store::sent_slots(db, &ctx.id(), search_id)
        .await
        .map_err(|e| database_failure(Stage::Enqueue, e))?;
    let last = |file: &SentFile| {
        (slots.iter()).find(|slot| slot.item.source == file.source && slot.item.id == file.item)
    };
    Ok(files
        .iter()
        .map(|file| last(file).map_or(SentFileState::Unknown, state_of))
        .collect())
}

fn state_of(slot: &SentSlot) -> SentFileState {
    let Some(row) = &slot.row else {
        return match slot.state {
            // Another batch of the user has the file, so this slot was dropped at once.
            JobState::Dismissed => SentFileState::AlreadyRunning,
            JobState::Failed | JobState::Cancelled => SentFileState::Refused(nothing_enqueued()),
            _ => SentFileState::Undecided,
        };
    };
    match row.never_came() {
        Some(failure) => SentFileState::Refused(failure),
        None => SentFileState::Queued,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::test_ctx;
    use crate::ledger::{JobEvent, JobKind, Ledger, NewJob};
    use crate::server_fns::download::test_support::item;
    use shared::download::{
        DownloadProgress, DownloadQuery, DownloadState, DownloadableItem, JobSlot,
    };
    use shared::failure::{FailureCode, RetryAdvice};
    use soulbeet::ImportMode;

    async fn sends(ledger: &Ledger, folder: &str, job: &str, items: &[DownloadableItem]) {
        let picked = (0..).zip(items.iter().cloned()).collect();
        let job = NewJob {
            id: job.into(),
            user: test_ctx("alice").id(),
            folder_id: folder.into(),
            kind: JobKind::Track,
            wanted: DownloadQuery::new(vec![]),
            import_mode: ImportMode::Singleton,
            state: JobState::Queued,
            search_id: Some("s1".into()),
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
        assert_eq!(states[2], SentFileState::Refused(gone));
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

        for (user, search) in [("bob", "s1"), ("alice", "s2")] {
            let nothing = vec![SentFileState::Unknown; files.len()];
            assert_eq!(ask(user, search).await, nothing, "{user} {search}");
        }
    }
}
