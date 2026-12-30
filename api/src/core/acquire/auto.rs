//! The auto-download pipeline: search every backend, pick the best source
//! when it scores well enough, else wait for the user to pick one.

use crate::auth::UserCtx;
use crate::config::CONFIG;
use crate::core::metadata::hydrate_album_tracks;
use crate::core::settings;
use crate::core::sources::{self, Usable, FLAGGED_FAILURES, RECENT_FAILURES_SECS};
use crate::core::waiting::{refuse_second, ONE_AT_A_TIME};
use crate::core::{backend_unavailable, database_failure};
use crate::globals::{get_or_create_user_channel, send_user_event, UserTaskGuard};
use crate::ledger::store;
use crate::ledger::{
    DuplicateRule, JobEvent, JobKind, JobState, Ledger, NewJob, NewSearch, LEDGER,
};
use crate::models::folder::Folder;
use crate::models::user_settings::LossyFallback;
use crate::server_fns::download::enqueue::not_enqueued_failure;
use crate::server_fns::download::failover::MAX_SOURCES_PER_TRACK;
use crate::services::{Backends, Registry};
use dioxus::logger::tracing::{info, warn};
use shared::backends::{delivery, Delivery};
use shared::download::{
    AutoDownloadEvent, DownloadEvent, DownloadQuery, DownloadableGroup, EnqueueStatus,
    ManualReason, QueuedDownload,
};
use shared::failure::{Failure, Stage};
use soulbeet::ImportMode;
use std::collections::HashMap;

use super::{
    backend_of, catalog_expected_durations, enqueue_and_watch_with_policy, manual_batch_label,
    numbered, prepare_target, request_stopped, Acquisition, NewBatch,
};

/// Name for an auto download's batch: the picked group's title, which a
/// track search leaves empty since no album was searched for, else the same
/// name a manual download of its items gets.
fn auto_batch_label(group: &DownloadableGroup) -> String {
    if group.title.trim().is_empty() {
        manual_batch_label(&group.items)
    } else {
        group.title.clone()
    }
}

/// Score threshold for automatic source selection (per D-04), and an MCP job's default
/// `min_score`. Below this, the client gets FallbackToManual with results attached.
pub(crate) const AUTO_SELECT_SCORE_THRESHOLD: f64 = 0.7;

/// Why no file of a request was queued, shown as the request's failure.
fn queue_failure(results: &[QueuedDownload]) -> Failure {
    not_enqueued_failure(results).with_message("All downloads failed to queue")
}

/// What an auto download's enqueue means for its search row: Downloading
/// when a file was enqueued or is already running into this folder, else
/// the failure of the request or of its files.
fn enqueue_outcome(
    batch_id: String,
    outcome: &Result<Vec<QueuedDownload>, Failure>,
) -> AutoDownloadEvent {
    let on_its_way = |d: &QueuedDownload| {
        matches!(
            d.status,
            EnqueueStatus::Enqueued | EnqueueStatus::AlreadyRunning
        )
    };
    match outcome {
        Ok(results) if results.iter().any(on_its_way) => {
            AutoDownloadEvent::Downloading { batch_id }
        }
        Ok(results) => AutoDownloadEvent::Failed {
            batch_id,
            failure: queue_failure(results),
        },
        Err(failure) => AutoDownloadEvent::Failed {
            batch_id,
            failure: failure.clone(),
        },
    }
}

/// Where a search pipeline reports: the UI's batch id, the job, its stored
/// search, and the import mode the job was recorded with.
pub(crate) struct AutoRun {
    pub batch_id: String,
    pub job: String,
    pub search_id: String,
    pub import_mode: ImportMode,
    /// Candidates the search already stored: the pipeline picks from them
    /// without hydrating the query or searching again.
    pub found: Option<Vec<DownloadableGroup>>,
}

/// Searches every backend for `query`, picks the best source when it scores
/// well enough, and downloads it into `folder`, the other sources standing by
/// as alternates. The request is a job from the start. Everything after the
/// backend lookup runs in the background and reports on the user's channel;
/// the batch id is returned at once.
pub async fn auto_download(
    ctx: &UserCtx,
    folder: Folder,
    query: DownloadQuery,
) -> Result<String, Failure> {
    if let Some(failure) = crate::importer_health::blocking_failure().await {
        return Err(failure);
    }

    // Search every configured backend (per D-06), the lossy-only ones as the user allows.
    let usable = async {
        let lossy = settings::get(ctx).await?.lossy_fallback;
        sources::usable_backends(lossy).await
    };
    let backends = match usable.await {
        Ok(backends) => backends,
        Err(failure) => {
            let _ = get_or_create_user_channel(&ctx.id())
                .await
                .send(DownloadEvent::AutoDownload(AutoDownloadEvent::Failed {
                    batch_id: uuid::Uuid::new_v4().to_string(),
                    failure: failure.clone(),
                }));
            return Err(failure);
        }
    };

    // Generate batch_id upfront so we can return it immediately (per D-10)
    let kind = JobKind::of(&query);
    let run = AutoRun {
        batch_id: uuid::Uuid::new_v4().to_string(),
        job: uuid::Uuid::new_v4().to_string(),
        search_id: uuid::Uuid::new_v4().to_string(),
        import_mode: CONFIG.import_mode_for(kind),
        found: None,
    };
    let batch_id = run.batch_id.clone();
    let (ctx, user) = (ctx.clone(), ctx.id());
    // Its own task, so a client that disconnects cannot leave a job whose
    // pipeline never started.
    let start = tokio::spawn(async move {
        let one_request = ONE_AT_A_TIME.lock().await;
        refuse_second(&crate::db::DB, &LEDGER, &ctx, &query).await?;
        LEDGER
            .create(
                NewJob {
                    id: run.job.clone(),
                    user: user.clone(),
                    folder_id: folder.id.clone(),
                    wanted: query.clone(),
                    import_mode: run.import_mode,
                    state: JobState::Searching,
                    search_id: Some(run.search_id.clone()),
                    picked: vec![],
                    kind,
                    options: None,
                },
                Some(NewSearch {
                    id: run.search_id.clone(),
                    user,
                    backend: None,
                    query: query.clone(),
                    spec: None,
                }),
            )
            .await
            .map_err(|e| database_failure(Stage::SourceSearch, e))?;
        drop(one_request);
        // Spawn the entire search-score-pick-download pipeline onto a background task.
        // This avoids blocking the HTTP response during the search-poll loop (Research Pitfall 4).
        tokio::spawn(run_search(
            LEDGER.clone(),
            ctx,
            folder,
            query,
            backends,
            &Registry,
            run,
        ));
        Ok::<_, Failure>(())
    });
    start.await.map_err(|e| request_stopped(&e))??;

    Ok(batch_id)
}

/// The lossy-only backend whose files `group` holds; None for any other group.
fn lossy_backend(group: &DownloadableGroup) -> Option<&str> {
    (group.items.first())
        .map(|item| item.backend.as_str())
        .filter(|backend| delivery(backend) == Delivery::LossyOnly)
}

/// Whether `group` holds a lossy-only backend's files.
fn lossy(group: &DownloadableGroup) -> bool {
    lossy_backend(group).is_some()
}

/// Expected number of tracks for completeness gating: `query_tracks` when non-empty,
/// falling back to `group.expected_count`.
fn expected_track_count(query_tracks: usize, group: &DownloadableGroup) -> Option<u32> {
    if query_tracks > 0 {
        u32::try_from(query_tracks).ok()
    } else {
        group.expected_count.filter(|&n| n > 0)
    }
}

/// Hard completeness gate for automatic album selection: when an album query expects more than
/// one track, every expected track must be present before auto-downloading.
fn is_complete_for_auto(query_tracks: usize, group: &DownloadableGroup) -> bool {
    match expected_track_count(query_tracks, group) {
        Some(expected) if expected > 1 => group.items.len() >= expected as usize,
        _ => true,
    }
}

