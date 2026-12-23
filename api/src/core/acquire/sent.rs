//! What became of files a client sent for download, when it never got the answer.

use crate::auth::UserCtx;
use crate::core::database_failure;
use crate::ledger::store::{self, SentSlot};
use crate::ledger::JobState;
use crate::server_fns::download::enqueue::{is_already_in_slskd, nothing_enqueued};
use shared::download::{DownloadProgress, RequestEnd, SentFile, SentFileState, MAX_SENT_FILES};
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
    // One that ended may have been sent again from another search since, by another device.
    let may_go_on = |slot: &SentSlot| was_dropped(slot) || is_lost(&state_of(slot));
    let open: Vec<&SentFile> = (files.iter())
        .filter(|file| of(&slots, file).is_some_and(may_go_on))
        .collect();
    let newest = match open.is_empty() {
        true => Vec::new(),
        false => store::slots_with(db, &ctx.id(), &open)
            .await
            .map_err(|e| database_failure(Stage::Enqueue, e))?,
    };
    let state = |file: &SentFile| {
        let Some(slot) = of(&slots, file) else {
            return SentFileState::Unknown;
        };
        let newest = of(&newest, file).map(state_of);
        match was_dropped(slot) {
            true => newest
                .filter(is_lost)
                .unwrap_or(SentFileState::AlreadyRunning),
            false => newest.unwrap_or_else(|| state_of(slot)),
        }
    };
    Ok(files.iter().map(state).collect())
}

/// Nothing comes of it through Soulbeet.
fn is_lost(state: &SentFileState) -> bool {
    matches!(
        state,
        SentFileState::Refused(_) | SentFileState::AlreadyInFlight
    )
}

/// The newest of `slots` that took `file`.
fn of<'a>(slots: &'a [SentSlot], file: &SentFile) -> Option<&'a SentSlot> {
    (slots.iter()).find(|slot| slot.item.source == file.source && slot.item.id == file.item)
}

