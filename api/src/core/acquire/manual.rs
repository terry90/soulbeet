//! The hand-picked download.

use crate::auth::UserCtx;
use crate::config::{BeetsAlbumMode, CONFIG};
use crate::core::jobs::retry::queue_pick;
use crate::core::jobs::runner::{Acquire, ACQUIRE};
use crate::core::sources;
use crate::core::waiting::ONE_AT_A_TIME;
use crate::core::{backend_unavailable, database_failure};
use crate::ledger::store::StoredSearch;
use crate::ledger::{BatchOrigin, DuplicateRule, JobKind, JobState, Ledger, NewJob, LEDGER};
use crate::models::folder::Folder;
use crate::models::user_settings::LossyFallback;
use crate::server_fns::download::failover::MAX_SOURCES_PER_TRACK;
use crate::services::{Backends, Registry};
use shared::backends::delivery;
use shared::download::{DirectSearchScope, DownloadableItem, EnqueueStatus, QueuedDownload};
use shared::failure::{Failure, Stage};
use soulbeet::DownloadBackend;
use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;

use super::{
    alternates_from, backend_of, catalog_expected_durations, manual_batch_label, numbered,
    prepare_target, queue_and_watch_with_policy, request_stopped, Acquisition, NewBatch,
};

/// Expected album track count from the stored search: uses hydrated `search.query.tracks` first,
/// falling back to `expected_count` on stored candidates if the query tracklist is empty.
fn expected_album_tracks(search: &StoredSearch) -> Option<usize> {
    if search.query.tracks.len() > 1 {
        return Some(search.query.tracks.len());
    }
    if search.query.tracks.is_empty() {
        return search
            .candidates
            .as_deref()
            .unwrap_or_default()
            .iter()
            .filter_map(|g| g.expected_count.filter(|&n| n > 1))
            .max()
            .map(|n| n as usize);
    }
    None
}

/// Whether a manual pick selected a strict subset of a multi-track album search.
fn is_partial_album_pick(picked_count: usize, search: &StoredSearch) -> bool {
    expected_album_tracks(search).is_some_and(|expected| picked_count < expected)
}

/// `items` with each file from each source once, in their order: a search
/// can list a file twice, and one file is one slot.
fn distinct(items: Vec<DownloadableItem>) -> Vec<DownloadableItem> {
    let mut seen = std::collections::HashSet::new();
    items
        .into_iter()
        .filter(|item| seen.insert((item.source.clone(), item.id.clone())))
        .collect()
}

/// A hand-picked download of `items` into `folder` from `ctx`'s search
/// `search_id`, from the backend the items name. It continues the job
/// waiting for a source from that search, else starts one, and the search's
/// other candidates stand by as alternates.
pub async fn download(
    ctx: &UserCtx,
    folder: &Folder,
    items: Vec<DownloadableItem>,
    search_id: &str,
) -> Result<Vec<QueuedDownload>, Failure> {
    let search = sources::owned_search(&crate::db::DB, ctx, search_id).await;
    if let Ok(search) = &search {
        if let Some(answers) = for_playlist_song(&ACQUIRE, ctx, search, &items).await? {
            return Ok(answers);
        }
    }
    download_with(
        &LEDGER,
        ctx,
        folder,
        items,
        CONFIG.beets_album_mode(),
        async {
            crate::core::settings::get(ctx)
                .await
                .map(|s| s.lossy_fallback)
                .unwrap_or_default()
        },
        crate::importer_health::blocking_failure(),
        std::future::ready(search),
        &Registry,
    )
    .await
}

/// `download`, given the ledger, album-mode policy, lossy-fallback policy, the importer's gate,
/// the search lookup and where backends are looked up. Each step runs only once the steps before
/// it passed: the gate, then the search, then the target folder, then the backend the items name.
/// A file named twice is one slot, a request naming none makes no job, and files of more than one
/// backend are refused. From the job on it runs as its own task, so a client that disconnects
/// cannot leave a job its enqueue never ran for.
#[allow(clippy::too_many_arguments)]
async fn download_with(
    ledger: &Ledger,
    ctx: &UserCtx,
    folder: &Folder,
    items: Vec<DownloadableItem>,
    album_mode: BeetsAlbumMode,
    lossy_fallback: impl Future<Output = LossyFallback>,
    gate: impl Future<Output = Option<Failure>>,
    search: impl Future<Output = Result<StoredSearch, Failure>>,
    backends: &dyn Backends,
) -> Result<Vec<QueuedDownload>, Failure> {
    if let Some(failure) = gate.await {
        return Err(failure);
    }
    let search = search.await?;
    let target = prepare_target(folder).await?;
    let items = distinct(items);
    if items.is_empty() {
        return Ok(Vec::new());
    }
    let routed = backend_of(&items)?.to_string();
    let backend = backends
        .get(&routed)
        .await
        .map_err(|e| backend_unavailable(Stage::Enqueue, &e))?;
    let lossy_fallback = lossy_fallback.await;
    tokio::spawn(start_manual(
        ledger.clone(),
        ctx.clone(),
        folder.id.clone(),
        search,
        target,
        (routed, backend),
        items,
        album_mode,
        lossy_fallback,
    ))
    .await
    .map_err(|e| request_stopped(&e))?
}

