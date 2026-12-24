//! What became of each track of a playlist import: one answer per request however often it is
//! sent, an outcome for every position, and a second try for the refused ones at their places.

use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};
use shared::playlist_import::{
    CommitPlaylistImportRequest, CommitPlaylistImportResponse, ImportOutcome, ImportOutcomeStatus,
    ImportRefusal, RetryPlaylistImportRequest,
};
use tokio::sync::OnceCell;
use tokio::task::JoinHandle;
use tracing::warn;

use super::fill::{self, PlaylistTarget};
use super::import::{cancel_created_jobs, ensure_import, wanted_track};
use super::lock;
use crate::auth::UserCtx;
use crate::core::database_failure;
use crate::core::folders::for_user_in;
use crate::core::index::NavidromeOf;
use crate::core::jobs::runner::Acquire;
use crate::core::jobs::EnsureItem;
use crate::core::library::navidrome_for;
use crate::ledger::store::{self, BatchPlaylist};
use crate::ledger::OrderEntry;

/// How long a request sent again still gets the first one's answer.
const ANSWER_KEPT: Duration = Duration::from_secs(60 * 60);
/// How many answers a user has at most. The oldest goes first, one still awaited never.
const ANSWERS_PER_USER: usize = 8;

type Answer = Arc<OnceCell<CommitPlaylistImportResponse>>;

struct Kept {
    /// Hash of the whole request: another selection is another import.
    request: [u8; 32],
    since: Instant,
    answer: Answer,
}

static ANSWERS: LazyLock<Mutex<HashMap<String, Vec<Kept>>>> = LazyLock::new(Default::default);

fn answers() -> MutexGuard<'static, HashMap<String, Vec<Kept>>> {
    ANSWERS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The place for the answer to `request` of `user_id`, the one it already has when it was sent before.
fn answer_to(user_id: &str, request: [u8; 32]) -> Answer {
    let mut answers = answers();
    answers.retain(|_, kept| {
        kept.retain(|k| k.since.elapsed() < ANSWER_KEPT);
        !kept.is_empty()
    });
    let kept = answers.entry(user_id.to_string()).or_default();
    if let Some(same) = kept.iter().find(|k| k.request == request) {
        return same.answer.clone();
    }
    if kept.len() >= ANSWERS_PER_USER {
        if let Some(oldest) = kept.iter().position(|k| k.answer.initialized()) {
            kept.remove(oldest);
        }
    }
    let answer = Answer::default();
    kept.push(Kept {
        request,
        since: Instant::now(),
        answer: answer.clone(),
    });
    answer
}

/// Takes the place of a request that failed away, unless the same request waits for it.
fn forget(user_id: &str, failed: &Answer) {
    if let Some(kept) = answers().get_mut(user_id) {
        // The list and `failed` itself.
        kept.retain(|k| !Arc::ptr_eq(&k.answer, failed) || Arc::strong_count(failed) > 2);
    }
}

/// Runs `commit` to its end even when the browser leaves, and once per `request_id`: the same
/// request sent again waits for the first and gets its answer. A failed one runs again.
pub(crate) fn commit_once<F, Fut>(
    ctx: &UserCtx,
    req: CommitPlaylistImportRequest,
    commit: F,
) -> JoinHandle<Result<CommitPlaylistImportResponse, Failure>>
where
    F: FnOnce(CommitPlaylistImportRequest) -> Fut + Send + 'static,
    Fut: Future<Output = Result<CommitPlaylistImportResponse, Failure>> + Send + 'static,
{
    let user_id = ctx.user_id.clone();
    let answer = (req.request_id.as_ref())
        .and_then(|_| serde_json::to_vec(&req).ok())
        .map(|request| answer_to(&user_id, Sha256::digest(request).into()));
    tokio::spawn(async move {
        let Some(answer) = answer else {
            return commit(req).await;
        };
        let answered = answer.get_or_try_init(|| commit(req)).await.cloned();
        if answered.is_err() {
            forget(&user_id, &answer);
        }
        answered
    })
}

fn refusal_of(failure: &Failure) -> ImportRefusal {
    match (failure.code, failure.stage) {
        (FailureCode::RateLimited, Stage::Input) => ImportRefusal::DownloadLimit,
        (_, Stage::LibraryCheck) => ImportRefusal::LibraryCheck,
        _ => ImportRefusal::Other,
    }
}

