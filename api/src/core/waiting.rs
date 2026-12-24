//! The songs and albums of a listener that wait until they pick a source.

use crate::auth::UserCtx;
use crate::core::database_failure;
use crate::ledger::waiting::{is_on_its_way, recent_jobs, waiting, RecentJob};
use crate::ledger::{store, BatchOrigin, JobState, Ledger, Transition};
use crate::server_fns::download::enqueue::already_running;
use shared::download::DownloadQuery;
use shared::failure::{Failure, Stage};
use shared::waiting::{FoundSources, WaitingRequest};
use sqlx::SqlitePool;
use tokio::sync::Mutex;

/// Held while a pick or a new request looks for others of its song and stores its job. Until that
/// is stored, the next one could not see it.
pub(crate) static ONE_AT_A_TIME: Mutex<()> = Mutex::const_new(());

/// Refuses to ask again for what waited for a source and is on its way by now, such as after a
/// pick on another device. Asked while `ONE_AT_A_TIME` is held.
pub(crate) async fn refuse_second(
    db: &SqlitePool,
    ledger: &Ledger,
    ctx: &UserCtx,
    wanted: &DownloadQuery,
) -> Result<(), Failure> {
    let failed = |e| database_failure(Stage::Input, e);
    ledger
        .applied()
        .await
        .map_err(|e| database_failure(Stage::Input, e))?;
    let mut db = db.acquire().await.map_err(failed)?;
    let recent = recent_jobs(&mut db, &ctx.id(), chrono::Utc::now().timestamp()).await;
    let is_second = is_on_its_way(&mut db, &recent.map_err(failed)?, wanted).await;
    match is_second.map_err(failed)? {
        true => Err(already_running()),
        false => Ok(()),
    }
}

/// Those `ctx` asked for in an app or as part of a playlist, while their sources are kept. What an
/// assistant asked for is its own to choose.
pub(crate) async fn waiting_jobs(
    db: &SqlitePool,
    ledger: &Ledger,
    ctx: &UserCtx,
) -> Result<Vec<RecentJob>, Failure> {
    // The news that a song waits is sent once that is recorded, not once it is stored.
    ledger
        .applied()
        .await
        .map_err(|e| database_failure(Stage::Input, e))?;
    let now = chrono::Utc::now().timestamp();
    let failed = |e| database_failure(Stage::Input, e);
    let mut db = db.acquire().await.map_err(failed)?;
    let recent = recent_jobs(&mut db, &ctx.id(), now).await.map_err(failed)?;
    Ok(waiting(&recent)
        .into_iter()
        .filter(|job| job.has_sources && job.origin != BatchOrigin::Mcp)
        .cloned()
        .collect())
}

pub async fn list(
    db: &SqlitePool,
    ledger: &Ledger,
    ctx: &UserCtx,
) -> Result<Vec<WaitingRequest>, Failure> {
    let jobs = waiting_jobs(db, ledger, ctx).await?;
    let request = |job: RecentJob| WaitingRequest {
        job_id: job.id,
        wanted: job.wanted,
        from_playlist: job.origin == BatchOrigin::Import,
    };
    Ok(jobs.into_iter().map(request).collect())
}

/// What was found for the job `id`, or None when it waits no more.
pub async fn sources(
    db: &SqlitePool,
    ledger: &Ledger,
    ctx: &UserCtx,
    id: &str,
) -> Result<Option<FoundSources>, Failure> {
    let jobs = waiting_jobs(db, ledger, ctx).await?;
    let job = jobs.into_iter().find(|job| job.id == id);
    let Some(search) = job.and_then(|job| job.search_id) else {
        return Ok(None);
    };
    let found = store::search_of(db, &search, &ctx.id()).await;
    let found = found.map_err(|e| database_failure(Stage::SourceSearch, e))?;
    let groups = found.and_then(|search| search.candidates);
    Ok(groups.map(|groups| FoundSources {
        search_id: search,
        groups,
    }))
}

/// Takes the job `id` off the list. It is left alone once it waits no more.
pub async fn dismiss(
    db: &SqlitePool,
    ledger: &Ledger,
    ctx: &UserCtx,
    id: &str,
) -> Result<(), Failure> {
    let jobs = waiting_jobs(db, ledger, ctx).await?;
    let Some(job) = jobs.into_iter().find(|job| job.id == id) else {
        return Ok(());
    };
    // As the imports of a playlist skip a song.
    let skips = job.origin == BatchOrigin::Import && job.state == JobState::NeedsSourceChoice;
    let change = match skips {
        true => Transition::Cancel,
        false => Transition::Dismiss,
    };
    let dismissed = ledger.transition(&ctx.id(), id, change).await;
    dismissed
        .map(|_| ())
        .map_err(|e| database_failure(Stage::Input, e))
}