/// The job of a hand-picked download of `items` into `folder_id`, stored
/// with its slots: the one waiting for a source from `search`, else a new
/// one. Then its files are enqueued and watched on the backend `routed`
/// gives with the id it is registered under.
#[allow(clippy::too_many_arguments)]
async fn start_manual(
    ledger: Ledger,
    ctx: UserCtx,
    folder_id: String,
    search: StoredSearch,
    target: PathBuf,
    routed: (String, Arc<dyn DownloadBackend>),
    items: Vec<DownloadableItem>,
    album_mode: BeetsAlbumMode,
    lossy_fallback: LossyFallback,
) -> Result<Vec<QueuedDownload>, Failure> {
    let (routed, backend) = routed;
    let asked = numbered(items.clone());
    let expected_durations = catalog_expected_durations(&asked, &search.query);
    let partial_album = is_partial_album_pick(items.len(), &search);
    let album = (search.query.whole_album(items.len())).filter(|_| !partial_album);
    // Picking a strict subset of a multi-track album search (including when claiming a
    // NeedsSourceChoice album job) imports as singletons in auto mode so beets does not
    // skip missing tracks or trigger destructive album replacement. A whole album after such a
    // subset came to nothing is an album again.
    let override_import_mode = match partial_album {
        true => (album_mode == BeetsAlbumMode::Auto).then_some(soulbeet::ImportMode::Singleton),
        false => (album.as_ref()).map(|_| album_mode.import_mode_for(JobKind::Album)),
    };
    let one_pick = ONE_AT_A_TIME.lock().await;
    let claim = ledger
        .claim_source_choice(
            &ctx.id(),
            &search.id,
            &folder_id,
            &search.query,
            asked.clone(),
            override_import_mode,
        )
        .await
        .map_err(|e| database_failure(Stage::Enqueue, e))?;
    let (gone, picked): (Vec<_>, Vec<_>) =
        (asked.into_iter()).partition(|(slot, _)| claim.on_their_way.contains(slot));
    let running = running_already(gone.into_iter().map(|(_, item)| item));
    if picked.is_empty() {
        return Ok(running);
    }
    let items: Vec<DownloadableItem> = picked.iter().map(|(_, item)| item.clone()).collect();
    let (job, import_mode) = match claim.job {
        Some(claimed) => (claimed.id, claimed.import_mode),
        None => {
            let same_folder_pick = picked.len() > 1
                && match search.candidates.as_deref() {
                    Some(groups) => groups.iter().any(|group| {
                        !group.group_id.trim().is_empty()
                            && picked.iter().all(|(_, item)| {
                                group.items.iter().any(|candidate| {
                                    candidate.source == item.source && candidate.id == item.id
                                })
                            })
                    }),
                    None => picked.first().is_some_and(|(_, first)| {
                        !first.album.is_empty()
                            && picked.iter().all(|(_, item)| {
                                item.source == first.source && item.album == first.album
                            })
                    }),
                };
            let kind = match search.query.direct.as_ref() {
                Some(direct)
                    if direct.scope == DirectSearchScope::Folders && same_folder_pick =>
                {
                    JobKind::Album
                }
                Some(_) => JobKind::Track,
                None => JobKind::of(&search.query),
            };
            let import_kind = if partial_album {
                JobKind::Track
            } else {
                kind
            };
            let (id, import_mode) = (
                uuid::Uuid::new_v4().to_string(),
                album_mode.import_mode_for(import_kind),
            );
            ledger
                .create(
                    NewJob {
                        id: id.clone(),
                        user: ctx.id(),
                        folder_id,
                        kind,
                        wanted: search.query,
                        import_mode,
                        state: JobState::Queued,
                        search_id: Some(search.id),
                        picked: picked.clone(),
                        options: None,
                    },
                    None,
                )
                .await
                .map_err(|e| database_failure(Stage::Enqueue, e))?;
            (id, import_mode)
        }
    };
    drop(one_pick);

    let alternates = alternates_from(search.candidates.as_deref().unwrap_or_default(), &items);
    let duplicates = DuplicateRule::Guarded.for_delivery(delivery(&routed));
    let fresh = NewBatch {
        batch_id: uuid::Uuid::new_v4().to_string(),
        label: manual_batch_label(&items),
        album,
        backend: routed,
        target,
        import_mode,
        duplicates,
        verify_policy: soulbeet::VerifyPolicy::Standard,
    };
    let acquisition = Acquisition {
        job,
        items: picked,
        alternates,
        max_sources: MAX_SOURCES_PER_TRACK,
    };
    let mut answers = queue_and_watch_with_policy(
        ledger,
        ctx,
        backend,
        fresh.into(),
        acquisition,
        expected_durations,
        lossy_fallback,
    )
    .await?;
    answers.extend(running);
    Ok(answers)
}

/// The answer for songs another pick of their listener sent for first.
fn running_already(items: impl Iterator<Item = DownloadableItem>) -> Vec<QueuedDownload> {
    items
        .map(|item| answer_for(item, EnqueueStatus::AlreadyRunning))
        .collect()
}

fn answer_for(item: DownloadableItem, status: EnqueueStatus) -> QueuedDownload {
    QueuedDownload {
        id: item.id.clone(),
        source: item.source,
        item: item.id,
        size: item.size.unwrap_or(0),
        status,
    }
}

/// Gives a pick to the song of an imported playlist that waits for it, which its own runner sends
/// for. None when no such song waits.
async fn for_playlist_song(
    acquire: &Arc<Acquire>,
    ctx: &UserCtx,
    search: &StoredSearch,
    items: &[DownloadableItem],
) -> Result<Option<Vec<QueuedDownload>>, Failure> {
    let [item] = items else { return Ok(None) };
    let song = (crate::core::waiting::waiting_jobs(&acquire.db, &acquire.ledger, ctx).await?)
        .into_iter()
        .find(|job| {
            let is_of_search = job.search_id.as_ref() == Some(&search.id);
            job.origin == BatchOrigin::Import && (is_of_search || job.is_for(&search.query))
        });
    let Some(song) = song else { return Ok(None) };
    let status = match queue_pick(acquire, ctx, &song.id, &search.id, item.clone()).await? {
        true => EnqueueStatus::Enqueued,
        false => EnqueueStatus::AlreadyRunning,
    };
    Ok(Some(vec![answer_for(item.clone(), status)]))
}

#[cfg(test)]
#[path = "waiting_tests.rs"]
mod waiting_tests;

