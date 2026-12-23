//! The requests that wait for their listener to pick a source, and what is on its way for them.

use super::store::{kind_named, origin_named, state_named};
use super::writer::import_mode_named;
use super::{recording_keys, BatchOrigin, JobKind, JobState, SEARCH_KEPT_SECS};
use crate::auth::UserId;
use crate::core::library::DURATION_TOLERANCE_S;
use shared::download::{DownloadQuery, DownloadableItem};
use shared::source_pick::is_same_song;
use soulbeet::ImportMode;
use sqlx::SqliteConnection;

/// What the timeline of a job says once it waits, and keeps saying when it goes on.
pub(super) const WAITED: &str = "waiting_for_source_choice";

/// A job that changed while its search is still kept.
#[derive(Debug, Clone)]
pub(crate) struct RecentJob {
    pub id: String,
    pub state: JobState,
    pub origin: BatchOrigin,
    pub kind: JobKind,
    pub import_mode: ImportMode,
    pub search_id: Option<String>,
    pub folder_id: String,
    pub wanted: DownloadQuery,
    /// It waits or waited for its listener.
    pub waited: bool,
    /// Its listener can pick a source now, also after the last one came to nothing.
    pub waits: bool,
    /// What its search found is still there.
    pub has_sources: bool,
}

impl RecentJob {
    /// Whether it was made for the same song or the same album. Several songs asked for together
    /// have no name of their own.
    pub(crate) fn is_for(&self, wanted: &DownloadQuery) -> bool {
        let kind = JobKind::of(wanted);
        let is_named = |of: &DownloadQuery| kind == JobKind::Album || of.tracks.len() == 1;
        if self.kind != kind || !is_named(&self.wanted) || !is_named(wanted) {
            return false;
        }
        let (own, asked) = (
            recording_keys(&self.wanted, kind),
            recording_keys(wanted, kind),
        );
        if let (Some(own), Some(asked)) = (&own.mbid, &asked.mbid) {
            return own == asked;
        }
        let as_long = (own.duration_s.zip(asked.duration_s))
            .is_none_or(|(own, asked)| own.abs_diff(asked) <= DURATION_TOLERANCE_S);
        as_long && own.text.is_some() && own.text == asked.text
    }
}

/// `user`'s jobs that changed while their search is kept, the last change first.
pub(crate) async fn recent_jobs(
    db: &mut SqliteConnection,
    user: &UserId,
    now: i64,
) -> Result<Vec<RecentJob>, sqlx::Error> {
    #[derive(sqlx::FromRow)]
    struct Row {
        id: String,
        state: String,
        origin: String,
        kind: String,
        import_mode: String,
        search_id: Option<String>,
        folder_id: String,
        wanted: String,
        waited: bool,
        came_to_nothing: bool,
        has_sources: bool,
    }
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT j.id, j.state, b.origin, j.kind, j.import_mode, j.search_id, j.folder_id, j.wanted, \
                EXISTS (SELECT 1 FROM job_events e WHERE e.job_id = j.id AND e.event = ?1) AS waited, \
                j.state = 'failed' AND NOT EXISTS (\
                    SELECT 1 FROM job_tracks t WHERE t.job_id = j.id \
                    AND (t.state NOT IN ('failed', 'dismissed') OR t.import_job IS NOT NULL \
                         OR t.index_wait IS NOT NULL OR t.result IS NOT NULL)) AS came_to_nothing, \
                EXISTS (SELECT 1 FROM searches s WHERE s.id = j.search_id AND s.expires_at > ?2 \
                        AND s.candidates IS NOT NULL AND s.candidates <> '[]') AS has_sources \
         FROM jobs j JOIN batches b ON b.id = j.batch_id \
         WHERE j.user_id = ?3 AND j.updated_at >= ?4 ORDER BY j.user_seq DESC, j.rowid DESC",
    )
    .bind(WAITED)
    .bind(now)
    .bind(user.to_string())
    .bind(now - SEARCH_KEPT_SECS)
    .fetch_all(db)
    .await?;
    let read = |row: Row| {
        let state = state_named(&row.state)?;
        let origin = origin_named(&row.origin)?;
        let waits_first = state == JobState::NeedsSourceChoice;
        let waited = row.waited || waits_first;
        Ok(RecentJob {
            id: row.id,
            state,
            origin,
            kind: kind_named(&row.kind)?,
            import_mode: import_mode_named(&row.import_mode)
                .map_err(|e| sqlx::Error::Decode(e.0.into()))?,
            search_id: row.search_id,
            folder_id: row.folder_id,
            wanted: serde_json::from_str(&row.wanted)
                .map_err(|e| sqlx::Error::Decode(Box::new(e)))?,
            waited,
            // A failed song of a playlist is tried again where the playlist is.
            waits: waits_first || waited && row.came_to_nothing && origin == BatchOrigin::Ui,
            has_sources: row.has_sources,
        })
    };
    rows.into_iter().map(read).collect()
}

