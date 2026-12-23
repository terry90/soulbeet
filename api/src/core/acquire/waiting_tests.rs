//! A song that waits for a source is downloaded once, whoever picks one and however often.

use super::*;
use crate::auth::UserId;
use crate::core::jobs::test_support::{choosing_track_job, search_of, view_of};
use crate::core::{test_ctx, waiting};
use crate::ledger::{JobEvent, NewSearch};
use crate::server_fns::download::test_support::{
    group, item, track, ScriptedOutcome, StubBackend, StubBackends,
};
use shared::download::{DownloadProgress, DownloadQuery, JobSlot};
use shared::failure::{FailureCode, RetryAdvice};
use sqlx::SqlitePool;

/// Nothing real answers to it, so what watches a download waits.
const BACKEND: &str = "waiting-test";

struct Asked {
    db: SqlitePool,
    ledger: Ledger,
    folder: Folder,
    dir: tempfile::TempDir,
    stub: Arc<StubBackend>,
}

fn salt_choir() -> DownloadQuery {
    DownloadQuery::new(vec![track("Nora Vance", "Salt Choir")])
}

/// The song as `source` offers it.
fn file(source: &str) -> DownloadableItem {
    DownloadableItem {
        artist: "Nora Vance".into(),
        backend: BACKEND.into(),
        ..item(
            source,
            "Salt Choir",
            &format!("{source}/01 - Salt Choir.flac"),
        )
    }
}

impl Asked {
    async fn with(script: Vec<ScriptedOutcome>) -> Self {
        let db = crate::db::test_db::migrated().await;
        let dir = tempfile::tempdir().unwrap();
        let folder = Folder {
            id: crate::core::folder_of(&db, "alice").await,
            user_id: "alice".into(),
            name: "f".into(),
            path: dir.path().to_string_lossy().into_owned(),
        };
        let ledger = Ledger::start(db.clone());
        let stub = StubBackend::new(script);
        Self {
            db,
            ledger,
            folder,
            dir,
            stub,
        }
    }

    async fn search(&self, id: &str, wanted: &DownloadQuery) {
        let search = NewSearch {
            id: id.into(),
            user: UserId::new("alice"),
            backend: None,
            query: wanted.clone(),
            spec: None,
        };
        self.ledger.record_search(search).await.unwrap();
        let found = ["peer_a", "peer_b", "peer_c"];
        let found = found.map(|source| group(source, vec![file(source)], 0.4));
        let stored = self.ledger.store_candidates(id, found.to_vec()).await;
        stored.unwrap();
    }

    /// Asked for in an app, and nobody is sure of a source.
    async fn waits(&self, job: &str, search: &str, wanted: DownloadQuery) {
        self.search(search, &wanted).await;
        let new = NewJob {
            id: job.into(),
            user: UserId::new("alice"),
            folder_id: self.folder.id.clone(),
            kind: JobKind::of(&wanted),
            wanted,
            import_mode: soulbeet::ImportMode::Singleton,
            state: JobState::Searching,
            search_id: Some(search.into()),
            picked: vec![],
            options: None,
        };
        self.ledger.create(new, None).await.unwrap();
        (self.ledger).record(JobEvent::NeedsSourceChoice { job: job.into() });
    }

    async fn pick(&self, search: &str, source: &str) -> EnqueueStatus {
        let ctx = test_ctx("alice");
        let backends = StubBackends::default().with(BACKEND, self.stub.clone());
        let answers = download_with(
            &self.ledger,
            &ctx,
            &self.folder,
            vec![file(source)],
            BeetsAlbumMode::Auto,
            std::future::ready(LossyFallback::default()),
            std::future::ready(None),
            sources::owned_search(&self.db, &ctx, search),
            &backends,
        );
        let mut answers = answers.await.unwrap();
        assert_eq!(answers.len(), 1);
        answers.remove(0).status
    }

    async fn list(&self) -> Vec<String> {
        let listed = waiting::list(&self.db, &self.ledger, &test_ctx("alice")).await;
        let jobs = listed.unwrap().into_iter().map(|request| request.job_id);
        jobs.collect()
    }