/// The outcome of the item at `position`; a refused one can be tried again when the import
/// `keeps_order`, so its place is known.
pub(crate) fn outcome_of(position: usize, item: &EnsureItem, keeps_order: bool) -> ImportOutcome {
    let (status, reason) = match item {
        EnsureItem::InLibrary { .. } => (ImportOutcomeStatus::InLibrary, None),
        EnsureItem::Created { .. } => (ImportOutcomeStatus::Queued, None),
        EnsureItem::AlreadyRunning { .. } => (ImportOutcomeStatus::AlreadyRunning, None),
        EnsureItem::Refused(failure, _) => {
            (ImportOutcomeStatus::Refused, Some(refusal_of(failure)))
        }
    };
    ImportOutcome {
        position,
        status,
        reason,
        can_retry: keeps_order && reason.is_some(),
    }
}

/// The place still waits for its song: refused, and not taken by a try since.
pub(crate) fn is_open(entry: &OrderEntry) -> bool {
    entry.settled && entry.job_id.is_none() && entry.song_ids.is_empty()
}

fn invalid(msg: &str) -> Failure {
    Failure::new(
        FailureCode::InvalidInput,
        Stage::Input,
        RetryAdvice::NotRetryable,
        msg,
    )
}

async fn order_of_batch(
    acquire: &Acquire,
    ctx: &UserCtx,
    batch: &str,
) -> Result<BatchPlaylist, Failure> {
    (store::playlist_of(&acquire.db, batch, &ctx.id()).await)
        .map_err(|e| database_failure(Stage::Playlist, e))?
        .ok_or_else(|| {
            Failure::new(
                FailureCode::UnknownHandle,
                Stage::Input,
                RetryAdvice::NotRetryable,
                "This playlist import is no longer kept.",
            )
        })
}