/// Those of `jobs` that wait, each request once: what happened to it last counts.
pub(crate) fn waiting(jobs: &[RecentJob]) -> Vec<&RecentJob> {
    let is_last =
        |at: usize, job: &RecentJob| !(jobs[..at].iter()).any(|newer| newer.is_for(&job.wanted));
    (jobs.iter().enumerate())
        .filter(|(at, job)| job.waits && is_last(*at, job))
        .map(|(_, job)| job)
        .collect()
}

/// Whether a request for `wanted` waited for a source and one for it is searched for or sent for now.
pub(crate) async fn is_on_its_way(
    db: &mut SqliteConnection,
    jobs: &[RecentJob],
    wanted: &DownloadQuery,
) -> Result<bool, sqlx::Error> {
    let related: Vec<&RecentJob> = jobs.iter().filter(|job| job.is_for(wanted)).collect();
    if !related.iter().any(|job| job.waited) {
        return Ok(false);
    }
    for job in related {
        let states: Vec<String> =
            sqlx::query_scalar("SELECT state FROM job_tracks WHERE job_id = ?")
                .bind(&job.id)
                .fetch_all(&mut *db)
                .await?;
        for state in states.iter().chain([&job.state.as_str().to_string()]) {
            let state = state_named(state)?;
            if !state.is_terminal() && state != JobState::NeedsSourceChoice {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Which of `picked` a request that waited already gets, by their place. Asked in the write that
/// takes them, so of two clients with a choice for one song only the first is heard.
pub(super) async fn on_their_way(
    db: &mut SqliteConnection,
    jobs: &[&RecentJob],
    search_id: &str,
    wanted: &DownloadQuery,
    picked: &[(u32, DownloadableItem)],
) -> Result<Vec<bool>, sqlx::Error> {
    let is_song = JobKind::of(wanted) == JobKind::Track;
    let mut taken = vec![false; picked.len()];
    for job in jobs {
        let is_same = job.is_for(wanted);
        if is_same && job.state == JobState::Searching {
            return Ok(vec![true; picked.len()]);
        }
        let slots: Vec<(String, Option<String>)> = sqlx::query_as(
            "SELECT t.state, a.candidate FROM job_tracks t \
             LEFT JOIN job_attempts a ON a.job_id = t.job_id AND a.slot = t.slot \
             WHERE t.job_id = ?",
        )
        .bind(&job.id)
        .fetch_all(&mut *db)
        .await?;
        for (state, candidate) in slots {
            let state = state_named(&state)?;
            // One that is over counts only against the choice it was picked from.
            let is_there = state == JobState::Done && job.search_id.as_deref() == Some(search_id);
            if state.is_terminal() && !is_there {
                continue;
            }
            if is_same && is_song {
                return Ok(vec![true; picked.len()]);
            }
            let file =
                candidate.and_then(|file| serde_json::from_str::<DownloadableItem>(&file).ok());
            for ((_, item), taken) in picked.iter().zip(&mut taken) {
                *taken |= file.as_ref().is_some_and(|file| is_same_song(file, item));
            }
        }
    }
    Ok(taken)
}