#[cfg(test)]
mod tests {
    use super::super::test_support::own_ctx;
    use super::*;
    use crate::auth::UserId;
    use crate::core::test_ctx;
    use crate::ledger::NewSearch;
    use crate::server_fns::download::test_support::{
        group, item, item_on, key, ScriptedOutcome, StubBackend, StubBackends,
    };
    use crate::services::{BackendLookupError, DEFAULT_DOWNLOAD_BACKEND};
    use crate::transfer_registry::{BatchRef, TransferOwner, TransferRegistry};
    use shared::download::{DownloadQuery, JobSlot};
    use shared::failure::{FailureCode, RetryAdvice};
    use soulbeet::ImportMode;

    fn folder_at(path: &std::path::Path) -> Folder {
        Folder {
            id: "f1".into(),
            user_id: "user-a".into(),
            name: "Music".into(),
            path: path.to_string_lossy().into_owned(),
        }
    }

    #[tokio::test]
    async fn a_download_checks_the_importer_then_the_search_then_the_folder_then_the_backend() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("music");
        std::fs::write(&file, b"").unwrap();
        let unwritable = folder_at(&file.join("Come Over"));
        let items = || vec![item("peer_a", "One", "01.flac")];
        let importer = Failure::new(
            FailureCode::ImporterBroken,
            Stage::Import,
            RetryAdvice::NeedsUser,
            "No metadata source plugin loaded",
        );
        let stored = || StoredSearch {
            id: "s1".into(),
            backend: Some("slskd".into()),
            query: DownloadQuery::new(vec![]),
            candidates: None,
            expires_at: i64::MAX,
            spec: None,
            stats: None,
            failure: None,
        };
        let ledger = Ledger::recording().0;
        let unreached = StubBackends::default();

        let gated = download_with(
            &ledger,
            &own_ctx(),
            &unwritable,
            items(),
            BeetsAlbumMode::Auto,
            std::future::ready(LossyFallback::default()),
            std::future::ready(Some(importer.clone())),
            std::future::ready(Err(sources::search_not_found())),
            &unreached,
        )
        .await
        .unwrap_err();
        assert_eq!(gated, importer);

        let no_search = download_with(
            &ledger,
            &own_ctx(),
            &unwritable,
            items(),
            BeetsAlbumMode::Auto,
            std::future::ready(LossyFallback::default()),
            std::future::ready(None),
            std::future::ready(Err(sources::search_not_found())),
            &unreached,
        )
        .await
        .unwrap_err();
        assert_eq!(no_search, sources::search_not_found());

        let unwritable_target = download_with(
            &ledger,
            &own_ctx(),
            &unwritable,
            items(),
            BeetsAlbumMode::Auto,
            std::future::ready(LossyFallback::default()),
            std::future::ready(None),
            std::future::ready(Ok(stored())),
            &unreached,
        )
        .await
        .unwrap_err();
        assert_eq!(unwritable_target.code, FailureCode::ImportTargetUnwritable);
        assert!(unreached.asked().is_empty());