/// Whether the pipeline picks from `groups`, best first, without the user: one of a backend that
/// delivers files as found scores well enough and satisfies the album completeness gate.
fn picks_primary(groups: &[DownloadableGroup], query_tracks: usize) -> bool {
    groups.iter().any(|g| {
        !lossy(g)
            && g.score >= AUTO_SELECT_SCORE_THRESHOLD
            && is_complete_for_auto(query_tracks, g)
    })
}

/// Reorders `groups` so sources without repeated recent transfer failures (`< FLAGGED_FAILURES`
/// in the last 24h) come ahead of repeatedly failing peers within each delivery tier (primary vs
/// lossy-only), preserving score order within each bucket. Flagged peers are kept at the back of
/// their tier rather than dropped, so fallback still succeeds if no clean peer exists.
pub(crate) fn deprioritize_failing_peers(
    groups: &mut [DownloadableGroup],
    recent_failures: &HashMap<String, u32>,
) {
    if recent_failures.is_empty() || groups.len() <= 1 {
        return;
    }
    groups.sort_by_key(|g| {
        let failures = recent_failures.get(&g.source).copied().unwrap_or(0);
        let flagged = failures >= FLAGGED_FAILURES;
        (lossy(g), flagged, if flagged { failures } else { 0 })
    });
}

/// The group the pipeline picks from `groups` without the user: the first of a backend that
/// delivers files as found that scores well enough and satisfies the album completeness gate,
/// else, only when the user takes lossy files automatically, the first complete lossy-only one
/// that does. Else why the user picks: lossy-only when such a group qualifies and the user is
/// asked before lossy files, incomplete album when partial track coverage blocked auto-selection,
/// or no confident match.
fn pick(
    groups: &[DownloadableGroup],
    lossy_fallback: LossyFallback,
    query_tracks: usize,
) -> Result<usize, ManualReason> {
    let passes = |g: &DownloadableGroup| {
        g.score >= AUTO_SELECT_SCORE_THRESHOLD && is_complete_for_auto(query_tracks, g)
    };
    if let Some(i) = groups.iter().position(|g| !lossy(g) && passes(g)) {
        return Ok(i);
    }
    let confident_lossy = (groups.iter().enumerate())
        .filter(|(_, g)| passes(g))
        .find_map(|(i, g)| Some((i, lossy_backend(g)?)));
    match (confident_lossy, lossy_fallback) {
        (Some((i, _)), LossyFallback::Auto) => return Ok(i),
        (Some((_, backend)), LossyFallback::Ask) => {
            return Err(ManualReason::LossyOnly {
                backend: backend.to_string(),
            });
        }
        _ => {}
    }

    let eligible = |g: &&DownloadableGroup| !(lossy(g) && lossy_fallback == LossyFallback::Never);
    let has_complete = groups
        .iter()
        .filter(eligible)
        .any(|g| is_complete_for_auto(query_tracks, g));
    let best_incomplete = groups
        .iter()
        .filter(eligible)
        .filter_map(|g| {
            let expected = expected_track_count(query_tracks, g).filter(|&n| n > 1)?;
            let found = u32::try_from(g.items.len()).unwrap_or(u32::MAX);
            (found < expected).then_some((found, expected, g.score))
        })
        .max_by(|a, b| {
            a.0.cmp(&b.0)
                .then_with(|| a.2.partial_cmp(&b.2).unwrap_or(std::cmp::Ordering::Equal))
        });
    if let Some((found, expected, score)) = best_incomplete {
        if !has_complete || score >= AUTO_SELECT_SCORE_THRESHOLD {
            return Err(ManualReason::IncompleteAlbum { found, expected });
        }
    }
    Err(ManualReason::NoConfidentMatch)
}

/// The spawned part of `auto_download`: searches, stores what it found as
/// the search's candidates, then waits for a choice from them when no source
/// scores well enough, else downloads the best one with the rest as
/// alternates, on the backend its files name, looked up in `backends`. Given
/// `run.found`, it picks from those instead of searching.
///
/// The lossy-only backends are searched only when no other group would be picked, their groups
/// after every other one; one of them is picked only when the user takes lossy files
/// automatically.
pub(crate) async fn run_search(
    ledger: Ledger,
    ctx: UserCtx,
    folder: Folder,
    mut query: DownloadQuery,
    usable: Usable,
    backends: &dyn Backends,
    mut run: AutoRun,
) {
    let user_id = ctx.id();
    let _task_guard = UserTaskGuard::acquire(user_id.clone()).await;

    // Build search description for logging and events
    let query_desc = query
        .album
        .as_ref()
        .map(|a| format!("{} - {}", a.artist, a.title))
        .unwrap_or_else(|| {
            query
                .tracks
                .first()
                .map(|t| format!("{} - {}", t.artist, t.title))
                .unwrap_or_else(|| "Unknown query".to_string())
        });

    let mut all_groups = match run.found.take() {
        Some(mut groups) => {
            if usable.lossy == LossyFallback::Never {
                groups.retain(|g| !lossy(g));
            }
            if groups.is_empty() {
                return fail_job(&ledger, &ctx, &run, sources::no_candidate_passed()).await;
            }
            groups
        }
        None => {
            send_user_event(
                &user_id,
                DownloadEvent::AutoDownload(AutoDownloadEvent::Searching {
                    batch_id: run.batch_id.clone(),
                    query: query_desc.clone(),
                    backend_count: usable.primary.len(),
                }),
            )
            .await;
            let had_tracks = !query.tracks.is_empty();
            if let Err(failure) = hydrate_album_tracks(&mut query).await {
                info!(
                    "Auto-download: no tracklist for '{}': {}",
                    query_desc, failure.message
                );
                return fail_job(&ledger, &ctx, &run, failure).await;
            }
            if !had_tracks && !query.tracks.is_empty() {
                if let Err(e) = ledger
                    .update_search_query(&run.search_id, query.clone())
                    .await
                {
                    warn!(
                        "Auto-download: could not persist hydrated query for '{}': {}",
                        run.search_id, e
                    );
                }
            }
            let (album, tracks) = (query.album.as_ref(), &query.tracks);

            info!(
                "Auto-download: searching {} backends for '{}'",
                usable.primary.len(),
                query_desc
            );

            // Search all backends in parallel (per D-06), best score first (per D-07)
            let mut found = sources::search_tier(&usable.primary, album, tracks).await;
            if !picks_primary(&found.groups, tracks.len()) && !usable.last_resort.is_empty() {
                info!(
                    "Auto-download: no source to pick for '{}'; searching {} lossy-only backends",
                    query_desc,
                    usable.last_resort.len()
                );
                send_user_event(
                    &user_id,
                    DownloadEvent::AutoDownload(AutoDownloadEvent::Searching {
                        batch_id: run.batch_id.clone(),
                        query: query_desc.clone(),
                        backend_count: usable.primary.len() + usable.last_resort.len(),
                    }),
                )
                .await;
                let last = sources::search_tier(&usable.last_resort, album, tracks).await;
                found = found.then(last);
            }
            if found.groups.is_empty() {
                info!("Auto-download: no results for '{}'", query_desc);
                let failure = found.failure();
                let stats = found.stats();
                if let Err(e) = ledger
                    .search_ended(&run.search_id, Err((failure.clone(), stats)))
                    .await
                {
                    warn!(
                        "Auto-download: could not store failed search stats for '{}': {}",
                        run.search_id, e
                    );
                }
                return fail_job(&ledger, &ctx, &run, failure).await;
            }
            let stats = found.stats();
            let groups = found.groups;
            if let Err(e) = ledger
                .search_ended(&run.search_id, Ok((groups.clone(), stats)))
                .await
            {
                return fail_job(
                    &ledger,
                    &ctx,
                    &run,
                    database_failure(Stage::SourceSearch, e),
                )
                .await;
            }
            groups
        }
    };

    if let Some(db) = ledger.db() {
        let since = chrono::Utc::now().timestamp() - RECENT_FAILURES_SECS;
        match store::recent_failures(db, since).await {
            Ok(failures) => deprioritize_failing_peers(&mut all_groups, &failures),
            Err(e) => warn!(
                "Auto-download: could not read recent peer failures for '{}': {}",
                query_desc, e
            ),
        }
    }

    let best_score = all_groups
        .iter()
        .map(|g| g.score)
        .fold(0.0_f64, f64::max);

    send_user_event(
        &user_id,
        DownloadEvent::AutoDownload(AutoDownloadEvent::ScoringResults {
            batch_id: run.batch_id.clone(),
            result_count: all_groups.len(),
            best_score,
        }),
    )
    .await;

    info!(
        "Auto-download: {} results, best score {:.2} for '{}'",
        all_groups.len(),
        best_score,
        query_desc
    );

    // Decide: auto-pick or fallback (per D-04)
    let picked = match pick(&all_groups, usable.lossy, query.tracks.len()) {
        Ok(picked) => picked,
        Err(reason) => {
            info!(
                "Auto-download: no source to pick at threshold {:.1} ({:?}), falling back to manual for '{}'",
                AUTO_SELECT_SCORE_THRESHOLD, reason, query_desc
            );
            // Before the toast, so a pick from it finds the job waiting.
            ledger.record(JobEvent::NeedsSourceChoice {
                job: run.job.clone(),
            });
            send_user_event(
                &user_id,
                DownloadEvent::AutoDownload(AutoDownloadEvent::FallbackToManual {
                    batch_id: run.batch_id.clone(),
                    search_id: run.search_id.clone(),
                    results: all_groups,
                    best_score,
                    threshold: AUTO_SELECT_SCORE_THRESHOLD,
                    reason,
                }),
            )
            .await;
            return;
        }
    };
    let picked = all_groups.remove(picked);

    send_user_event(
        &user_id,
        DownloadEvent::AutoDownload(AutoDownloadEvent::PickedSource {
            batch_id: run.batch_id.clone(),
            source: picked.source.clone(),
            score: picked.score,
            quality: picked.format_label(),
            track_count: picked.items.len(),
        }),
    )
    .await;

    info!(
        "Auto-download: picked source '{}' (score {:.2}, {} tracks) for '{}'",
        picked.source,
        picked.score,
        picked.items.len(),
        query_desc
    );

    let target = match prepare_target(&folder).await {
        Ok(target) => target,
        Err(failure) => return fail_job(&ledger, &ctx, &run, failure).await,
    };

    let routed = match backend_of(&picked.items) {
        Ok(id) => id.to_string(),
        Err(failure) => return fail_job(&ledger, &ctx, &run, failure).await,
    };
    let backend = match backends.get(&routed).await {
        Ok(b) => b,
        Err(e) => {
            let failure = backend_unavailable(Stage::Enqueue, &e);
            return fail_job(&ledger, &ctx, &run, failure).await;
        }
    };

    let duplicates = DuplicateRule::Guarded.for_delivery(delivery(&routed));
    let fresh = NewBatch {
        batch_id: run.batch_id.clone(),
        label: auto_batch_label(&picked),
        // The whole album was asked for, whatever its source has of it.
        album: query.whole_album(usize::MAX),
        backend: routed,
        target,
        import_mode: run.import_mode,
        duplicates,
        verify_policy: soulbeet::VerifyPolicy::Standard,
    };
    let items = numbered(picked.items);
    let expected_durations = catalog_expected_durations(&items, &query);
    ledger.record(JobEvent::Picked {
        job: run.job.clone(),
        items: items.clone(),
    });
    let acquisition = Acquisition {
        job: run.job.clone(),
        items,
        alternates: all_groups,
        max_sources: MAX_SOURCES_PER_TRACK,
    };
    let outcome = enqueue_and_watch_with_policy(
        &ledger,
        &ctx,
        backend,
        fresh,
        acquisition,
        expected_durations,
        usable.lossy,
    )
    .await;
    match enqueue_outcome(run.batch_id.clone(), &outcome) {
        AutoDownloadEvent::Failed { failure, .. } => fail_job(&ledger, &ctx, &run, failure).await,
        event => {
            send_user_event(&user_id, DownloadEvent::AutoDownload(event)).await;
        }
    }
}