    async fn jobs(&self) -> i64 {
        let count = sqlx::query_scalar("SELECT COUNT(*) FROM jobs");
        count.fetch_one(&self.db).await.unwrap()
    }

    /// The source of the job is gone, and no other one took its place.
    async fn fails(&self, job: &str, source: &str) {
        let gone = Failure::new(
            FailureCode::TransferRejectedNotShared,
            Stage::Transfer,
            RetryAdvice::OtherSource,
            "File not shared.",
        );
        let slot = JobSlot {
            job: job.into(),
            slot: 0,
        };
        let file = file(source).id;
        let row = DownloadProgress::failed("t".into(), source.into(), file, gone).with_job(slot);
        self.ledger.record(JobEvent::Slots {
            state: JobState::Failed,
            rows: vec![row],
        });
        self.ledger.settled().await;
    }
}

#[tokio::test]
async fn two_clients_that_pick_at_once_download_the_song_once() {
    let asked = Asked::with(vec![ScriptedOutcome::Enqueued, ScriptedOutcome::Enqueued]).await;
    asked.waits("j1", "s1", salt_choir()).await;
    let (one, two) = tokio::join!(asked.pick("s1", "peer_a"), asked.pick("s1", "peer_b"));
    let answers = [&one, &two];
    let is = |status: EnqueueStatus| answers.iter().filter(|answer| ***answer == status).count();
    assert_eq!(is(EnqueueStatus::Enqueued), 1, "{answers:?}");
    assert_eq!(is(EnqueueStatus::AlreadyRunning), 1, "{answers:?}");
    assert_eq!(asked.stub.requests().len(), 1);
    assert_eq!(asked.jobs().await, 1);
    assert!(asked.list().await.is_empty(), "its source is on its way");
}

#[tokio::test]
async fn a_pick_from_a_search_of_its_own_answers_the_same_song() {
    let asked = Asked::with(vec![ScriptedOutcome::Enqueued, ScriptedOutcome::Enqueued]).await;
    asked.waits("j1", "s1", salt_choir()).await;
    asked.search("s2", &salt_choir()).await;
    assert_eq!(asked.pick("s2", "peer_c").await, EnqueueStatus::Enqueued);
    assert!(asked.list().await.is_empty());
    assert_eq!(
        asked.pick("s1", "peer_a").await,
        EnqueueStatus::AlreadyRunning
    );
    assert_eq!(asked.stub.requests().len(), 1);
    assert_eq!(asked.jobs().await, 1);
}

#[tokio::test]
async fn a_song_waits_again_when_its_source_fails_and_takes_another_one() {
    let asked = Asked::with(vec![ScriptedOutcome::Enqueued, ScriptedOutcome::Enqueued]).await;
    asked.waits("j1", "s1", salt_choir()).await;
    assert_eq!(asked.pick("s1", "peer_a").await, EnqueueStatus::Enqueued);
    asked.fails("j1", "peer_a").await;
    assert_eq!(asked.list().await, ["j1"], "nothing came of it");
    assert_eq!(asked.pick("s1", "peer_b").await, EnqueueStatus::Enqueued);
    assert!(asked.list().await.is_empty());
    assert_eq!(asked.jobs().await, 1, "it is still the same request");
}

#[tokio::test]
async fn a_download_nobody_had_to_choose_for_is_no_request_that_waits() {
    let asked = Asked::with(vec![ScriptedOutcome::Enqueued, ScriptedOutcome::Enqueued]).await;
    asked.search("s1", &salt_choir()).await;
    assert_eq!(asked.pick("s1", "peer_a").await, EnqueueStatus::Enqueued);
    // As before: only a choice is made once.
    assert_eq!(asked.pick("s1", "peer_b").await, EnqueueStatus::Enqueued);
    assert_eq!(asked.jobs().await, 2);
    assert!(asked.list().await.is_empty());
}