fn state_of(slot: &SentSlot) -> SentFileState {
    let end = slot.row.as_ref().map(DownloadProgress::request_end);
    match (slot.state, end) {
        (JobState::Done, _) | (_, Some(RequestEnd::Here)) => SentFileState::Queued,
        // The listener discarded it in Transfers.
        (JobState::Dismissed, _) => SentFileState::Refused(Failure::new(
            FailureCode::TransferCancelled,
            Stage::Transfer,
            RetryAdvice::NotRetryable,
            "Discarded",
        )),
        (state, end) if state.is_terminal() => {
            let failure = match end {
                Some(RequestEnd::WontCome(failure)) => Some(failure),
                _ => slot.row.as_ref().and_then(|row| row.failure.clone()),
            };
            match failure {
                Some(failure) if is_already_in_slskd(&failure) => SentFileState::AlreadyInFlight,
                failure => SentFileState::Refused(failure.unwrap_or_else(nothing_enqueued)),
            }
        }
        (_, Some(RequestEnd::OnItsWay)) => SentFileState::Queued,
        // The next source may still be tried.
        _ => SentFileState::Undecided,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::test_ctx;
    use crate::ledger::{JobEvent, JobKind, Ledger, NewJob};
    use crate::server_fns::download::enqueue::already_in_slskd;
    use crate::server_fns::download::test_support::{group, item};
    use shared::download::{
        DownloadProgress, DownloadQuery, DownloadState, DownloadableItem, IndexState, JobSlot,
        SkipKind,
    };
    use shared::failure::{Cause, Service};
    use shared::source_pick::{song_key, SentRecord, SongAnswer, SongState, SourcePick};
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
        let kept = DownloadProgress {
            retryable: true,
            ..row_of(0).failed_with(import_failure(code))
        };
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

    /// Where a page shows the only file it found, as `record` knows it.
    fn shown(file: &DownloadableItem, record: &SentRecord) -> SongState {
        let page = SourcePick::with_found("s1", vec![group("peer", vec![file.clone()], 1.0)]);
        page.view(record, 0).cards[0].songs[0].state
    }

    /// The file is sent, and `answer` comes back.
    fn sent(file: &DownloadableItem, answer: Option<Failure>) -> SentRecord {
        let mut record = SentRecord::default();
        let mut page = SourcePick::with_found("s1", vec![group("peer", vec![file.clone()], 1.0)]);
        page.toggle_song(&record, &song_key(file));
        let requests = page.send_ticked(&mut record, 0, []);
        record.answered(&requests[0], Err(answer), 0);
        record
    }

    #[tokio::test]
    async fn the_server_and_every_page_say_the_same_of_each_row() {
        use DownloadState as State;
        use JobState::{Done, Downloading, Failed, Importing, Indexing, NeedsDecision};
        type Ends = fn(DownloadProgress) -> DownloadProgress;
        const COMES: bool = true;
        const LOST: bool = false;
        let rows: [(JobState, Ends, bool); 22] = [
            // On its way.
            (Downloading, |row| row, COMES),
            (Downloading, |row| row.with_state(State::InProgress), COMES),
            (Importing, |row| row.with_state(State::Completed), COMES),
            (
                Importing,
                |row| row.with_state(State::ImportQueued(2)),
                COMES,
            ),
            (Importing, |row| row.with_state(State::Importing), COMES),
            (NeedsDecision, |row| kept(no_match(row)), COMES),
            (NeedsDecision, |row| kept(not_added(row)), COMES),
            // Here.
            (Done, |row| row.with_state(State::Imported), COMES),
            (Indexing, |row| imported(row, IndexState::Waiting), COMES),
            (Done, |row| imported(row, IndexState::Listed), COMES),
            (Failed, |row| imported(row, not_listed()), COMES),
            (
                Done,
                |row| {
                    row.with_state(State::Imported)
                        .with_failure(import_failure(FailureCode::ImportFilesGone))
                },
                COMES,
            ),
            (
                Failed,
                |row| skipped_as(row, SkipKind::AlreadyInLibrary),
                COMES,
            ),
            (
                NeedsDecision,
                |row| kept(skipped_as(row, SkipKind::AlreadyInLibrary)),
                COMES,
            ),
            // Every other end.
            (
                Failed,
                |row| skipped_as(row, SkipKind::NothingToImport),
                LOST,
            ),
            (Failed, no_match, LOST),
            (Failed, |row| row.with_state(State::ImportSkipped), LOST),
            (Failed, not_added, LOST),
            (
                Failed,
                |row| {
                    let gone = Failure::new(
                        FailureCode::PeerOffline,
                        Stage::Transfer,
                        RetryAdvice::OtherSource,
                        "Peer offline.",
                    );
                    row.failed_with(gone)
                },
                LOST,
            ),
            (
                Failed,
                |row| row.with_state(State::Failed("Per-track timeout".into())),
                LOST,
            ),
            (
                JobState::Cancelled,
                |row| row.with_state(State::Cancelled),
                LOST,
            ),
            (JobState::Dismissed, not_added, LOST),
        ];
        let db = crate::db::test_db::migrated().await;
        let folder = crate::core::folder_of(&db, "alice").await;
        let ledger = Ledger::start(db.clone());
        let files: Vec<DownloadableItem> = (0..rows.len())
            .map(|n| item("peer", &format!("Song {n}"), &format!("{n}.flac")))
            .collect();
        sends(&ledger, &folder, "j1", &files).await;
        for ((slot, file), (state, ends, comes)) in (0..).zip(&files).zip(rows) {
            let row = ends(row("j1", slot, file));
            ledger.record(JobEvent::Slots {
                state,
                rows: vec![row.clone()],
            });
            ledger.settled().await;
            let sent_file = SentFile {
                source: file.source.clone(),
                item: file.id.clone(),
            };
            let asked = std::slice::from_ref(&sent_file);
            let said = states_of_sent(&db, &test_ctx("alice"), "s1", asked).await;

            let at_first = [
                sent(file, None),
                sent(file, Some(import_failure(FailureCode::EnqueueFailed))),
            ];
            let state = match comes {
                COMES => SongState::Answered(SongAnswer::Queued),
                LOST => SongState::Box { ticked: false },
            };
            let mut told = at_first[0].clone();
            let questions = told.ask(10_000);
            told.told(&questions[0], &said.unwrap(), 10_000);
            assert_eq!(shown(file, &told), state, "the server says: {row:?}");
            for mut record in at_first.into_iter().chain([told]) {
                record.compare_with_transfers([&row], 11_000);
                assert_eq!(shown(file, &record), state, "Transfers shows: {row:?}");
                let before = record.clone();
                assert!(!record.compare_with_transfers([&row], 12_000), "{row:?}");
                assert_eq!(record, before);
            }
        }
    }

    fn skipped_as(row: DownloadProgress, skip: SkipKind) -> DownloadProgress {
        DownloadProgress {
            skip: Some(skip),
            ..row
                .with_state(DownloadState::ImportSkipped)
                .with_failure(import_failure(FailureCode::ImportNoMatch))
        }
    }

    fn no_match(row: DownloadProgress) -> DownloadProgress {
        skipped_as(row, SkipKind::NoMatch { candidates: None })
    }

    fn not_added(row: DownloadProgress) -> DownloadProgress {
        row.failed_with(import_failure(FailureCode::ImportBeetsFailed))
    }

    /// The server still has its files.
    fn kept(row: DownloadProgress) -> DownloadProgress {
        DownloadProgress {
            retryable: true,
            ..row
        }
    }

    fn imported(row: DownloadProgress, index: IndexState) -> DownloadProgress {
        DownloadProgress {
            index: Some(index),
            ..row.with_state(DownloadState::Imported)
        }
    }

    fn not_listed() -> IndexState {
        IndexState::Failed(import_failure(FailureCode::ImportBeetsFailed))
    }

    #[tokio::test]
    async fn a_file_that_failed_goes_the_way_of_its_newest_request() {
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
        let lost = |job| not_added(row(job, 0, &file));
        sends_from(&ledger, &folder, "older", "s0", files).await;
        slots(JobState::Downloading, row("older", 0, &file));
        sends(&ledger, &folder, "j1", files).await;
        slots(JobState::Failed, lost("j1"));
        ledger.settled().await;
        let code = Err(FailureCode::ImportBeetsFailed);
        assert_eq!(code_of(&db, &file).await, code, "an older one says nothing");

        // Another device sent it again.
        sends_from(&ledger, &folder, "newer", "s2", files).await;
        slots(JobState::Downloading, row("newer", 0, &file));
        ledger.settled().await;
        assert_eq!(code_of(&db, &file).await, Ok(SentFileState::Queued));
        slots(JobState::Failed, lost("newer"));
        ledger.settled().await;
        assert_eq!(code_of(&db, &file).await, code);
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