/// Reports `failure` as the pipeline's and ends its job Failed with it, so get_jobs shows it
/// when no tab knows the batch, as after a restart.
pub(crate) async fn fail_job(ledger: &Ledger, ctx: &UserCtx, run: &AutoRun, failure: Failure) {
    ledger.record(JobEvent::Ended {
        job: run.job.clone(),
        state: JobState::Failed,
        failure: Some(failure.clone()),
    });
    send_user_event(
        &ctx.id(),
        DownloadEvent::AutoDownload(AutoDownloadEvent::Failed {
            batch_id: run.batch_id.clone(),
            failure,
        }),
    )
    .await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::test_ctx;
    use crate::server_fns::download::enqueue::{another_folder, other_user};
    use crate::server_fns::download::test_support::{
        group, item, item_on, search_result, ScriptedOutcome, StubBackend, StubBackends,
    };
    use crate::services::BackendLookupError;
    use shared::download::SearchState;
    use shared::failure::{FailureCode, RetryAdvice};
    use soulbeet::error::{MissingSetting, SoulseekError};
    use soulbeet::DownloadBackend;
    use std::sync::Arc;

    /// The backends a user who is asked before lossy files searches: `primary` only.
    fn usable(primary: Vec<crate::core::sources::Searched>) -> Usable {
        Usable {
            primary,
            last_resort: vec![],
            lossy: LossyFallback::Ask,
        }
    }

    #[test]
    fn auto_label_is_the_group_title_else_its_items_name() {
        let mut group = DownloadableGroup {
            source: "p".to_string(),
            group_id: "g".to_string(),
            title: "Glass Atlas".to_string(),
            artist: None,
            item_count: 1,
            expected_count: None,
            total_size: 0,
            items: vec![item("p", "Northern Line", "1.flac")],
            quality: "flac".to_string(),
            score: 1.0,
        };
        assert_eq!(auto_batch_label(&group), "Glass Atlas");

        // A track search: no album was searched for, so neither the group
        // nor its items name one.
        group.title = String::new();
        group.items[0].album = String::new();
        assert_eq!(auto_batch_label(&group), "Northern Line");
    }

    #[test]
    fn queue_failure_names_why_the_files_failed() {
        let failed = |code| QueuedDownload {
            id: "1".into(),
            source: "p".into(),
            item: "a".into(),
            size: 0,
            status: EnqueueStatus::Failed(Failure::new(
                code,
                Stage::Enqueue,
                RetryAdvice::OtherSource,
                "peer offline",
            )),
        };
        let f = queue_failure(&[failed(FailureCode::PeerOffline)]);
        assert_eq!(
            (f.code, f.message.as_str()),
            (FailureCode::PeerOffline, "All downloads failed to queue")
        );
        assert_eq!(queue_failure(&[]).code, FailureCode::EnqueueFailed);
    }

    #[test]
    fn the_pipeline_says_downloading_only_when_a_file_is_on_its_way() {
        let q = |status| QueuedDownload {
            id: "t-01.flac".into(),
            source: "peer_a".into(),
            item: "01.flac".into(),
            size: 27_213_250,
            status,
        };
        let downloading = |e: AutoDownloadEvent| matches!(e, AutoDownloadEvent::Downloading { batch_id } if batch_id == "b1");
        let failed = |e: AutoDownloadEvent| match e {
            AutoDownloadEvent::Failed { failure, .. } => failure,
            other => panic!("{other:?}"),
        };
        assert!(downloading(enqueue_outcome(
            "b1".into(),
            &Ok(vec![q(EnqueueStatus::Enqueued)])
        )));
        assert!(downloading(enqueue_outcome(
            "b1".into(),
            &Ok(vec![q(EnqueueStatus::AlreadyRunning)])
        )));
        let held = failed(enqueue_outcome(
            "b1".into(),
            &Ok(vec![q(EnqueueStatus::Failed(other_user()))]),
        ));
        assert_eq!(
            (held.code, held.message.as_str()),
            (other_user().code, "All downloads failed to queue")
        );
        let refused = failed(enqueue_outcome(
            "b1".into(),
            &Err(another_folder(RetryAdvice::NotRetryable)),
        ));
        assert_eq!(refused, another_folder(RetryAdvice::NotRetryable));
    }

    // Paused: search_ranked waits SEARCH_POLL_INTERVAL before each poll.
    #[tokio::test(start_paused = true)]
    async fn an_auto_download_with_no_confident_source_waits_for_a_choice_from_its_search() {
        let (ledger, mut recorded) = Ledger::recording();
        let ctx = test_ctx("auto-fallback");
        let mut rx = crate::globals::get_or_create_user_channel(&ctx.id())
            .await
            .subscribe();
        let folder = Folder {
            id: "f1".into(),
            user_id: ctx.user_id.clone(),
            name: "Music".into(),
            path: "/music".into(),
        };
        let stub = StubBackend::new(vec![]);
        stub.script_polls(vec![Ok(search_result(
            "search",
            SearchState::Completed,
            vec![group(
                "peer_a",
                vec![item("peer_a", "Wake Up", "a/07.flac")],
                0.2,
            )],
        ))]);
        let a: Arc<dyn DownloadBackend> = stub;
        let run = AutoRun {
            batch_id: "b1".into(),
            job: "j1".into(),
            search_id: "s1".into(),
            import_mode: ImportMode::Singleton,
            found: None,
        };

        run_search(
            ledger,
            ctx,
            folder,
            DownloadQuery::new(vec![]),
            usable(vec![("a".into(), a)]),
            &StubBackends::default(),
            run,
        )
        .await;

        assert!(recorded
            .events()
            .contains(&JobEvent::NeedsSourceChoice { job: "j1".into() }));
        let fallback = std::iter::from_fn(|| rx.try_recv().ok()).find_map(|e| match e {
            DownloadEvent::AutoDownload(AutoDownloadEvent::FallbackToManual {
                search_id,
                reason,
                ..
            }) => Some((search_id, reason)),
            _ => None,
        });
        assert_eq!(
            fallback,
            Some(("s1".to_string(), ManualReason::NoConfidentMatch))
        );
    }

    #[tokio::test]
    async fn an_auto_download_given_stored_candidates_picks_from_them_without_searching() {
        let (ledger, mut recorded) = Ledger::recording();
        let ctx = test_ctx("auto-found");
        let mut rx = crate::globals::get_or_create_user_channel(&ctx.id())
            .await
            .subscribe();
        let folder = Folder {
            id: "f1".into(),
            user_id: ctx.user_id.clone(),
            name: "Music".into(),
            path: "/music".into(),
        };
        let stored = vec![group(
            "peer_a",
            vec![item("peer_a", "Wake Up", "a/07.flac")],
            0.2,
        )];
        // A search of this backend would fail: starting one is refused.
        let stub = StubBackend::new(vec![]);
        stub.fail_search_start(SoulseekError::InvalidResponse("refused".into()));
        let a: Arc<dyn DownloadBackend> = stub;
        let run = AutoRun {
            batch_id: "b1".into(),
            job: "j1".into(),
            search_id: "s1".into(),
            import_mode: ImportMode::Singleton,
            found: Some(stored.clone()),
        };

        run_search(
            ledger,
            ctx,
            folder,
            DownloadQuery::new(vec![]),
            usable(vec![("a".into(), a)]),
            &StubBackends::default(),
            run,
        )
        .await;

        assert_eq!(
            recorded.events(),
            vec![JobEvent::NeedsSourceChoice { job: "j1".into() }]
        );
        let events: Vec<AutoDownloadEvent> = std::iter::from_fn(|| rx.try_recv().ok())
            .filter_map(|e| match e {
                DownloadEvent::AutoDownload(event) => Some(event),
                _ => None,
            })
            .collect();
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, AutoDownloadEvent::Searching { .. })),
            "no search runs"
        );
        let offered = events.into_iter().find_map(|e| match e {
            AutoDownloadEvent::FallbackToManual { results, .. } => Some(results),
            _ => None,
        });
        assert_eq!(offered, Some(stored));
    }

    /// `ctx`'s folder at `dir`.
    fn folder_at(dir: &tempfile::TempDir, ctx: &UserCtx) -> Folder {
        Folder {
            id: "f1".into(),
            user_id: ctx.user_id.clone(),
            name: "Music".into(),
            path: dir.path().to_string_lossy().into_owned(),
        }
    }

    // Paused: search_ranked waits SEARCH_POLL_INTERVAL before each poll.
    #[tokio::test(start_paused = true)]
    async fn an_auto_download_sends_the_best_source_to_the_backend_that_found_it() {
        let (ledger, mut recorded) = Ledger::recording();
        let ctx = test_ctx("auto-routed");
        let dir = tempfile::tempdir().unwrap();
        let found = |backend: &str, peer: &str, score| {
            let items = vec![item_on(backend, peer, "Wake Up", "07.flac")];
            vec![group(peer, items, score)]
        };
        let (a, b) = (
            StubBackend::new(vec![ScriptedOutcome::Enqueued]),
            StubBackend::new(vec![ScriptedOutcome::Enqueued]),
        );
        a.script_polls(vec![Ok(search_result(
            "search",
            SearchState::Completed,
            found("a", "peer_a", 0.8),
        ))]);
        b.script_polls(vec![Ok(search_result(
            "search",
            SearchState::Completed,
            found("b", "peer_b", 0.9),
        ))]);
        let backends = StubBackends::default()
            .with("a", a.clone())
            .with("b", b.clone());
        let run = AutoRun {
            batch_id: "b1".into(),
            job: "j1".into(),
            search_id: "s1".into(),
            import_mode: ImportMode::Singleton,
            found: None,
        };

        run_search(
            ledger,
            ctx.clone(),
            folder_at(&dir, &ctx),
            DownloadQuery::new(vec![]),
            usable(vec![
                ("a".into(), a.clone() as Arc<dyn DownloadBackend>),
                ("b".into(), b.clone() as Arc<dyn DownloadBackend>),
            ]),
            &backends,
            run,
        )
        .await;

        assert_eq!(backends.asked(), vec!["b".to_string()]);
        assert_eq!(b.requests().len(), 1);
        assert!(a.requests().is_empty());
        let watched: Vec<(Option<String>, Option<String>)> = recorded
            .events()
            .into_iter()
            .filter_map(|e| match e {
                JobEvent::Slots {
                    state: JobState::Downloading,
                    rows,
                } => Some(rows),
                _ => None,
            })
            .flatten()
            .map(|row| (row.batch_id, row.backend))
            .collect();
        assert_eq!(watched, vec![(Some("b1".into()), Some("b".into()))]);
    }

    #[tokio::test]
    async fn an_auto_download_names_each_format_of_a_mixed_source() {
        let (ledger, _recorded) = Ledger::recording();
        let ctx = test_ctx("auto-mixed");
        let mut rx = crate::globals::get_or_create_user_channel(&ctx.id())
            .await
            .subscribe();
        let dir = tempfile::tempdir().unwrap();
        let file = |title: &str, ext: &str| {
            let mut item = item_on("a", "peer_a", title, &format!("{title}.{ext}"));
            item.facts.extension = Some(ext.into());
            item
        };
        let items = vec![
            file("Wake Up", "flac"),
            file("Come Over", "mp3"),
            file("Night Bus", "flac"),
        ];
        let a = StubBackend::new(vec![ScriptedOutcome::Enqueued]);
        let run = AutoRun {
            batch_id: "b1".into(),
            job: "j1".into(),
            search_id: "s1".into(),
            import_mode: ImportMode::Singleton,
            found: Some(vec![group("peer_a", items, 0.9)]),
        };

        run_search(
            ledger,
            ctx.clone(),
            folder_at(&dir, &ctx),
            DownloadQuery::new(vec![]),
            usable(vec![("a".into(), a.clone() as Arc<dyn DownloadBackend>)]),
            &StubBackends::default().with("a", a.clone()),
            run,
        )
        .await;

        let quality = std::iter::from_fn(|| rx.try_recv().ok()).find_map(|e| match e {
            DownloadEvent::AutoDownload(AutoDownloadEvent::PickedSource { quality, .. }) => {
                Some(quality)
            }
            _ => None,
        });
        assert_eq!(quality.as_deref(), Some("flac + mp3"));
    }

    #[tokio::test]
    async fn an_auto_download_whose_backend_cannot_be_looked_up_fails_at_enqueue() {
        let (ledger, mut recorded) = Ledger::recording();
        let ctx = test_ctx("auto-unresolved");
        let dir = tempfile::tempdir().unwrap();
        let stored = vec![group(
            "peer_b",
            vec![item_on("b", "peer_b", "Wake Up", "b/07.flac")],
            0.9,
        )];
        let a = StubBackend::new(vec![ScriptedOutcome::Enqueued]);
        let backends = StubBackends::default().with("a", a.clone());
        let unset =
            BackendLookupError::Backend(SoulseekError::NotConfigured(MissingSetting::Url).into());
        backends.fail("b", unset.clone());
        let run = AutoRun {
            batch_id: "b1".into(),
            job: "j1".into(),
            search_id: "s1".into(),
            import_mode: ImportMode::Singleton,
            found: Some(stored),
        };

        run_search(
            ledger,
            ctx.clone(),
            folder_at(&dir, &ctx),
            DownloadQuery::new(vec![]),
            usable(vec![("a".into(), a.clone() as Arc<dyn DownloadBackend>)]),
            &backends,
            run,
        )
        .await;

        assert_eq!(
            recorded.events(),
            vec![JobEvent::Ended {
                job: "j1".into(),
                state: JobState::Failed,
                failure: Some(backend_unavailable(Stage::Enqueue, &unset)),
            }]
        );
        assert_eq!(backends.asked(), vec!["b".to_string()]);
        assert!(a.specs().is_empty() && a.requests().is_empty());
    }

    #[tokio::test]
    async fn a_resumed_auto_download_of_a_lastfm_album_fails_with_a_message_to_search_again() {
        let db = crate::db::test_db::migrated().await;
        let folder_id = crate::core::folder_of(&db, "auto-lastfm").await;
        let folder = Folder::get_by_id_in(&db, &folder_id)
            .await
            .unwrap()
            .unwrap();
        let ledger = Ledger::start(db.clone());
        let ctx = test_ctx("auto-lastfm");
        ledger
            .create(
                NewJob {
                    id: "j1".into(),
                    user: ctx.id(),
                    folder_id,
                    wanted: DownloadQuery::new(vec![]),
                    import_mode: ImportMode::Singleton,
                    state: JobState::Searching,
                    search_id: None,
                    picked: vec![],
                    kind: JobKind::Album,
                    options: None,
                },
                None,
            )
            .await
            .unwrap();
        let mut rx = crate::globals::get_or_create_user_channel(&ctx.id())
            .await
            .subscribe();
        // A search of this backend would fail: starting one is refused.
        let stub = StubBackend::new(vec![]);
        stub.fail_search_start(SoulseekError::InvalidResponse("refused".into()));
        let a: Arc<dyn DownloadBackend> = stub;
        let run = AutoRun {
            batch_id: "b1".into(),
            job: "j1".into(),
            search_id: "s1".into(),
            import_mode: ImportMode::Singleton,
            found: None,
        };
        let album = shared::metadata::Album {
            id: "lastfm:album:marrow choir:winter songs".into(),
            title: "Winter Songs".into(),
            artist: "Marrow Choir".into(),
            release_date: None,
            mbid: None,
            cover_url: None,
            release_types: None,
            first_release_date: None,
        };

        run_search(
            ledger.clone(),
            ctx,
            folder,
            DownloadQuery::new(vec![]).album(album),
            usable(vec![("a".into(), a)]),
            &StubBackends::default(),
            run,
        )
        .await;
        ledger.settled().await;

        // No tab knows a resumed job's batch, so get_jobs is where the message is read.
        let (state, stored): (String, String) =
            sqlx::query_as("SELECT state, failure FROM jobs WHERE id = 'j1'")
                .fetch_one(&db)
                .await
                .unwrap();
        let stored: Failure = serde_json::from_str(&stored).unwrap();
        assert_eq!(state, JobState::Failed.as_str());
        let failed = std::iter::from_fn(|| rx.try_recv().ok())
            .find_map(|e| match e {
                DownloadEvent::AutoDownload(AutoDownloadEvent::Failed { failure, .. }) => {
                    Some(failure)
                }
                _ => None,
            })
            .unwrap();
        assert_eq!(
            (failed.code, failed.message.as_str()),
            (
                FailureCode::MetadataNotFound,
                "'Winter Songs' came from a Last.fm search, which Soulbeet no longer uses: search for it again"
            )
        );
        assert_eq!(stored, failed);
    }

    /// A stub's search that finds one group of `peer` on `backend`, scoring `score`.
    fn finds(stub: &StubBackend, backend: &str, peer: &str, score: f64) {
        let items = vec![item_on(backend, peer, "Wake Up", "07.opus")];
        stub.script_polls(vec![Ok(search_result(
            "search",
            SearchState::Completed,
            vec![group(peer, items, score)],
        ))]);
    }

    /// The results of the run's FallbackToManual event, by source, and its reason; None when
    /// there was none.
    fn offered(
        rx: &mut tokio::sync::broadcast::Receiver<DownloadEvent>,
    ) -> Option<(Vec<String>, ManualReason)> {
        std::iter::from_fn(|| rx.try_recv().ok()).find_map(|e| match e {
            DownloadEvent::AutoDownload(AutoDownloadEvent::FallbackToManual {
                results,
                reason,
                ..
            }) => Some((results.into_iter().map(|g| g.source).collect(), reason)),
            _ => None,
        })
    }

    /// What `pick` says of one slskd group scoring `primary` and one YouTube Music group scoring
    /// `lossy`, for a user who takes lossy files as `fallback`.
    fn picked(primary: f64, lossy: f64, fallback: LossyFallback) -> Result<usize, ManualReason> {
        let groups = vec![
            group(
                "peer_a",
                vec![item_on("slskd", "peer_a", "Wake Up", "07.flac")],
                primary,
            ),
            group(
                "ytm:album",
                vec![item_on("ytdlp", "ytm:album", "Wake Up", "07.opus")],
                lossy,
            ),
        ];
        pick(&groups, fallback, 1)
    }

    #[test]
    fn the_pick_says_lossy_only_when_only_a_lossy_group_is_confident_and_the_user_is_asked() {
        let lossy_only = Err(ManualReason::LossyOnly {
            backend: "ytdlp".into(),
        });
        assert_eq!(picked(0.5, 0.9, LossyFallback::Ask), lossy_only);
        assert_eq!(picked(0.5, 0.7, LossyFallback::Ask), lossy_only);
        assert_eq!(picked(0.5, 0.9, LossyFallback::Auto), Ok(1));
        assert_eq!(picked(0.8, 0.9, LossyFallback::Ask), Ok(0));
        let none = Err(ManualReason::NoConfidentMatch);
        assert_eq!(picked(0.5, 0.69, LossyFallback::Ask), none);
        assert_eq!(picked(0.5, 0.6, LossyFallback::Auto), none);
        assert_eq!(picked(0.5, 0.9, LossyFallback::Never), none);
    }

    fn auto_run(found: Option<Vec<DownloadableGroup>>) -> AutoRun {
        AutoRun {
            batch_id: uuid::Uuid::new_v4().to_string(),
            job: "j1".into(),
            search_id: "s1".into(),
            import_mode: ImportMode::Singleton,
            found,
        }
    }

    /// slskd's stub and YouTube Music's, searched as the tiers they are in, for a user who takes
    /// lossy files as `lossy`.
    fn tiers(
        slskd: &Arc<StubBackend>,
        youtube: &Arc<StubBackend>,
        lossy: LossyFallback,
    ) -> (Usable, StubBackends) {
        let usable = Usable {
            primary: vec![("slskd".into(), slskd.clone() as Arc<dyn DownloadBackend>)],
            last_resort: vec![("ytdlp".into(), youtube.clone() as Arc<dyn DownloadBackend>)],
            lossy,
        };
        let backends = StubBackends::default()
            .with("slskd", slskd.clone())
            .with("ytdlp", youtube.clone());
        (usable, backends)
    }

    // Paused: a tier's search waits SEARCH_POLL_INTERVAL before each poll.
    #[tokio::test(start_paused = true)]
    async fn a_confident_source_is_picked_and_the_lossy_backend_never_searched() {
        let (ledger, _recorded) = Ledger::recording();
        let ctx = test_ctx("tier-confident");
        let dir = tempfile::tempdir().unwrap();
        let slskd = StubBackend::new(vec![ScriptedOutcome::Enqueued]);
        let youtube = StubBackend::new(vec![ScriptedOutcome::Enqueued]);
        finds(&slskd, "slskd", "peer_a", 0.9);
        finds(&youtube, "ytdlp", "ytm:album", 0.95);
        let (usable, backends) = tiers(&slskd, &youtube, LossyFallback::Auto);

        let folder = folder_at(&dir, &ctx);
        let query = DownloadQuery::new(vec![]);
        run_search(
            ledger,
            ctx,
            folder,
            query,
            usable,
            &backends,
            auto_run(None),
        )
        .await;

        assert!(youtube.specs().is_empty(), "YouTube Music was searched");
        assert_eq!(slskd.requests().len(), 1);
        assert!(youtube.requests().is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn without_a_confident_source_the_lossy_groups_come_after_every_other_one() {
        let (ledger, _recorded) = Ledger::recording();
        let ctx = test_ctx("tier-ask");
        let mut rx = crate::globals::get_or_create_user_channel(&ctx.id())
            .await
            .subscribe();
        let dir = tempfile::tempdir().unwrap();
        let slskd = StubBackend::new(vec![ScriptedOutcome::Enqueued]);
        let youtube = StubBackend::new(vec![ScriptedOutcome::Enqueued]);
        finds(&slskd, "slskd", "peer_a", 0.5);
        // It scores better, and still comes last.
        finds(&youtube, "ytdlp", "ytm:album", 0.95);
        let (usable, backends) = tiers(&slskd, &youtube, LossyFallback::Ask);

        let folder = folder_at(&dir, &ctx);
        let query = DownloadQuery::new(vec![]);
        run_search(
            ledger,
            ctx,
            folder,
            query,
            usable,
            &backends,
            auto_run(None),
        )
        .await;

        assert_eq!(youtube.specs().len(), 1);
        assert_eq!(
            offered(&mut rx),
            Some((
                vec!["peer_a".to_string(), "ytm:album".to_string()],
                ManualReason::LossyOnly {
                    backend: "ytdlp".into()
                }
            ))
        );
        assert!(slskd.requests().is_empty() && youtube.requests().is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn a_user_who_takes_lossy_files_automatically_gets_one_that_never_replaces_a_copy() {
        let (ledger, mut recorded) = Ledger::recording();
        let ctx = test_ctx("tier-auto");
        let dir = tempfile::tempdir().unwrap();
        let slskd = StubBackend::new(vec![ScriptedOutcome::Enqueued]);
        let youtube = StubBackend::new(vec![ScriptedOutcome::Enqueued]);
        finds(&slskd, "slskd", "peer_a", 0.5);
        finds(&youtube, "ytdlp", "ytm:album", 0.8);
        let (usable, backends) = tiers(&slskd, &youtube, LossyFallback::Auto);

        let folder = folder_at(&dir, &ctx);
        let query = DownloadQuery::new(vec![]);
        let user = ctx.id();
        run_search(
            ledger,
            ctx,
            folder,
            query,
            usable,
            &backends,
            auto_run(None),
        )
        .await;

        assert_eq!(youtube.requests().len(), 1);
        assert!(slskd.requests().is_empty());
        let watched: Vec<Option<String>> = (recorded.events().into_iter())
            .filter_map(|e| match e {
                JobEvent::Slots {
                    state: JobState::Downloading,
                    rows,
                } => Some(rows),
                _ => None,
            })
            .flatten()
            .map(|row| row.backend)
            .collect();
        assert_eq!(watched, vec![Some("ytdlp".to_string())]);
        // Its batch skips what the library has, so beets never removes a copy for it.
        let youtube: Arc<dyn DownloadBackend> = youtube;
        let key = crate::server_fns::download::test_support::key(&youtube, "ytm:album", "07.opus");
        let probe = crate::transfer_registry::BatchRef::new(
            crate::transfer_registry::TransferOwner {
                user_id: user,
                batch_id: "probe".into(),
            },
            "probe".into(),
            dir.path().to_path_buf(),
            ImportMode::Singleton,
            "ytdlp".into(),
        );
        let claim = crate::transfer_registry::TransferRegistry::global().claim(&[key], &probe);
        assert_eq!(claim.mine.len(), 1);
        assert_eq!(claim.mine[0].1.duplicates, DuplicateRule::Skip);
    }

    #[tokio::test(start_paused = true)]
    async fn with_slskd_down_a_user_who_is_asked_gets_the_lossy_groups_to_pick_from() {
        let (ledger, _recorded) = Ledger::recording();
        let ctx = test_ctx("tier-alone");
        let mut rx = crate::globals::get_or_create_user_channel(&ctx.id())
            .await
            .subscribe();
        let dir = tempfile::tempdir().unwrap();
        let youtube = StubBackend::new(vec![ScriptedOutcome::Enqueued]);
        finds(&youtube, "ytdlp", "ytm:album", 0.9);
        let usable = Usable {
            primary: vec![],
            last_resort: vec![("ytdlp".into(), youtube.clone() as Arc<dyn DownloadBackend>)],
            lossy: LossyFallback::Ask,
        };
        let backends = StubBackends::default().with("ytdlp", youtube.clone());

        let folder = folder_at(&dir, &ctx);
        let query = DownloadQuery::new(vec![]);
        run_search(
            ledger,
            ctx,
            folder,
            query,
            usable,
            &backends,
            auto_run(None),
        )
        .await;

        assert_eq!(
            offered(&mut rx),
            Some((
                vec!["ytm:album".to_string()],
                ManualReason::LossyOnly {
                    backend: "ytdlp".into()
                }
            ))
        );
        assert!(youtube.requests().is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn a_user_who_is_asked_gets_no_confident_match_when_the_lossy_group_scores_under_the_floor(
    ) {
        let (ledger, _recorded) = Ledger::recording();
        let ctx = test_ctx("tier-ask-weak");
        let mut rx = crate::globals::get_or_create_user_channel(&ctx.id())
            .await
            .subscribe();
        let dir = tempfile::tempdir().unwrap();
        let slskd = StubBackend::new(vec![ScriptedOutcome::Enqueued]);
        let youtube = StubBackend::new(vec![ScriptedOutcome::Enqueued]);
        finds(&slskd, "slskd", "peer_a", 0.5);
        finds(&youtube, "ytdlp", "ytm:album", 0.6);
        let (usable, backends) = tiers(&slskd, &youtube, LossyFallback::Ask);

        let folder = folder_at(&dir, &ctx);
        let query = DownloadQuery::new(vec![]);
        run_search(
            ledger,
            ctx,
            folder,
            query,
            usable,
            &backends,
            auto_run(None),
        )
        .await;

        assert_eq!(youtube.specs().len(), 1);
        assert_eq!(
            offered(&mut rx),
            Some((
                vec!["peer_a".to_string(), "ytm:album".to_string()],
                ManualReason::NoConfidentMatch
            ))
        );
    }

    #[tokio::test]
    async fn stored_lossy_candidates_are_left_out_for_a_user_who_never_takes_them() {
        let (ledger, _recorded) = Ledger::recording();
        let ctx = test_ctx("tier-never");
        let mut rx = crate::globals::get_or_create_user_channel(&ctx.id())
            .await
            .subscribe();
        let dir = tempfile::tempdir().unwrap();
        let slskd = StubBackend::new(vec![ScriptedOutcome::Enqueued]);
        let youtube = StubBackend::new(vec![ScriptedOutcome::Enqueued]);
        let stored = vec![
            group(
                "peer_a",
                vec![item_on("slskd", "peer_a", "Wake Up", "07.flac")],
                0.4,
            ),
            group(
                "ytm:album",
                vec![item_on("ytdlp", "ytm:album", "Wake Up", "07.opus")],
                0.9,
            ),
        ];
        let (usable, backends) = tiers(&slskd, &youtube, LossyFallback::Never);
        let usable = Usable {
            last_resort: vec![],
            ..usable
        };

        let folder = folder_at(&dir, &ctx);
        let query = DownloadQuery::new(vec![]);
        let run = auto_run(Some(stored));
        run_search(ledger, ctx, folder, query, usable, &backends, run).await;

        assert_eq!(
            offered(&mut rx),
            Some((vec!["peer_a".to_string()], ManualReason::NoConfidentMatch))
        );
        assert!(youtube.requests().is_empty());
    }

    #[test]
    fn deprioritize_failing_peers_prefers_clean_sources_and_keeps_flagged_fallback() {
        let mut groups = vec![
            group(
                "flaky_peer",
                vec![item_on("slskd", "flaky_peer", "Wake Up", "01.flac")],
                0.95,
            ),
            group(
                "clean_peer",
                vec![item_on("slskd", "clean_peer", "Wake Up", "01.flac")],
                0.82,
            ),
            group(
                "ytm:clean",
                vec![item_on("ytdlp", "ytm:clean", "Wake Up", "01.opus")],
                0.88,
            ),
        ];
        let failures = HashMap::from([("flaky_peer".to_string(), FLAGGED_FAILURES)]);
        deprioritize_failing_peers(&mut groups, &failures);

        let sources: Vec<&str> = groups.iter().map(|g| g.source.as_str()).collect();
        assert_eq!(sources, vec!["clean_peer", "flaky_peer", "ytm:clean"]);
        // Auto-pick chooses clean_peer (index 0) ahead of flaky_peer.
        assert_eq!(pick(&groups, LossyFallback::Ask, 1), Ok(0));

        // When only a flagged peer passes threshold, fallback still picks it.
        let mut only_flagged = vec![group(
            "flaky_peer",
            vec![item_on("slskd", "flaky_peer", "Wake Up", "01.flac")],
            0.95,
        )];
        deprioritize_failing_peers(&mut only_flagged, &failures);
        assert_eq!(pick(&only_flagged, LossyFallback::Ask, 1), Ok(0));
    }

    #[tokio::test]
    async fn web_auto_download_persists_search_stats_and_avoids_recently_failing_peer() {
        use crate::auth::UserId;
        use crate::ledger::JobKind;
        use shared::download::{DownloadProgress, JobSlot, SearchResult, SearchStats};

        let db = crate::db::test_db::migrated().await;
        let ctx = test_ctx("alice");
        let dir = tempfile::tempdir().unwrap();
        let folder_id = crate::core::folder_of(&db, "alice").await;
        let folder = Folder {
            id: folder_id.clone(),
            user_id: ctx.user_id.clone(),
            name: "Music".into(),
            path: dir.path().to_string_lossy().into_owned(),
        };
        let ledger = Ledger::start(db.clone());

        // Seed FLAGGED_FAILURES recent transfer failures for "flaky_peer".
        for idx in 0..FLAGGED_FAILURES {
            let job_id = format!("prior-fail-{idx}");
            ledger
                .create(
                    NewJob {
                        id: job_id.clone(),
                        user: UserId::new("alice"),
                        folder_id: folder_id.clone(),
                        wanted: DownloadQuery::new(vec![]),
                        import_mode: ImportMode::Singleton,
                        state: JobState::Queued,
                        search_id: None,
                        picked: vec![(0, item_on("slskd", "flaky_peer", "Old", "old.flac"))],
                        kind: JobKind::Track,
                        options: None,
                    },
                    None,
                )
                .await
                .unwrap();
            let row = DownloadProgress::failed(
                format!("t-{idx}"),
                "flaky_peer".into(),
                "old.flac".into(),
                Failure::new(
                    FailureCode::PeerOffline,
                    Stage::Transfer,
                    RetryAdvice::OtherSource,
                    "peer offline",
                ),
            )
            .with_job(JobSlot {
                job: job_id,
                slot: 0,
            });
            ledger.record(JobEvent::Slots {
                state: JobState::Failed,
                rows: vec![row],
            });
        }
        ledger.settled().await;

        // Create the new web auto-download job and search record.
        ledger
            .create(
                NewJob {
                    id: "auto-job-1".into(),
                    user: UserId::new("alice"),
                    folder_id: folder_id.clone(),
                    wanted: DownloadQuery::new(vec![]),
                    import_mode: ImportMode::Singleton,
                    state: JobState::Searching,
                    search_id: Some("auto-search-1".into()),
                    picked: vec![],
                    kind: JobKind::Track,
                    options: None,
                },
                Some(NewSearch {
                    id: "auto-search-1".into(),
                    user: UserId::new("alice"),
                    backend: None,
                    query: DownloadQuery::new(vec![]),
                    spec: None,
                }),
            )
            .await
            .unwrap();

        let mut scripted_stats = SearchStats {
            query_text: "Kowloon Wake Up".into(),
            response_count: 5,
            file_count: 8,
            locked_file_count: 1,
            not_audio: 1,
            below_floor: 2,
            ..Default::default()
        };
        scripted_stats.record_rejection(
            "bad_peer",
            "01 - Wake Up (Live).flac",
            Some(0.54),
            "version_veto",
        );

        let slskd = StubBackend::new(vec![ScriptedOutcome::Enqueued]);
        slskd.script_polls(vec![Ok(SearchResult {
            stats: scripted_stats.clone(),
            ..search_result(
                "search",
                SearchState::Completed,
                vec![
                    group(
                        "flaky_peer",
                        vec![item_on("slskd", "flaky_peer", "Wake Up", "flaky/01.flac")],
                        0.95,
                    ),
                    group(
                        "clean_peer",
                        vec![item_on("slskd", "clean_peer", "Wake Up", "clean/01.flac")],
                        0.82,
                    ),
                ],
            )
        })]);
        let backends = StubBackends::default().with("slskd", slskd.clone());
        let run = AutoRun {
            batch_id: "b-auto-1".into(),
            job: "auto-job-1".into(),
            search_id: "auto-search-1".into(),
            import_mode: ImportMode::Singleton,
            found: None,
        };

        run_search(
            ledger.clone(),
            ctx.clone(),
            folder,
            DownloadQuery::new(vec![]),
            usable(vec![("slskd".into(), slskd.clone() as Arc<dyn DownloadBackend>)]),
            &backends,
            run,
        )
        .await;
        ledger.settled().await;

        // Verify SearchStats were persisted onto the stored search row.
        let stored = store::search_of(&db, "auto-search-1", &ctx.id())
            .await
            .unwrap()
            .expect("search stored");
        assert_eq!(stored.stats, Some(scripted_stats));

        // Verify clean_peer was picked and enqueued instead of higher-scoring flaky_peer.
        assert_eq!(slskd.requests().len(), 1);
        let attempts = store::attempts_of(&db, "auto-job-1").await.unwrap();
        assert_eq!(attempts.len(), 1);
        assert_eq!(attempts[0].1.len(), 1);
        assert_eq!(attempts[0].1[0].source.as_deref(), Some("clean_peer"));
    }

    #[test]
    fn pick_rejects_incomplete_albums_and_accepts_complete_albums_and_singles() {
        let make_items = |source: &str, count: usize| -> Vec<shared::download::DownloadableItem> {
            (1..=count)
                .map(|i| item_on("slskd", source, &format!("Track {i}"), &format!("{i:02}.flac")))
                .collect()
        };

        // 4/16 FLAC album (even with a high score OR realistic penalized score) -> IncompleteAlbum.
        let mut four_of_16_high = group("peer_a", make_items("peer_a", 4), 0.90);
        four_of_16_high.expected_count = Some(16);
        assert_eq!(
            pick(&[four_of_16_high.clone()], LossyFallback::Ask, 16),
            Err(ManualReason::IncompleteAlbum {
                found: 4,
                expected: 16,
            })
        );

        let mut four_of_16_penalized = group("peer_a", make_items("peer_a", 4), 0.19);
        four_of_16_penalized.expected_count = Some(16);
        assert_eq!(
            pick(&[four_of_16_penalized.clone()], LossyFallback::Ask, 16),
            Err(ManualReason::IncompleteAlbum {
                found: 4,
                expected: 16,
            })
        );
        // Falls back to group.expected_count when query_tracks is 0.
        assert_eq!(
            pick(&[four_of_16_penalized], LossyFallback::Ask, 0),
            Err(ManualReason::IncompleteAlbum {
                found: 4,
                expected: 16,
            })
        );

        // Complete 16/16 album -> Ok.
        let mut complete_16 = group("peer_full", make_items("peer_full", 16), 0.88);
        complete_16.expected_count = Some(16);
        assert_eq!(
            pick(&[four_of_16_high, complete_16], LossyFallback::Ask, 16),
            Ok(1)
        );

        // Single-track query is unaffected by album completeness gate.
        let single = group("peer_single", make_items("peer_single", 1), 0.85);
        assert_eq!(pick(&[single], LossyFallback::Ask, 1), Ok(0));
    }

    #[tokio::test(start_paused = true)]
    async fn run_search_falls_back_with_incomplete_album_reason_instead_of_auto_downloading() {
        let (ledger, mut recorded) = Ledger::recording();
        let ctx = test_ctx("auto-incomplete");
        let mut rx = crate::globals::get_or_create_user_channel(&ctx.id())
            .await
            .subscribe();
        let dir = tempfile::tempdir().unwrap();
        let slskd = StubBackend::new(vec![ScriptedOutcome::Enqueued]);

        let tracks: Vec<shared::metadata::Track> = (1..=16)
            .map(|i| shared::metadata::Track {
                id: format!("t{i}"),
                title: format!("Track {i}"),
                artist: "Marrow Choir".into(),
                album_id: Some("alb-16".into()),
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
        let partial_items: Vec<shared::download::DownloadableItem> = (1..=4)
            .map(|i| item_on("slskd", "peer_partial", &format!("Track {i}"), &format!("{i:02}.flac")))
            .collect();
        let mut partial_group = group("peer_partial", partial_items, 0.90);
        partial_group.expected_count = Some(16);
        slskd.script_polls(vec![Ok(search_result(
            "search",
            SearchState::Completed,
            vec![partial_group],
        ))]);
        let backends = StubBackends::default().with("slskd", slskd.clone());
        let query = DownloadQuery::new(tracks);

        run_search(
            ledger,
            ctx.clone(),
            folder_at(&dir, &ctx),
            query,
            usable(vec![("slskd".into(), slskd.clone() as Arc<dyn DownloadBackend>)]),
            &backends,
            auto_run(None),
        )
        .await;

        assert!(
            slskd.requests().is_empty(),
            "incomplete 4/16 album must never auto-download"
        );
        assert!(recorded
            .events()
            .contains(&JobEvent::NeedsSourceChoice { job: "j1".into() }));
        assert_eq!(
            offered(&mut rx),
            Some((
                vec!["peer_partial".to_string()],
                ManualReason::IncompleteAlbum {
                    found: 4,
                    expected: 16,
                }
            ))
        );
    }

    #[tokio::test]
    async fn auto_download_passes_catalog_durations_and_lossy_policy_to_enqueue() {
        use crate::transfer_registry::{BatchRef, TransferOwner, TransferRegistry};
        use crate::server_fns::download::test_support::key;

        let (ledger, _recorded) = Ledger::recording();
        let ctx = test_ctx("auto-catalog-dur");
        let dir = tempfile::tempdir().unwrap();
        let slskd = StubBackend::new(vec![ScriptedOutcome::Enqueued]);
        let backend: Arc<dyn DownloadBackend> = slskd.clone();

        // Join a running batch so no monitor spawns and we can inspect AddedSlot directly.
        let running = BatchRef::new(
            TransferOwner {
                user_id: ctx.id(),
                batch_id: uuid::Uuid::new_v4().to_string(),
            },
            "Come Over".into(),
            dir.path().to_path_buf(),
            ImportMode::Album,
            "slskd".into(),
        );
        TransferRegistry::global().claim(&[key(&backend, "peer_a", "auto_dur/01.flac")], &running);

        let track = |id: &str, title: &str, dur: &str| shared::metadata::Track {
            id: id.into(),
            title: title.into(),
            artist: "Kowloon".into(),
            album_id: Some("rel-1".into()),
            album_title: Some("Come Over".into()),
            release_date: None,
            duration: Some(dur.into()),
            mbid: None,
            release_mbid: None,
            key: None,
            disc: None,
            position: None,
        };
        let query = DownloadQuery::new(vec![
            track("t1", "One", "04:00"),
            track("t2", "Two", "03:45"),
        ]);

        let mut picked_one = item_on("slskd", "peer_a", "One", "auto_dur/01.flac");
        picked_one.duration = Some(30); // lying 30s preview duration
        let mut picked_two = item_on("slskd", "peer_a", "Two", "auto_dur/02.flac");
        picked_two.duration = None; // AirDC++-style missing duration

        let mut mp3_alt = item_on("slskd", "peer_mp3", "Two", "alt/02.mp3");
        mp3_alt.quality = "320kbps MP3".into();
        mp3_alt.facts.extension = Some("mp3".into());
        mp3_alt.facts.bitrate_kbps = Some(320);

        let stored = vec![
            group("peer_a", vec![picked_one, picked_two], 0.92),
            group("peer_mp3", vec![mp3_alt], 0.75),
        ];
        let backends = StubBackends::default().with("slskd", slskd.clone());
        let run = AutoRun {
            import_mode: ImportMode::Album,
            ..auto_run(Some(stored))
        };
        let usable = Usable {
            primary: vec![("slskd".into(), backend)],
            last_resort: vec![],
            lossy: LossyFallback::Never,
        };

        run_search(
            ledger,
            ctx.clone(),
            folder_at(&dir, &ctx),
            query,
            usable,
            &backends,
            run,
        )
        .await;

        let joined = running.inbox.take();
        assert_eq!(joined.len(), 1);
        assert_eq!(
            joined[0].expected_duration_s,
            Some(225),
            "catalog duration 03:45 (225s) must override peer None"
        );
        assert!(
            joined[0].alternates.is_empty(),
            "LossyFallback::Never must exclude MP3 failover alternates for a FLAC album"
        );
    }

    #[tokio::test]
    async fn run_search_acquires_and_releases_user_task_guard() {
        let uid = format!("auto-guard-{}", uuid::Uuid::new_v4());
        let ctx = test_ctx(&uid);
        let dir = tempfile::tempdir().unwrap();
        let (ledger, _recorded) = Ledger::recording();
        let run = auto_run(Some(vec![]));
        let usable = Usable {
            primary: vec![],
            last_resort: vec![],
            lossy: LossyFallback::Ask,
        };
        let backends = StubBackends::default();

        run_search(
            ledger,
            ctx.clone(),
            folder_at(&dir, &ctx),
            DownloadQuery {
                album: None,
                tracks: vec![],
                backend: None,
                direct: None,
            },
            usable,
            &backends,
            run,
        )
        .await;

        let map = crate::globals::USER_CHANNELS.read().await;
        let ch = map
            .get(&ctx.id())
            .expect("UserTaskGuard must register user channel");
        assert_eq!(
            ch.task_count(),
            0,
            "UserTaskGuard must unregister task when run_search exits"
        );
    }
}
