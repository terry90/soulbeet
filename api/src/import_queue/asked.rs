//! What the files of a job were asked for as. Read from the ledger when they are imported, so a
//! restart and an import an older version stored know it too.

use super::ImportJob;
use crate::core::acquire::catalog_tracks;
use crate::ledger::store;
use shared::catalog_key::canonical_mbid;
use soulbeet::ImportMode;
use sqlx::SqlitePool;
use std::path::PathBuf;
use tracing::warn;

/// The recording of a song, or the release of an album, that `job` was asked for by id.
pub(super) async fn asked_for(db: &SqlitePool, job: &ImportJob) -> Option<String> {
    let asked = wanted_mbid(db, job).await.unwrap_or_else(|e| {
        warn!("Could not read what {:?} was asked for as: {e}", job.sources);
        None
    });
    canonical_mbid(&asked?)
}

/// The library folder of the ledger job that `job` works for as it is now. None once it is gone.
pub(super) async fn library_of(db: &SqlitePool, job: &ImportJob) -> Option<PathBuf> {
    let rows = job.owner.iter().flat_map(|owner| &owner.rows);
    let Some(slot) = rows.filter_map(|row| row.job.as_ref()).next() else {
        return Some(job.target.clone());
    };
    match store::job_record_by_id(db, &slot.job).await {
        Ok(record) => Some(PathBuf::from(record?.folder.path)),
        Err(e) => {
            warn!("Could not read where {:?} belongs: {e}", job.sources);
            Some(job.target.clone())
        }
    }
}