#[tokio::test]
async fn a_song_asked_for_twice_waits_once_and_its_last_word_counts() {
    let asked = Asked::with(vec![ScriptedOutcome::Enqueued]).await;
    asked.waits("j1", "s1", salt_choir()).await;
    asked.waits("j2", "s2", salt_choir()).await;
    let other = DownloadQuery::new(vec![track("Nora Vance", "Slow Harbor")]);
    asked.waits("j3", "s3", other).await;
    assert_eq!(asked.list().await, ["j3", "j2"]);
    let ctx = test_ctx("alice");
    waiting::dismiss(&asked.db, &asked.ledger, &ctx, "j2")
        .await
        .unwrap();
    assert_eq!(
        asked.list().await,
        ["j3"],
        "the first try does not come back"
    );
    waiting::dismiss(&asked.db, &asked.ledger, &ctx, "j2")
        .await
        .unwrap();
    // Nobody sees or changes what waits for somebody else.
    crate::core::folder_of(&asked.db, "bob").await;
    let bob = test_ctx("bob");
    let theirs = waiting::list(&asked.db, &asked.ledger, &bob).await.unwrap();
    assert!(theirs.is_empty());
    waiting::dismiss(&asked.db, &asked.ledger, &bob, "j3")
        .await
        .unwrap();
    assert_eq!(asked.list().await, ["j3"]);
    assert!(asked.dir.path().exists());
}

#[tokio::test]
async fn what_was_found_is_there_until_a_source_is_picked_or_its_search_is_over() {
    let asked = Asked::with(vec![ScriptedOutcome::Enqueued]).await;
    asked.waits("j1", "s1", salt_choir()).await;
    let ctx = test_ctx("alice");
    let found = waiting::sources(&asked.db, &asked.ledger, &ctx, "j1").await;
    let found = found.unwrap().expect("it waits");
    assert_eq!((found.search_id.as_str(), found.groups.len()), ("s1", 3));
    sqlx::query("UPDATE searches SET expires_at = 1")
        .execute(&asked.db)
        .await
        .unwrap();
    let found = waiting::sources(&asked.db, &asked.ledger, &ctx, "j1").await;
    assert_eq!(found.unwrap(), None);
    assert!(
        asked.list().await.is_empty(),
        "there is nothing left to pick from"
    );
}

#[tokio::test]
async fn a_song_of_an_imported_playlist_takes_one_source_and_stays_in_its_playlist() {
    let (acquire, _effects) = Acquire::for_alice().await;
    let job = choosing_track_job(&acquire).await;
    sqlx::query("UPDATE batches SET origin = 'import'")
        .execute(&acquire.db)
        .await
        .unwrap();
    let ctx = test_ctx("alice");
    let listed = waiting::list(&acquire.db, &acquire.ledger, &ctx)
        .await
        .unwrap();
    assert!(matches!(&listed[..], [song] if song.job_id == job && song.from_playlist));
    let search = search_of(&acquire, &job).await;
    let search = sources::owned_search(&acquire.db, &ctx, &search)
        .await
        .unwrap();
    let items = &search.candidates.as_ref().unwrap()[0].items;
    let answer = for_playlist_song(&acquire, &ctx, &search, items)
        .await
        .unwrap();
    assert_eq!(answer.unwrap()[0].status, EnqueueStatus::Enqueued);
    assert_ne!(
        view_of(&acquire, &job).await.job.state,
        JobState::NeedsSourceChoice
    );
    let again = for_playlist_song(&acquire, &ctx, &search, items)
        .await
        .unwrap();
    assert!(again.is_none(), "no song waits for it any more");
    let claim = (acquire.ledger)
        .claim_source_choice(
            &ctx.id(),
            &search.id,
            "f",
            &search.query,
            numbered(items.clone()),
            None,
        )
        .await
        .unwrap();
    assert_eq!((claim.job, claim.on_their_way), (None, vec![0]));
}

#[tokio::test]
async fn an_assistant_keeps_its_own_choices() {
    let (acquire, _effects) = Acquire::for_alice().await;
    choosing_track_job(&acquire).await;
    let listed = waiting::list(&acquire.db, &acquire.ledger, &test_ctx("alice")).await;
    assert!(listed.unwrap().is_empty());
}