/// Asks again for refused tracks of the caller's import, each at the place it had. A place a
/// try already took is left alone, so asking twice makes one job. Answers one outcome per
/// position asked for, in order.
pub(crate) async fn retry_refused(
    acquire: &Arc<Acquire>,
    navidrome: &dyn NavidromeOf,
    ctx: &UserCtx,
    req: RetryPlaylistImportRequest,
) -> Result<Vec<ImportOutcome>, Failure> {
    let batch = req.batch_id;
    let _one_at_a_time = lock(&format!("import-retry:{batch}")).await;
    let BatchPlaylist {
        playlist_id, order, ..
    } = order_of_batch(acquire, ctx, &batch).await?;
    let mut asked = BTreeMap::new();
    for retry in req.tracks {
        let Some(entry) = order.get(retry.position) else {
            return Err(invalid("That position is not part of this import."));
        };
        asked.insert(retry.position, (is_open(entry), retry.track));
    }
    if asked.is_empty() {
        return Err(invalid("Select at least one track to import."));
    }
    let (mut places, mut items) = (Vec::new(), Vec::new());
    for (position, (open, track)) in &asked {
        if *open {
            places.push(*position);
            items.push(wanted_track(track.clone())?);
        }
    }
    let mut refused: HashMap<usize, ImportOutcome> = HashMap::new();
    if !items.is_empty() {
        let folder = for_user_in(&acquire.db, &ctx.user_id).await?;
        let navi = navidrome_for(navidrome, ctx, Stage::Playlist).await?;
        // A playlist that went or fills itself is refused before any download starts.
        let target = PlaylistTarget::Existing(playlist_id.clone());
        drop((fill::prepare(&navi, ctx, &target).await).map_err(|refusal| refusal.failure())?);
        let ensured =
            ensure_import(acquire, navidrome, ctx, &folder.id, None, items, false).await?;
        let put = fill::put_back(
            &acquire.db,
            &acquire.ledger,
            &navi,
            ctx,
            &batch,
            &places,
            &ensured.items,
        )
        .await;
        if let Err(refusal) = put {
            cancel_created_jobs(acquire, ctx, &ensured.items).await;
            return Err(refusal.failure());
        }
        // An earlier failure to fill the playlist would keep these songs out of it.
        if let Err(e) = acquire.ledger.set_playlist_failure(&batch, None).await {
            warn!("Could not clear the playlist failure of batch {batch}: {e}");
        }
        for (position, item) in places.iter().zip(&ensured.items) {
            if matches!(item, EnsureItem::Refused(..)) {
                refused.insert(*position, outcome_of(*position, item, true));
            }
        }
        crate::events::notify_user(
            &ctx.id(),
            &[shared::events::StateDomain::Playlists],
            None,
            Some(playlist_id),
        );
    }
    let order = order_of_batch(acquire, ctx, &batch).await?.order;
    Ok((asked.into_keys())
        .map(|position| match refused.remove(&position) {
            Some(outcome) => outcome,
            None => ImportOutcome {
                position,
                status: match order.get(position) {
                    Some(entry) if entry.job_id.is_some() => ImportOutcomeStatus::Queued,
                    _ => ImportOutcomeStatus::InLibrary,
                },
                reason: None,
                can_retry: false,
            },
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use shared::playlist_import::{
        CommitPlaylistImportTrack, PlaylistImportTarget, RetryPlaylistImportTrack,
    };

    use super::*;
    use crate::core::playlists::import::commit_playlist_import;
    use crate::core::test_ctx;
    use crate::test_navidrome::{
        native_playlist, native_song, native_songs, playlist_body, playlist_rows, playlists_body,
        subsonic_failed, NavidromeFor, NavidromeStub, ADVENT, HOLY,
    };

    fn track(title: &str) -> CommitPlaylistImportTrack {
        CommitPlaylistImportTrack {
            artist: "Marrow Choir".into(),
            title: title.into(),
            album: None,
            duration_s: Some(263),
            recording_mbid: None,
        }
    }

    fn request(id: Option<&str>, titles: &[&str]) -> CommitPlaylistImportRequest {
        CommitPlaylistImportRequest {
            target: PlaylistImportTarget::Create {
                name: "Advent".into(),
                comment: None,
                allow_duplicate_name: false,
            },
            tracks: titles.iter().map(|title| track(title)).collect(),
            request_id: id.map(str::to_string),
        }
    }

    fn answer(name: &str) -> CommitPlaylistImportResponse {
        CommitPlaylistImportResponse {
            batch_id: None,
            playlist_id: "p".into(),
            playlist_name: name.into(),
            already_in_library: 1,
            queued_for_download: 0,
            already_running: 0,
            refused: 0,
            outcomes: vec![],
        }
    }

    /// Commits `req` for `user` with a slow import that counts its runs.
    fn slow(
        user: &str,
        req: CommitPlaylistImportRequest,
        runs: &Arc<AtomicUsize>,
    ) -> JoinHandle<Result<CommitPlaylistImportResponse, Failure>> {
        let runs = runs.clone();
        commit_once(&test_ctx(user), req, |_| async move {
            tokio::time::sleep(Duration::from_millis(40)).await;
            Ok(answer(&runs.fetch_add(1, Ordering::SeqCst).to_string()))
        })
    }

    #[tokio::test]
    async fn pressing_import_twice_makes_one_import() {
        let runs = Arc::new(AtomicUsize::new(0));
        let req = request(Some("twice"), &["One"]);
        let (first, second) = tokio::join!(
            slow("alice", req.clone(), &runs),
            slow("alice", req.clone(), &runs)
        );
        assert_eq!(first.unwrap().unwrap(), second.unwrap().unwrap());
        slow("alice", req.clone(), &runs).await.unwrap().unwrap();
        assert_eq!(runs.load(Ordering::SeqCst), 1);
        // Another listener, another selection and a client that names no request each import.
        slow("bob", req, &runs).await.unwrap().unwrap();
        let other = request(Some("twice"), &["Two"]);
        slow("alice", other, &runs).await.unwrap().unwrap();
        for _ in 0..2 {
            let unnamed = request(None, &["One"]);
            slow("alice", unnamed, &runs).await.unwrap().unwrap();
        }
        assert_eq!(runs.load(Ordering::SeqCst), 5);
    }

    #[tokio::test]
    async fn an_import_goes_on_when_the_window_closes_and_a_failed_one_runs_again() {
        let runs = Arc::new(AtomicUsize::new(0));
        let req = request(Some("closed"), &["One"]);
        drop(slow("alice", req.clone(), &runs));
        let answer = slow("alice", req, &runs).await.unwrap().unwrap();
        assert_eq!(answer.playlist_name, "0");
        assert_eq!(runs.load(Ordering::SeqCst), 1);

        let req = request(Some("failed"), &["One"]);
        let failed = commit_once(&test_ctx("alice"), req.clone(), |_| async {
            Err(invalid("Navidrome is away"))
        });
        assert!(failed.await.unwrap().is_err());
        assert!(slow("alice", req, &runs).await.unwrap().is_ok());
    }

    #[tokio::test]
    async fn only_the_last_few_answers_of_a_listener_are_kept() {
        let runs = Arc::new(AtomicUsize::new(0));
        let failed = commit_once(
            &test_ctx("carol"),
            request(Some("failed"), &["One"]),
            |_| async { Err(invalid("Navidrome is away")) },
        );
        assert!(failed.await.unwrap().is_err());
        let kept = || answers().get("carol").map_or(0, Vec::len);
        assert_eq!(kept(), 0);

        let nth = |n: usize| request(Some(&n.to_string()), &["One"]);
        for n in 0..=ANSWERS_PER_USER {
            slow("carol", nth(n), &runs).await.unwrap().unwrap();
        }
        assert_eq!(kept(), ANSWERS_PER_USER);
        let made = runs.load(Ordering::SeqCst);
        slow("carol", nth(1), &runs).await.unwrap().unwrap();
        assert_eq!(runs.load(Ordering::SeqCst), made);
        slow("carol", nth(0), &runs).await.unwrap().unwrap();
        assert_eq!(runs.load(Ordering::SeqCst), made + 1, "the oldest went");
    }

    #[test]
    fn a_song_over_the_download_limit_says_so() {
        let (failure, facts) = crate::core::jobs::over_limit(50);
        let refused = outcome_of(3, &EnsureItem::Refused(failure, facts), true);
        assert_eq!(refused.reason, Some(ImportRefusal::DownloadLimit));
        assert!(refused.can_retry);
    }

    const SNOW: (&str, &str) = ("6fKp2sQzR8vXyB3nMwLc1T", "Snow Lantern");

    /// Navidrome with `Advent` holding `songs`, answering every lookup but that of `Snow Lantern`.
    fn library(songs: &[(&str, &str)]) -> NavidromeStub {
        let navi = NavidromeStub::start();
        let holy = native_song(HOLY.0, "Marrow Choir", HOLY.1, 263.0, None);
        navi.answer_when(
            "/api/song",
            "title=Marrow+Choir+O+Holy+Night",
            200,
            &format!("[{holy}]"),
        );
        let present: Vec<(&str, bool)> = songs.iter().map(|(id, _)| (*id, false)).collect();
        navi.answer_when("/api/song", "id=", 200, &native_songs(&present));
        navi.answer("/rest/getPlaylists", &[&playlists_body(&[])]);
        let body = playlist_body(ADVENT, "Advent", "alice", false, "", songs);
        navi.answer("/rest/createPlaylist", &[&body]);
        navi.answer("/rest/getPlaylist", &[&body]);
        navi.answer(
            &format!("/api/playlist/{ADVENT}"),
            &[&native_playlist(ADVENT, "Advent", 0, false, None)],
        );
        let rows: Vec<(u32, &str, &str, bool)> = (songs.iter().zip(1..))
            .map(|((id, title), at)| (at, *id, *title, false))
            .collect();
        navi.answer(
            &format!("/api/playlist/{ADVENT}/tracks"),
            &[&playlist_rows(&rows)],
        );
        navi
    }

    async fn order(acquire: &Acquire, batch: &str) -> Vec<OrderEntry> {
        (order_of_batch(acquire, &test_ctx("alice"), batch).await)
            .unwrap()
            .order
    }

    fn retry(batch: &str, positions: &[(usize, &str)]) -> RetryPlaylistImportRequest {
        RetryPlaylistImportRequest {
            batch_id: batch.into(),
            tracks: (positions.iter())
                .map(|(position, title)| RetryPlaylistImportTrack {
                    position: *position,
                    track: track(title),
                })
                .collect(),
        }
    }

    #[tokio::test]
    async fn a_refused_song_tried_twice_at_once_gets_one_download_at_its_place() {
        let (acquire, _effects) = Acquire::for_alice().await;
        let _hold = acquire.searches.hold_turn_for_test().await;
        let alice = test_ctx("alice");
        let away = library(&[HOLY]);
        away.answer_when("/api/song", "title=Marrow+Choir+Snow", 500, "busy");
        let req = request(None, &["Snow Lantern", HOLY.1]);
        let answer =
            commit_playlist_import(&acquire, &NavidromeFor(Ok(away.client())), &alice, req)
                .await
                .unwrap();
        assert_eq!((answer.already_in_library, answer.refused), (1, 1));
        let refused = &answer.outcomes[0];
        assert_eq!(refused.status, ImportOutcomeStatus::Refused);
        assert_eq!(refused.reason, Some(ImportRefusal::LibraryCheck));
        assert!(refused.can_retry);
        assert_eq!(answer.outcomes[1].status, ImportOutcomeStatus::InLibrary);
        assert!(!answer.outcomes[1].can_retry);
        let batch = answer.batch_id.expect("the import keeps its order");

        let bob = retry_refused(
            &acquire,
            &NavidromeFor(Ok(away.client())),
            &test_ctx("bob"),
            retry(&batch, &[(0, "Snow Lantern")]),
        )
        .await;
        assert_eq!(bob.unwrap_err().code, FailureCode::UnknownHandle);

        let back = library(&[HOLY]);
        back.answer_when("/api/song", "title=Marrow+Choir+Snow", 200, "[]");
        let navidrome = NavidromeFor(Ok(back.client()));
        let again = || {
            retry_refused(
                &acquire,
                &navidrome,
                &alice,
                retry(&batch, &[(0, "Snow Lantern")]),
            )
        };
        let (first, second) = tokio::join!(again(), again());
        for outcomes in [first.unwrap(), second.unwrap()] {
            assert_eq!(outcomes.len(), 1);
            assert_eq!(outcomes[0].status, ImportOutcomeStatus::Queued);
        }
        // The second try waited for the first and found the place taken.
        let lookups = (back.asked().iter())
            .filter(|path| *path == "/rest/getPlaylist")
            .count();
        assert_eq!(lookups, 1);
        let jobs = store::jobs_of(&acquire.db, &alice.id(), None, None, &[])
            .await
            .unwrap();
        assert_eq!(jobs.len(), 1);
        let order = order(&acquire, &batch).await;
        assert_eq!(order[0].job_id.as_deref(), Some(jobs[0].id.as_str()));
        assert!(!order[0].settled);
        assert_eq!(order[1].song_ids, [HOLY.0]);
    }

    /// An import of two songs whose first one was refused, and its batch.
    async fn one_refused(acquire: &Arc<Acquire>) -> String {
        let away = library(&[HOLY]);
        away.answer_when("/api/song", "title=Marrow+Choir+Snow", 500, "busy");
        let navidrome = NavidromeFor(Ok(away.client()));
        let req = request(None, &["Snow Lantern", HOLY.1]);
        let answer = commit_playlist_import(acquire, &navidrome, &test_ctx("alice"), req).await;
        answer.unwrap().batch_id.unwrap()
    }

    #[tokio::test]
    async fn a_retry_starts_nothing_when_the_playlist_is_gone() {
        let (acquire, _effects) = Acquire::for_alice().await;
        let _hold = acquire.searches.hold_turn_for_test().await;
        let alice = test_ctx("alice");
        let batch = one_refused(&acquire).await;
        let back = library(&[HOLY]);
        back.answer_when("/api/song", "title=Marrow+Choir+Snow", 200, "[]");
        back.answer(
            "/rest/getPlaylist",
            &[&subsonic_failed(70, "playlist not found")],
        );
        let refused = retry_refused(
            &acquire,
            &NavidromeFor(Ok(back.client())),
            &alice,
            retry(&batch, &[(0, "Snow Lantern")]),
        )
        .await;
        assert_eq!(refused.unwrap_err().code, FailureCode::PlaylistNotFound);
        let jobs = store::jobs_of(&acquire.db, &alice.id(), None, None, &[])
            .await
            .unwrap();
        assert!(jobs.is_empty(), "{jobs:?}");
    }

    #[tokio::test]
    async fn a_retry_lets_the_playlist_be_filled_again_after_a_failure() {
        let (acquire, _effects) = Acquire::for_alice().await;
        let _hold = acquire.searches.hold_turn_for_test().await;
        let alice = test_ctx("alice");
        let batch = one_refused(&acquire).await;
        let earlier = invalid("the playlist could not be filled");
        (acquire.ledger.set_playlist_failure(&batch, Some(earlier)))
            .await
            .unwrap();
        let back = library(&[HOLY]);
        back.answer_when("/api/song", "title=Marrow+Choir+Snow", 200, "[]");
        let outcomes = retry_refused(
            &acquire,
            &NavidromeFor(Ok(back.client())),
            &alice,
            retry(&batch, &[(0, "Snow Lantern")]),
        )
        .await
        .unwrap();
        assert_eq!(outcomes[0].status, ImportOutcomeStatus::Queued);
        let kept = order_of_batch(&acquire, &alice, &batch).await.unwrap();
        assert_eq!(kept.failure, None);
    }

    #[tokio::test]
    async fn a_song_found_in_the_library_on_the_second_try_takes_its_place() {
        let (acquire, _effects) = Acquire::for_alice().await;
        let alice = test_ctx("alice");
        let away = library(&[HOLY]);
        away.answer_when("/api/song", "title=Marrow+Choir+Snow", 500, "busy");
        let req = request(None, &["Snow Lantern", HOLY.1]);
        let answer =
            commit_playlist_import(&acquire, &NavidromeFor(Ok(away.client())), &alice, req)
                .await
                .unwrap();
        let batch = answer.batch_id.unwrap();

        let back = library(&[HOLY, SNOW]);
        let snow = native_song(SNOW.0, "Marrow Choir", SNOW.1, 263.0, None);
        back.answer_when(
            "/api/song",
            "title=Marrow+Choir+Snow",
            200,
            &format!("[{snow}]"),
        );
        let before = playlist_rows(&[(1, HOLY.0, HOLY.1, false)]);
        let after = playlist_rows(&[(1, SNOW.0, SNOW.1, false), (2, HOLY.0, HOLY.1, false)]);
        back.answer(
            &format!("/api/playlist/{ADVENT}/tracks"),
            &[&before, &before, &after],
        );
        back.answer(
            &format!("/api/playlist/{ADVENT}"),
            &[&native_playlist(ADVENT, "Advent", 1, false, None)],
        );
        let outcomes = retry_refused(
            &acquire,
            &NavidromeFor(Ok(back.client())),
            &alice,
            retry(&batch, &[(0, "Snow Lantern")]),
        )
        .await
        .unwrap();
        assert_eq!(outcomes[0].status, ImportOutcomeStatus::InLibrary);
        let order = order(&acquire, &batch).await;
        assert_eq!(order[0].song_ids, [SNOW.0]);
        // The whole list is written, the song before the one that follows it.
        let written = back.posted("/rest/createPlaylist").concat();
        let (snow, holy) = (written.find(SNOW.0), written.find(HOLY.0));
        assert!(snow.unwrap() < holy.unwrap(), "{written}");
    }

    #[tokio::test]
    async fn the_same_song_twice_makes_one_download_and_two_outcomes() {
        let (acquire, _effects) = Acquire::for_alice().await;
        let _hold = acquire.searches.hold_turn_for_test().await;
        let navi = library(&[]);
        navi.answer_when("/api/song", "title=Marrow+Choir+Snow", 200, "[]");
        let req = request(None, &["Snow Lantern", "Snow Lantern"]);
        let answer = commit_playlist_import(
            &acquire,
            &NavidromeFor(Ok(navi.client())),
            &test_ctx("alice"),
            req,
        )
        .await
        .unwrap();
        assert_eq!((answer.queued_for_download, answer.already_running), (1, 1));
        let statuses: Vec<_> = answer.outcomes.iter().map(|o| o.status).collect();
        assert_eq!(
            statuses,
            [
                ImportOutcomeStatus::Queued,
                ImportOutcomeStatus::AlreadyRunning
            ]
        );
    }

    #[tokio::test]
    async fn an_import_with_every_song_refused_keeps_their_places() {
        let (acquire, _effects) = Acquire::for_alice().await;
        let navi = library(&[]);
        navi.answer_when("/api/song", "title=Marrow+Choir+Snow", 500, "busy");
        let req = request(None, &["Snow Lantern", "Snow Lantern"]);
        let answer = commit_playlist_import(
            &acquire,
            &NavidromeFor(Ok(navi.client())),
            &test_ctx("alice"),
            req,
        )
        .await
        .unwrap();
        assert_eq!(answer.refused, 2);
        assert!(answer.outcomes.iter().all(|o| o.can_retry));
        let order = order(&acquire, &answer.batch_id.unwrap()).await;
        assert!(order.len() == 2 && order.iter().all(is_open));
    }
}