async fn wanted_mbid(db: &SqlitePool, job: &ImportJob) -> Result<Option<String>, sqlx::Error> {
    let Some(owner) = &job.owner else {
        return Ok(None);
    };
    let slots: Vec<_> = (owner.rows.iter()).filter_map(|row| row.job.as_ref()).collect();
    let Some(first) = slots.first() else {
        return Ok(None);
    };
    let Some(record) = store::job_record_by_id(db, &first.job).await? else {
        return Ok(None);
    };
    if job.mode == ImportMode::Album {
        return Ok(record.wanted.album.and_then(|album| album.mbid));
    }
    let [slot] = slots.as_slice() else {
        return Ok(None);
    };
    // A job for a release has its songs in its search only.
    let search = match &record.search_id {
        Some(id) if record.wanted.tracks.is_empty() => {
            store::search_of(db, id, &owner.user_id).await?
        }
        _ => None,
    };
    let wanted = search.map_or(record.wanted, |search| search.query);
    let attempts = store::attempts_of(db, &slot.job).await?;
    let file = (attempts.into_iter())
        .filter(|(n, _)| *n == slot.slot)
        .flat_map(|(n, attempts)| attempts.into_iter().map(move |attempt| (n, attempt)))
        .filter_map(|(n, attempt)| Some((n, attempt.candidate?)))
        .next_back();
    let picked: Vec<_> = file.into_iter().collect();
    let track = catalog_tracks(&picked, &wanted).remove(&slot.slot);
    Ok(track.and_then(|track| track.mbid.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::UserId;
    use crate::core::jobs::runner::Acquire;
    use crate::core::jobs::test_support::{kept_track_job_with, lookup_refused};
    use crate::import_queue::again::Waits;
    use crate::import_queue::{ImportQueue, JobOwner};
    use crate::import_queue::test_support::{no_match, row, RecordingDeps, StubImporter};
    use crate::import_queue::tests::{finish, job};
    use crate::ledger::{store, JobKind, JobState, NewJob, NewSearch};
    use crate::server_fns::download::test_support::{item, track};
    use shared::download::{DownloadProgress, DownloadQuery, DownloadableItem, ImportChoice};
    use shared::failure::FailureCode;
    use shared::metadata::{Album, Track};
    use shared::download::JobSlot;
    use soulbeet::DriverChoice;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::Duration;

    const RELEASE: &str = "6a09041b-0f79-3278-88d9-0552dd28d37f";
    const WAKE_UP: &str = "0b0e7d61-93f1-3a6f-8f3f-4d2f1c6f1a11";
    const COME_OVER: &str = "49cb7f86-ab04-4108-a527-3b73e2961584";

    fn alice() -> UserId {
        UserId::new("alice")
    }

    fn song(title: &str, mbid: Option<&str>) -> Track {
        Track {
            mbid: mbid.map(str::to_string),
            ..track("Kowloon", title)
        }
    }

    fn album(tracks: Vec<Track>) -> DownloadQuery {
        DownloadQuery::new(tracks).album(Album {
            id: RELEASE.into(),
            title: "Come Over".into(),
            artist: "Kowloon".into(),
            release_date: None,
            mbid: Some(RELEASE.into()),
            cover_url: None,
            release_types: None,
            first_release_date: None,
        })
    }

    /// alice's job for `wanted`, its slots downloading `picked`.
    async fn job_for(
        acq: &Acquire,
        wanted: DownloadQuery,
        search_id: Option<&str>,
        picked: Vec<DownloadableItem>,
    ) -> String {
        let id = uuid::Uuid::new_v4().to_string();
        let new = NewJob {
            id: id.clone(),
            user: alice(),
            folder_id: "alice-folder".into(),
            kind: JobKind::of(&wanted),
            wanted,
            import_mode: ImportMode::Singleton,
            state: JobState::Queued,
            search_id: search_id.map(str::to_string),
            picked: (0..).zip(picked).collect(),
            options: None,
        };
        acq.ledger.create(new, None).await.unwrap();
        id
    }

    /// The import of the files in `slots` of the ledger job `id`.
    fn import_of(id: &str, slots: &[u32], mode: ImportMode) -> ImportJob {
        let rows = slots.iter().map(|slot| {
            let job = JobSlot {
                job: id.to_string(),
                slot: *slot,
            };
            row("a").with_job(job)
        });
        ImportJob {
            mode,
            owner: Some(JobOwner {
                user_id: alice(),
                rows: rows.collect(),
            }),
            ..job("/dl/a.flac".into(), Path::new("/lib"))
        }
    }

    #[tokio::test]
    async fn a_song_is_the_recording_it_was_asked_for_as() {
        let (acq, _) = Acquire::for_alice().await;
        let file = || vec![item("peer_a", "whatever the peer calls it", "a/x.flac")];
        let mut asked = Vec::new();
        for mbid in [Some(WAKE_UP), None, Some("deezer:12345")] {
            let wanted = DownloadQuery::new(vec![song("Wake Up", mbid)]);
            let id = job_for(&acq, wanted, None, file()).await;
            let import = import_of(&id, &[0], ImportMode::Singleton);
            asked.push(asked_for(&acq.db, &import).await);
        }
        assert_eq!(asked, [Some(WAKE_UP.to_string()), None, None]);
    }

    #[tokio::test]
    async fn an_album_is_its_release_and_each_song_split_off_it_its_own_recording() {
        let (acq, _) = Acquire::for_alice().await;
        let tracks = vec![
            song("Wake Up", Some(WAKE_UP)),
            song("Come Over", Some(COME_OVER)),
        ];
        let files = || {
            vec![
                item("peer_a", "Come Over", "a/02 - Come Over.flac"),
                item("peer_a", "", "a/01 - Wake Up.flac"),
                item("peer_a", "Zzqx", "a/09 - Zzqx.flac"),
            ]
        };
        let from_the_app = job_for(&acq, album(tracks.clone()), None, files()).await;
        // An app connected to the server names the release only. Its search has the tracklist.
        acq.ledger
            .record_search(NewSearch {
                id: "search-1".into(),
                user: alice(),
                backend: None,
                query: album(tracks),
                spec: None,
            })
            .await
            .unwrap();
        let by_release = job_for(&acq, album(vec![]), Some("search-1"), files()).await;

        for id in [from_the_app, by_release] {
            let whole = import_of(&id, &[0, 1, 2], ImportMode::Album);
            assert_eq!(asked_for(&acq.db, &whole).await.as_deref(), Some(RELEASE));
            let mut songs = Vec::new();
            for slot in 0..3 {
                let import = import_of(&id, &[slot], ImportMode::Singleton);
                songs.push(asked_for(&acq.db, &import).await);
            }
            assert_eq!(
                songs,
                [Some(COME_OVER.to_string()), Some(WAKE_UP.to_string()), None]
            );
            // Several songs in one run share no recording.
            let together = import_of(&id, &[0, 1], ImportMode::Singleton);
            assert_eq!(asked_for(&acq.db, &together).await, None);
        }
    }

    #[tokio::test]
    async fn the_importer_is_told_what_was_asked_for_also_after_a_restart() {
        let (acq, effects) = Acquire::for_alice().await;
        let id = kept_track_job_with(&acq, &effects, no_match(0)).await;
        let wanted = DownloadQuery::new(vec![song("Song Number 1", Some(WAKE_UP))]);
        sqlx::query("UPDATE jobs SET wanted = ? WHERE id = ?")
            .bind(serde_json::to_string(&wanted).unwrap())
            .bind(&id)
            .execute(&acq.db)
            .await
            .unwrap();
        let slot = store::tracks_of(&acq.db, &id).await.unwrap().remove(0);
        let (kept, shown) = (slot.kept.unwrap(), slot.row.unwrap());

        let importer = Arc::new(StubImporter::new());
        let deps = RecordingDeps::into_ledger(importer.clone(), acq.ledger.clone());
        let restarted = ImportQueue::new(deps);
        let restored = ImportJob::from_stored(kept, alice());
        restarted.restore(restored, std::slice::from_ref(&shown)).await.unwrap();
        importer.script(no_match(0));
        for choice in [ImportChoice::Auto, ImportChoice::AsIs] {
            until_kept(&restarted, &shown.item).await;
            restarted.retry(&alice(), &shown.item, choice).await.unwrap();
        }
        while importer.calls() < 2 {
            tokio::task::yield_now().await;
        }
        let asked = DriverChoice::AutoFor {
            mbid: WAKE_UP.into(),
        };
        assert_eq!(importer.choices(), [asked, DriverChoice::AsIs]);
    }

    /// Runs alice's refused import again by itself after `change` in the database. Answers into
    /// which library, or how its row ended without a run.
    async fn run_again_after(change: &str) -> Result<PathBuf, DownloadProgress> {
        let (acq, effects) = Acquire::for_alice().await;
        let id = kept_track_job_with(&acq, &effects, lookup_refused()).await;
        let slot = store::tracks_of(&acq.db, &id).await.unwrap().remove(0);
        let (kept, mut shown) = (slot.kept.unwrap(), slot.row.unwrap());
        shown.tries_again_at = Some(1);
        sqlx::query(change).execute(&acq.db).await.unwrap();

        let importer = Arc::new(StubImporter::new());
        let deps = RecordingDeps::into_ledger(importer.clone(), acq.ledger.clone());
        let waits = Waits {
            locked: vec![],
            lookup: vec![Duration::from_millis(1)],
        };
        let queue = ImportQueue::with_waits(deps.clone(), waits);
        let restored = ImportJob::from_stored(kept, alice());
        queue.restore(restored, std::slice::from_ref(&shown)).await.unwrap();
        let ended = async {
            loop {
                if let Some((_, target)) = importer.seen().pop() {
                    return Ok(target);
                }
                let mut rows = deps.rows_for(&alice()).concat();
                if let Some(row) = rows.pop().filter(|row| row.failure.is_some()) {
                    assert!(queue.kept(&alice(), &shown.item).is_err());
                    return Err(row);
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(5), ended).await.unwrap()
    }

    #[tokio::test]
    async fn an_import_that_waited_goes_where_its_folder_is_now() {
        let tmp = tempfile::tempdir().unwrap();
        let moved = std::fs::canonicalize(tmp.path()).unwrap().join("moved");
        let change = format!("UPDATE folders SET path = '{}'", moved.display());
        assert_eq!(run_again_after(&change).await, Ok(moved));
    }

    /// Its path may be the folder of somebody else by now.
    #[tokio::test]
    async fn an_import_that_waited_ends_when_its_folder_is_no_longer_there() {
        let row = run_again_after("DELETE FROM folders").await.unwrap_err();
        assert_eq!(row.failure.unwrap().code, FailureCode::FolderRequired);
        assert!(!row.retryable && row.tries_again_at.is_none());
    }

    async fn until_kept(queue: &ImportQueue, item: &str) {
        let kept = async {
            while queue.kept(&alice(), item).is_err() {
                tokio::task::yield_now().await;
            }
        };
        let limit = std::time::Duration::from_secs(5);
        tokio::time::timeout(limit, kept).await.unwrap();
    }

    #[tokio::test]
    async fn an_import_without_rows_was_asked_for_by_nobody() {
        let (acq, _) = Acquire::for_alice().await;
        let import = job("/dl/a.flac".into(), Path::new("/lib"));
        assert_eq!(asked_for(&acq.db, &import).await, None);
        let outcome = finish(acq.queue.submit(import).await).await;
        assert!(outcome.result.choices.is_none());
    }
}