        let unknown = BackendLookupError::Unknown("nicotine".into());
        let missing = StubBackends::default();
        missing.fail(DEFAULT_DOWNLOAD_BACKEND, unknown.clone());
        let no_backend = download_with(
            &ledger,
            &own_ctx(),
            &folder_at(&dir.path().join("library")),
            items(),
            BeetsAlbumMode::Auto,
            std::future::ready(LossyFallback::default()),
            std::future::ready(None),
            std::future::ready(Ok(stored())),
            &missing,
        )
        .await
        .unwrap_err();
        assert_eq!(no_backend, backend_unavailable(Stage::Enqueue, &unknown));
    }

    /// `alice`'s folder `folder_id` at a new temporary directory.
    fn alices_folder(folder_id: String, dir: &tempfile::TempDir) -> Folder {
        Folder {
            id: folder_id,
            user_id: "alice".into(),
            name: "f".into(),
            path: dir.path().to_string_lossy().into_owned(),
        }
    }

    #[tokio::test]
    async fn a_pick_from_a_search_that_is_gone_is_refused_before_anything_downloads() {
        let db = crate::db::test_db::migrated().await;
        let folder_id = crate::core::folder_of(&db, "alice").await;
        let dir = tempfile::tempdir().unwrap();
        let folder = alices_folder(folder_id, &dir);
        let ledger = Ledger::start(db.clone());
        let unreached = StubBackends::default();
        let f = download_with(
            &ledger,
            &test_ctx("alice"),
            &folder,
            vec![item("peer_a", "One", "01.flac")],
            BeetsAlbumMode::Auto,
            std::future::ready(LossyFallback::default()),
            std::future::ready(None),
            sources::owned_search(&db, &test_ctx("alice"), "no-such-search"),
            &unreached,
        )
        .await
        .unwrap_err();
        assert_eq!(f, sources::search_not_found());
        assert!(unreached.asked().is_empty());
    }

    #[tokio::test]
    async fn a_pick_from_the_fallback_continues_its_job_with_the_searchs_other_sources() {
        let db = crate::db::test_db::migrated().await;
        let folder_id = crate::core::folder_of(&db, "alice").await;
        let dir = tempfile::tempdir().unwrap();
        let folder = alices_folder(folder_id.clone(), &dir);
        let ledger = Ledger::start(db.clone());
        let candidates = vec![
            group(
                "peer_a",
                vec![
                    item("peer_a", "One", "01.flac"),
                    item("peer_a", "Two", "02.flac"),
                ],
                0.5,
            ),
            group("peer_b", vec![item("peer_b", "Two", "b/02.flac")], 0.4),
        ];
        ledger
            .create(
                NewJob {
                    id: "j1".into(),
                    user: UserId::new("alice"),
                    folder_id,
                    wanted: DownloadQuery::new(vec![]),
                    import_mode: ImportMode::Singleton,
                    state: JobState::NeedsSourceChoice,
                    search_id: Some("s1".into()),
                    picked: vec![],
                    kind: JobKind::Track,
                    options: None,
                },
                Some(NewSearch {
                    id: "s1".into(),
                    user: UserId::new("alice"),
                    backend: None,
                    query: DownloadQuery::new(vec![]),
                    spec: None,
                }),
            )
            .await
            .unwrap();
        ledger.store_candidates("s1", candidates).await.unwrap();
        // Alice already downloads One into this folder, so Two joins that batch.
        let stub = StubBackend::new(vec![ScriptedOutcome::Enqueued]);
        let backend: Arc<dyn DownloadBackend> = stub.clone();
        let running = BatchRef::new(
            TransferOwner {
                user_id: UserId::new("alice"),
                batch_id: uuid::Uuid::new_v4().to_string(),
            },
            "Come Over".into(),
            dir.path().to_path_buf(),
            ImportMode::Singleton,
            DEFAULT_DOWNLOAD_BACKEND.to_string(),
        );
        TransferRegistry::global().claim(&[key(&backend, "peer_a", "01.flac")], &running);

        let ctx = test_ctx("alice");
        download_with(
            &ledger,
            &ctx,
            &folder,
            vec![
                item("peer_a", "One", "01.flac"),
                item("peer_a", "Two", "02.flac"),
            ],
            BeetsAlbumMode::Auto,
            std::future::ready(LossyFallback::default()),
            std::future::ready(None),
            sources::owned_search(&db, &ctx, "s1"),
            &StubBackends::default().with(DEFAULT_DOWNLOAD_BACKEND, stub),
        )
        .await
        .unwrap();
        ledger.settled().await;

        assert_eq!(
            crate::ledger::store::job_state(&db, "j1").await,
            Some(JobState::Downloading)
        );
        let joined = running.inbox.take();
        assert_eq!(
            joined
                .iter()
                .map(|s| (s.job.clone(), s.alternates.clone()))
                .collect::<Vec<_>>(),
            vec![(
                JobSlot {
                    job: "j1".into(),
                    slot: 1
                },
                vec![item("peer_b", "Two", "b/02.flac")]
            )]
        );
    }

    /// Alice's search `s1` and her folder, at `dir`.
    async fn alices_search(
        db: &sqlx::SqlitePool,
        ledger: &Ledger,
        dir: &tempfile::TempDir,
    ) -> Folder {
        let folder = alices_folder(crate::core::folder_of(db, "alice").await, dir);
        ledger
            .record_search(NewSearch {
                id: "s1".into(),
                user: UserId::new("alice"),
                backend: None,
                query: DownloadQuery::new(vec![]),
                spec: None,
            })
            .await
            .unwrap();
        folder
    }

    #[tokio::test]
    async fn a_file_named_twice_is_one_slot_and_a_request_naming_none_makes_no_job() {
        let db = crate::db::test_db::migrated().await;
        let dir = tempfile::tempdir().unwrap();
        let ledger = Ledger::start(db.clone());
        let folder = alices_search(&db, &ledger, &dir).await;
        // Refused, so no monitor starts.
        let stub = StubBackend::new(vec![ScriptedOutcome::Rejected]);
        let backends = StubBackends::default().with(DEFAULT_DOWNLOAD_BACKEND, stub.clone());
        let ctx = test_ctx("alice");
        let pick = |items: Vec<DownloadableItem>| {
            download_with(
                &ledger,
                &ctx,
                &folder,
                items,
                BeetsAlbumMode::Auto,
                std::future::ready(LossyFallback::default()),
                std::future::ready(None),
                sources::owned_search(&db, &ctx, "s1"),
                &backends,
            )
        };

        assert!(pick(vec![]).await.unwrap().is_empty());
        ledger.settled().await;
        let jobs: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM jobs")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(jobs, 0);

        let one = item("peer_a", "One", "01.flac");
        let _ = pick(vec![one.clone(), one]).await;
        ledger.settled().await;
        let slots: Vec<u32> = sqlx::query_scalar("SELECT slot FROM job_tracks")
            .fetch_all(&db)
            .await
            .unwrap();
        assert_eq!(slots, vec![0]);
        assert_eq!(stub.destinations().len(), 1);
    }

    #[tokio::test]
    async fn files_on_one_backend_are_sent_only_to_that_backend() {
        let db = crate::db::test_db::migrated().await;
        let dir = tempfile::tempdir().unwrap();
        let ledger = Ledger::start(db.clone());
        let folder = alices_search(&db, &ledger, &dir).await;
        // Refused, so no monitor starts.
        let (a, b) = (
            StubBackend::new(vec![]),
            StubBackend::new(vec![ScriptedOutcome::Rejected]),
        );
        let backends = StubBackends::default()
            .with("a", a.clone())
            .with("b", b.clone());
        let ctx = test_ctx("alice");

        download_with(
            &ledger,
            &ctx,
            &folder,
            vec![item_on("b", "peer_b", "One", "b/01.flac")],
            BeetsAlbumMode::Auto,
            std::future::ready(LossyFallback::default()),
            std::future::ready(None),
            sources::owned_search(&db, &ctx, "s1"),
            &backends,
        )
        .await
        .unwrap();

        assert_eq!(backends.asked(), vec!["b".to_string()]);
        assert_eq!(b.requests().len(), 1);
        assert!(a.requests().is_empty());
    }

    #[tokio::test]
    async fn files_of_two_backends_are_refused_before_any_job_or_lookup() {
        let db = crate::db::test_db::migrated().await;
        let dir = tempfile::tempdir().unwrap();
        let ledger = Ledger::start(db.clone());
        let folder = alices_search(&db, &ledger, &dir).await;
        let (a, b) = (StubBackend::new(vec![]), StubBackend::new(vec![]));
        let backends = StubBackends::default()
            .with("a", a.clone())
            .with("b", b.clone());
        let ctx = test_ctx("alice");

        let f = download_with(
            &ledger,
            &ctx,
            &folder,
            vec![
                item_on("a", "peer_a", "One", "a/01.flac"),
                item_on("b", "peer_b", "Two", "b/02.flac"),
            ],
            BeetsAlbumMode::Auto,
            std::future::ready(LossyFallback::default()),
            std::future::ready(None),
            sources::owned_search(&db, &ctx, "s1"),
            &backends,
        )
        .await
        .unwrap_err();
        ledger.settled().await;

        assert_eq!(
            (f.code, f.stage, f.retry),
            (
                FailureCode::InvalidInput,
                Stage::Input,
                RetryAdvice::NotRetryable
            )
        );
        assert!(backends.asked().is_empty());
        let jobs: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM jobs")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(jobs, 0);
        assert!(a.requests().is_empty() && b.requests().is_empty());
    }

    #[tokio::test]
    async fn an_album_search_pick_imports_in_album_mode_and_a_track_search_as_singleton() {
        let db = crate::db::test_db::migrated().await;
        let dir = tempfile::tempdir().unwrap();
        let ledger = Ledger::start(db.clone());
        let folder = alices_folder(crate::core::folder_of(&db, "alice").await, &dir);
        let track = |id: &str, title: &str| shared::metadata::Track {
            id: id.into(),
            title: title.into(),
            artist: "Vela Norte".into(),
            album_id: Some("rel-1".into()),
            album_title: Some("Senders".into()),
            release_date: None,
            duration: None,
            mbid: None,
            release_mbid: None,
            key: None,
            disc: None,
            position: None,
        };
        let album = shared::metadata::Album {
            id: "rel-1".into(),
            title: "Senders".into(),
            artist: "Vela Norte".into(),
            release_date: None,
            mbid: None,
            cover_url: None,
            release_types: None,
            first_release_date: None,
        };
        let multi_track_album =
            DownloadQuery::new(vec![track("t1", "One"), track("t2", "Two")]).album(album.clone());
        ledger
            .record_search(NewSearch {
                id: "s-album".into(),
                user: UserId::new("alice"),
                backend: None,
                query: multi_track_album.clone(),
                spec: None,
            })
            .await
            .unwrap();
        ledger
            .record_search(NewSearch {
                id: "s-album-cherry".into(),
                user: UserId::new("alice"),
                backend: None,
                query: multi_track_album,
                spec: None,
            })
            .await
            .unwrap();
        ledger
            .record_search(NewSearch {
                id: "s-track".into(),
                user: UserId::new("alice"),
                backend: None,
                query: DownloadQuery::new(vec![]),
                spec: None,
            })
            .await
            .unwrap();

        let stub = StubBackend::new(vec![
            ScriptedOutcome::Rejected,
            ScriptedOutcome::Rejected,
            ScriptedOutcome::Rejected,
            ScriptedOutcome::Rejected,
        ]);
        let backends = StubBackends::default().with(DEFAULT_DOWNLOAD_BACKEND, stub);
        let ctx = test_ctx("alice");

        // Multi-track pick from an album search -> album mode.
        download_with(
            &ledger,
            &ctx,
            &folder,
            vec![
                item("peer_a", "One", "01.flac"),
                item("peer_a", "Two", "02.flac"),
            ],
            BeetsAlbumMode::Auto,
            std::future::ready(LossyFallback::default()),
            std::future::ready(None),
            sources::owned_search(&db, &ctx, "s-album"),
            &backends,
        )
        .await
        .unwrap();
        // Single-track cherry-pick from a multi-track album search -> singleton mode.
        download_with(
            &ledger,
            &ctx,
            &folder,
            vec![item("peer_a", "One", "01.flac")],
            BeetsAlbumMode::Auto,
            std::future::ready(LossyFallback::default()),
            std::future::ready(None),
            sources::owned_search(&db, &ctx, "s-album-cherry"),
            &backends,
        )
        .await
        .unwrap();
        // Track search -> singleton mode.
        download_with(
            &ledger,
            &ctx,
            &folder,
            vec![item("peer_a", "Two", "02.flac")],
            BeetsAlbumMode::Auto,
            std::future::ready(LossyFallback::default()),
            std::future::ready(None),
            sources::owned_search(&db, &ctx, "s-track"),
            &backends,
        )
        .await
        .unwrap();
        ledger.settled().await;

        let modes: Vec<(String, String)> =
            sqlx::query_as("SELECT search_id, import_mode FROM jobs ORDER BY search_id")
                .fetch_all(&db)
                .await
                .unwrap();
        assert_eq!(
            modes,
            vec![
                ("s-album".to_string(), "album".to_string()),
                ("s-album-cherry".to_string(), "singleton".to_string()),
                ("s-track".to_string(), "singleton".to_string()),
            ]
        );
    }

    #[tokio::test]
    async fn partial_album_picks_resolve_to_singleton_for_both_direct_and_claimed_jobs() {
        let db = crate::db::test_db::migrated().await;
        let dir = tempfile::tempdir().unwrap();
        let ledger = Ledger::start(db.clone());
        let folder_id = crate::core::folder_of(&db, "alice").await;
        let folder = alices_folder(folder_id.clone(), &dir);

        let album_tracks: Vec<shared::metadata::Track> = (1..=12)
            .map(|i| shared::metadata::Track {
                id: format!("t{i}"),
                title: format!("Track {i}"),
                artist: "Vela Norte".into(),
                album_id: Some("rel-12".into()),
                album_title: Some("Twelve".into()),
                release_date: None,
                duration: Some(format!("03:{:02}", i)),
                mbid: None,
                release_mbid: None,
                key: None,
                disc: None,
                position: None,
            })
            .collect();
        let album = shared::metadata::Album {
            id: "rel-12".into(),
            title: "Twelve".into(),
            artist: "Vela Norte".into(),
            release_date: None,
            mbid: None,
            cover_url: None,
            release_types: None,
            first_release_date: None,
        };
        let twelve_query = DownloadQuery::new(album_tracks).album(album);

        // 1. Direct manual picks: 1-of-12, 2-of-12, and 12-of-12.
        for sid in ["s-direct-1", "s-direct-2", "s-direct-12"] {
            ledger
                .record_search(NewSearch {
                    id: sid.into(),
                    user: UserId::new("alice"),
                    backend: None,
                    query: twelve_query.clone(),
                    spec: None,
                })
                .await
                .unwrap();
        }
        // 2. Claimed NeedsSourceChoice album jobs: 2-of-12 partial, 12-of-12 full, and full after
        // a partial pick that failed.
        for (jid, sid) in [
            ("j-claimed-2", "s-claimed-2"),
            ("j-claimed-12", "s-claimed-12"),
            ("j-claimed-again", "s-claimed-again"),
        ] {
            let mut waits = twelve_query.clone();
            // Another album each, or a pick for one would answer the other.
            waits.album.as_mut().unwrap().title = format!("Twelve {sid}");
            ledger
                .create(
                    NewJob {
                        id: jid.into(),
                        user: UserId::new("alice"),
                        folder_id: folder_id.clone(),
                        wanted: waits.clone(),
                        import_mode: ImportMode::Album,
                        state: JobState::NeedsSourceChoice,
                        search_id: Some(sid.into()),
                        picked: vec![],
                        kind: JobKind::Album,
                        options: None,
                    },
                    Some(NewSearch {
                        id: sid.into(),
                        user: UserId::new("alice"),
                        backend: None,
                        query: waits,
                        spec: None,
                    }),
                )
                .await
                .unwrap();
        }

        let pick_n = |n: usize| -> Vec<DownloadableItem> {
            (1..=n)
                .map(|i| item("peer_a", &format!("Track {i}"), &format!("{i:02}.flac")))
                .collect()
        };

        // 1 + 2 + 12 + 2 + 12 + 2 + 12 = 43 rejected items so no monitor spawns.
        let stub = StubBackend::new((0..43).map(|_| ScriptedOutcome::Rejected).collect());
        let backends = StubBackends::default().with(DEFAULT_DOWNLOAD_BACKEND, stub);
        let ctx = test_ctx("alice");

        for (sid, count) in [
            ("s-direct-1", 1),
            ("s-direct-2", 2),
            ("s-direct-12", 12),
            ("s-claimed-2", 2),
            ("s-claimed-12", 12),
            ("s-claimed-again", 2),
            ("s-claimed-again", 12),
        ] {
            download_with(
                &ledger,
                &ctx,
                &folder,
                pick_n(count),
                BeetsAlbumMode::Auto,
                std::future::ready(LossyFallback::default()),
                std::future::ready(None),
                sources::owned_search(&db, &ctx, sid),
                &backends,
            )
            .await
            .unwrap();
        }
        ledger.settled().await;

        let modes: Vec<(String, String)> =
            sqlx::query_as("SELECT search_id, import_mode FROM jobs ORDER BY search_id")
                .fetch_all(&db)
                .await
                .unwrap();
        assert_eq!(
            modes,
            vec![
                ("s-claimed-12".to_string(), "album".to_string()),
                ("s-claimed-2".to_string(), "singleton".to_string()),
                ("s-claimed-again".to_string(), "album".to_string()),
                ("s-direct-1".to_string(), "singleton".to_string()),
                ("s-direct-12".to_string(), "album".to_string()),
                ("s-direct-2".to_string(), "singleton".to_string()),
            ]
        );

        // Only a whole album is told by its name, a few songs of it leave it free.
        let named: Vec<(String, Option<String>)> = sqlx::query_as(
            "SELECT DISTINCT j.search_id, json_extract(t.last_row, '$.asked_album.title') \
             FROM jobs j JOIN job_tracks t ON t.job_id = j.id ORDER BY j.search_id",
        )
        .fetch_all(&db)
        .await
        .unwrap();
        let twelve = Some("Twelve".to_string());
        assert_eq!(
            named,
            vec![
                (
                    "s-claimed-12".to_string(),
                    Some("Twelve s-claimed-12".to_string())
                ),
                ("s-claimed-2".to_string(), None),
                (
                    "s-claimed-again".to_string(),
                    Some("Twelve s-claimed-again".to_string())
                ),
                ("s-direct-1".to_string(), None),
                ("s-direct-12".to_string(), twelve),
                ("s-direct-2".to_string(), None),
            ]
        );
    }

    #[tokio::test]
    async fn manual_download_passes_catalog_durations_and_lossy_policy_to_failover() {
        let db = crate::db::test_db::migrated().await;
        let dir = tempfile::tempdir().unwrap();
        let ledger = Ledger::start(db.clone());
        let folder_id = crate::core::folder_of(&db, "alice").await;
        let folder = alices_folder(folder_id, &dir);

        let track = |id: &str, title: &str, duration: &str| shared::metadata::Track {
            id: id.into(),
            title: title.into(),
            artist: "Kowloon".into(),
            album_id: Some("rel-1".into()),
            album_title: Some("Come Over".into()),
            release_date: None,
            duration: Some(duration.into()),
            mbid: None,
            release_mbid: None,
            key: None,
            disc: None,
            position: None,
        };
        let query = DownloadQuery::new(vec![
            track("t1", "One", "04:00"),
            track("t2", "Two", "03:30"),
            track("t3", "Three", "05:00"),
        ]);
        ledger
            .record_search(NewSearch {
                id: "s-dur".into(),
                user: UserId::new("alice"),
                backend: None,
                query,
                spec: None,
            })
            .await
            .unwrap();
        let mut mp3_alt = item("peer_mp3", "Two", "b/02.mp3");
        mp3_alt.quality = "320kbps MP3".into();
        mp3_alt.facts.extension = Some("mp3".into());
        mp3_alt.facts.bitrate_kbps = Some(320);
        ledger
            .store_candidates("s-dur", vec![group("peer_mp3", vec![mp3_alt], 0.7)])
            .await
            .unwrap();

        // Picking 2 of 3 tracks -> resolves to Singleton, joins `running` batch so we inspect AddedSlot.
        let stub = StubBackend::new(vec![ScriptedOutcome::Enqueued]);
        let backend: Arc<dyn DownloadBackend> = stub.clone();
        let running = BatchRef::new(
            TransferOwner {
                user_id: UserId::new("alice"),
                batch_id: uuid::Uuid::new_v4().to_string(),
            },
            "Come Over".into(),
            dir.path().to_path_buf(),
            ImportMode::Singleton,
            DEFAULT_DOWNLOAD_BACKEND.to_string(),
        );
        TransferRegistry::global().claim(&[key(&backend, "peer_a", "dur/01.flac")], &running);

        let mut picked_one = item("peer_a", "One", "dur/01.flac");
        picked_one.duration = Some(30);
        let mut picked_two = item("peer_a", "Two", "dur/02.flac");
        picked_two.duration = None; // AirDC++-style missing duration

        let ctx = test_ctx("alice");
        download_with(
            &ledger,
            &ctx,
            &folder,
            vec![picked_one, picked_two],
            BeetsAlbumMode::Auto,
            std::future::ready(LossyFallback::Never),
            std::future::ready(None),
            sources::owned_search(&db, &ctx, "s-dur"),
            &StubBackends::default().with(DEFAULT_DOWNLOAD_BACKEND, stub),
        )
        .await
        .unwrap();

        let joined = running.inbox.take();
        assert_eq!(joined.len(), 1);
        assert_eq!(joined[0].expected_duration_s, Some(210));
        assert!(
            joined[0].alternates.is_empty(),
            "LossyFallback::Never must filter out MP3 failover alternates for a FLAC pick"
        );
    }

    #[tokio::test]
    async fn hydrated_catalog_album_search_persists_tracks_for_singleton_resolution_and_durations() {
        let db = crate::db::test_db::migrated().await;
        let dir = tempfile::tempdir().unwrap();
        let ledger = Ledger::start(db.clone());
        let folder_id = crate::core::folder_of(&db, "alice").await;
        let folder = alices_folder(folder_id.clone(), &dir);

        let album = shared::metadata::Album {
            id: "rel-16".into(),
            title: "Sixteen".into(),
            artist: "Kowloon".into(),
            release_date: None,
            first_release_date: None,
            release_types: None,
            mbid: None,
            cover_url: None,
        };
        // Step 1: auto_download initially stores an album search with tracks: [].
        let unhydrated_query = DownloadQuery::new(vec![]).album(album.clone());
        ledger
            .create(
                NewJob {
                    id: "job-hydrated".into(),
                    user: UserId::new("alice"),
                    folder_id: folder_id.clone(),
                    wanted: unhydrated_query.clone(),
                    import_mode: ImportMode::Album,
                    state: JobState::NeedsSourceChoice,
                    search_id: Some("s-hydrated".into()),
                    picked: vec![],
                    kind: JobKind::Album,
                    options: None,
                },
                Some(NewSearch {
                    id: "s-hydrated".into(),
                    user: UserId::new("alice"),
                    backend: None,
                    query: unhydrated_query,
                    spec: None,
                }),
            )
            .await
            .unwrap();

        // Step 2: hydration populates 16 tracks and persists them via update_search_query.
        let tracks: Vec<shared::metadata::Track> = (1..=16)
            .map(|i| shared::metadata::Track {
                id: format!("t{i}"),
                title: format!("Track {i}"),
                artist: "Kowloon".into(),
                album_id: Some("rel-16".into()),
                album_title: Some("Sixteen".into()),
                release_date: None,
                duration: Some("03:30".into()),
                mbid: None,
                release_mbid: None,
                key: None,
                disc: None,
                position: None,
            })
            .collect();
        let hydrated_query = DownloadQuery::new(tracks).album(album.clone());
        ledger
            .update_search_query("s-hydrated", hydrated_query)
            .await
            .unwrap();

        // Step 3: manual::download picks 4 of 16 tracks; joins running Singleton batch so we can
        // verify both ImportMode::Singleton resolution and catalog expected_durations extraction.
        // StubBackend answers the first item in a multi-item enqueue call, so 1 slot joins.
        let stub = StubBackend::new(vec![ScriptedOutcome::Enqueued]);
        let backend: Arc<dyn DownloadBackend> = stub.clone();
        let running = BatchRef::new(
            TransferOwner {
                user_id: UserId::new("alice"),
                batch_id: uuid::Uuid::new_v4().to_string(),
            },
            "Sixteen".into(),
            dir.path().to_path_buf(),
            ImportMode::Singleton,
            DEFAULT_DOWNLOAD_BACKEND.to_string(),
        );
        TransferRegistry::global().claim(&[key(&backend, "peer_a", "hyd/01.flac")], &running);

        let picked: Vec<DownloadableItem> = (1..=4)
            .map(|i| {
                let mut it = item("peer_a", &format!("Track {i}"), &format!("hyd/{i:02}.flac"));
                it.duration = None;
                it
            })
            .collect();

        let ctx = test_ctx("alice");
        download_with(
            &ledger,
            &ctx,
            &folder,
            picked,
            BeetsAlbumMode::Auto,
            std::future::ready(LossyFallback::default()),
            std::future::ready(None),
            sources::owned_search(&db, &ctx, "s-hydrated"),
            &StubBackends::default().with(DEFAULT_DOWNLOAD_BACKEND, stub),
        )
        .await
        .unwrap();
        ledger.settled().await;

        let mode: String =
            sqlx::query_scalar("SELECT import_mode FROM jobs WHERE id = 'job-hydrated'")
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(mode, "singleton");

        let joined = running.inbox.take();
        assert_eq!(joined.len(), 1);
        assert_eq!(joined[0].expected_duration_s, Some(210));

        // Defense in depth: even if searches.query still has empty tracks, expected_count > 1
        // on stored candidates resolves a 4-track manual pick to Singleton.
        let unhydrated_only = DownloadQuery::new(vec![]).album(album);
        ledger
            .record_search(NewSearch {
                id: "s-unhydrated-fallback".into(),
                user: UserId::new("alice"),
                backend: None,
                query: unhydrated_only,
                spec: None,
            })
            .await
            .unwrap();
        let mut cand = group(
            "peer_a",
            (1..=4)
                .map(|i| item("peer_a", &format!("Track {i}"), &format!("fb/{i:02}.flac")))
                .collect(),
            0.85,
        );
        cand.expected_count = Some(16);
        ledger
            .store_candidates("s-unhydrated-fallback", vec![cand])
            .await
            .unwrap();

        let stub2 = StubBackend::new((0..4).map(|_| ScriptedOutcome::Rejected).collect());
        let picked_fb: Vec<DownloadableItem> = (1..=4)
            .map(|i| item("peer_a", &format!("Track {i}"), &format!("fb/{i:02}.flac")))
            .collect();
        download_with(
            &ledger,
            &ctx,
            &folder,
            picked_fb,
            BeetsAlbumMode::Auto,
            std::future::ready(LossyFallback::default()),
            std::future::ready(None),
            sources::owned_search(&db, &ctx, "s-unhydrated-fallback"),
            &StubBackends::default().with(DEFAULT_DOWNLOAD_BACKEND, stub2),
        )
        .await
        .unwrap();
        ledger.settled().await;

        let fb_mode: String = sqlx::query_scalar(
            "SELECT import_mode FROM jobs WHERE search_id = 's-unhydrated-fallback'",
        )
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(fb_mode, "singleton");
    }

    #[tokio::test]
    async fn direct_search_import_mode_uses_album_for_same_folder_picks_and_singleton_otherwise() {
        let db = crate::db::test_db::migrated().await;
        let dir = tempfile::tempdir().unwrap();
        let ledger = Ledger::start(db.clone());
        let folder_id = crate::core::folder_of(&db, "alice").await;
        let folder = alices_folder(folder_id, &dir);
        let ctx = test_ctx("alice");

        // 1. Folders scope + multiple files from the same peer folder -> Album import
        ledger
            .record_search(NewSearch {
                id: "s-direct-folder".into(),
                user: UserId::new("alice"),
                backend: None,
                query: DownloadQuery::direct("Les Rallizes 77 Live", DirectSearchScope::Folders),
                spec: None,
            })
            .await
            .unwrap();
        let folder_picks: Vec<DownloadableItem> = (1..=3)
            .map(|i| {
                let mut it = item("peer_a", &format!("Track {i}"), &format!("77live/{i:02}.flac"));
                it.album = "77 Live [FLAC]".into();
                it
            })
            .collect();
        let stub1 = StubBackend::new((0..3).map(|_| ScriptedOutcome::Rejected).collect());
        download_with(
            &ledger,
            &ctx,
            &folder,
            folder_picks,
            BeetsAlbumMode::Auto,
            std::future::ready(LossyFallback::default()),
            std::future::ready(None),
            sources::owned_search(&db, &ctx, "s-direct-folder"),
            &StubBackends::default().with(DEFAULT_DOWNLOAD_BACKEND, stub1),
        )
        .await
        .unwrap();
        ledger.settled().await;

        let folder_mode: String = sqlx::query_scalar(
            "SELECT import_mode FROM jobs WHERE search_id = 's-direct-folder'",
        )
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(folder_mode, "album");

        // 2. Folders scope + single file -> Singleton import
        ledger
            .record_search(NewSearch {
                id: "s-direct-single".into(),
                user: UserId::new("alice"),
                backend: None,
                query: DownloadQuery::direct("Les Rallizes 77 Live", DirectSearchScope::Folders),
                spec: None,
            })
            .await
            .unwrap();
        let mut single_pick = item("peer_a", "Track 1", "77live/01.flac");
        single_pick.album = "77 Live [FLAC]".into();
        let stub2 = StubBackend::new(vec![ScriptedOutcome::Rejected]);
        download_with(
            &ledger,
            &ctx,
            &folder,
            vec![single_pick],
            BeetsAlbumMode::Auto,
            std::future::ready(LossyFallback::default()),
            std::future::ready(None),
            sources::owned_search(&db, &ctx, "s-direct-single"),
            &StubBackends::default().with(DEFAULT_DOWNLOAD_BACKEND, stub2),
        )
        .await
        .unwrap();
        ledger.settled().await;

        let single_mode: String = sqlx::query_scalar(
            "SELECT import_mode FROM jobs WHERE search_id = 's-direct-single'",
        )
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(single_mode, "singleton");

        // 3. Files scope + multiple files -> Singleton import
        ledger
            .record_search(NewSearch {
                id: "s-direct-files".into(),
                user: UserId::new("alice"),
                backend: None,
                query: DownloadQuery::direct("Enter the Mirror", DirectSearchScope::Files),
                spec: None,
            })
            .await
            .unwrap();
        let file_picks: Vec<DownloadableItem> = (1..=2)
            .map(|i| {
                let mut it = item("peer_a", &format!("Mirror {i}"), &format!("misc/{i:02}.flac"));
                it.album = "Misc".into();
                it
            })
            .collect();
        let stub3 = StubBackend::new((0..2).map(|_| ScriptedOutcome::Rejected).collect());
        download_with(
            &ledger,
            &ctx,
            &folder,
            file_picks,
            BeetsAlbumMode::Auto,
            std::future::ready(LossyFallback::default()),
            std::future::ready(None),
            sources::owned_search(&db, &ctx, "s-direct-files"),
            &StubBackends::default().with(DEFAULT_DOWNLOAD_BACKEND, stub3),
        )
        .await
        .unwrap();
        ledger.settled().await;

        let files_mode: String = sqlx::query_scalar(
            "SELECT import_mode FROM jobs WHERE search_id = 's-direct-files'",
        )
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(files_mode, "singleton");
    }
}
