//! Safe orphan reaper for Soulbeet batch staging folders inside `DOWNLOAD_PATH`.
//!
//! Only top-level regular directories (never files or symlinks) matching
//! Soulbeet's `<label> [<8 alphanumerics>]` batch folder naming convention and
//! older than a safe TTL (24 hours by default) are eligible, and any folder
//! referenced by an active ledger job, an active transfer batch, or a pending
//! `RetryStore` / queued import entry is strictly protected.

use super::{ImportQueue, IMPORT_QUEUE};
use crate::ledger::StoredImport;
use crate::transfer_registry::TransferRegistry;
use shared::download::{batch_folder, DownloadProgress};
use sqlx::SqlitePool;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Once;
use std::time::{Duration, SystemTime};
use tracing::{debug, info, warn};

/// Minimum age (since the newest modification inside a staging folder) before
/// an unreferenced Soulbeet batch folder is eligible for reaping.
pub const DEFAULT_ORPHAN_TTL: Duration = Duration::from_secs(24 * 60 * 60);

/// How often the background orphan reaper sweeps `DOWNLOAD_PATH`.
const REAPER_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);

const TERMINAL_SQL: &str = "('done', 'failed', 'cancelled', 'dismissed')";

static STARTED: Once = Once::new();

/// Summary of one orphan reaper sweep.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ReapReport {
    pub removed: Vec<PathBuf>,
    pub skipped_protected: usize,
    pub skipped_recent: usize,
    pub skipped_unrecognized: usize,
    pub errors: usize,
}

/// Starts the startup + periodic background `/downloads` orphan reaper once per
/// process. Never awaited on startup so HTTP readiness is never delayed.
pub fn start_orphan_reaper() {
    STARTED.call_once(|| {
        tokio::spawn(async {
            let mut interval = tokio::time::interval(REAPER_INTERVAL);
            loop {
                interval.tick().await;
                let download_base = crate::config::CONFIG.download_path();
                match reap_orphaned_downloads_in(
                    download_base,
                    &crate::db::DB,
                    &IMPORT_QUEUE,
                    TransferRegistry::global(),
                    DEFAULT_ORPHAN_TTL,
                    SystemTime::now(),
                )
                .await
                {
                    Ok(report) if !report.removed.is_empty() => info!(
                        "Reaped {} orphaned download staging folder(s) under {} (protected={}, recent={})",
                        report.removed.len(),
                        download_base.display(),
                        report.skipped_protected,
                        report.skipped_recent
                    ),
                    Ok(report) => debug!(
                        "Orphan download sweep under {} found nothing to remove (protected={}, recent={}, other={})",
                        download_base.display(),
                        report.skipped_protected,
                        report.skipped_recent,
                        report.skipped_unrecognized
                    ),
                    Err(e) => warn!(
                        "Orphan download sweep skipped for {}: {e}",
                        download_base.display()
                    ),
                }
            }
        });
    });
}

/// Returns true iff `name` matches Soulbeet's `batch_folder(label, batch_id)`
/// format: `<non-empty label> [<exactly 8 ASCII alphanumerics>]`.
pub(crate) fn is_soulbeet_batch_dir(name: &str) -> bool {
    let Some(rest) = name.strip_suffix(']') else {
        return false;
    };
    let Some((prefix, tag)) = rest.rsplit_once(" [") else {
        return false;
    };
    !prefix.trim().is_empty()
        && tag.len() == 8
        && tag.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// Scans `download_base` and deletes unreferenced Soulbeet batch staging
/// directories older than `ttl` relative to `now`.
pub async fn reap_orphaned_downloads_in(
    download_base: &Path,
    db: &SqlitePool,
    queue: &ImportQueue,
    registry: &TransferRegistry,
    ttl: Duration,
    now: SystemTime,
) -> Result<ReapReport, String> {
    let real_base = match tokio::fs::canonicalize(download_base).await {
        Ok(base) => base,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(ReapReport::default()),
        Err(e) => {
            return Err(format!(
                "could not resolve download directory {}: {e}",
                download_base.display()
            ));
        }
    };

    // Fail-safe: if active ledger state cannot be read, delete nothing.
    let protected = collect_protected_folders(&real_base, db, queue, registry).await?;

    let mut report = ReapReport::default();
    let mut entries = tokio::fs::read_dir(&real_base)
        .await
        .map_err(|e| format!("could not list {}: {e}", real_base.display()))?;

    while let Ok(Some(entry)) = entries.next_entry().await {
        let path = entry.path();
        let Ok(meta) = tokio::fs::symlink_metadata(&path).await else {
            report.errors += 1;
            continue;
        };
        // Never touch symlinks or top-level files (e.g. non-Soulbeet files).
        if !meta.file_type().is_dir() {
            report.skipped_unrecognized += 1;
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            report.skipped_unrecognized += 1;
            continue;
        };
        if !is_soulbeet_batch_dir(&name) {
            report.skipped_unrecognized += 1;
            continue;
        }
        if protected.contains(&name) {
            report.skipped_protected += 1;
            continue;
        }
        let Ok(canonical_dir) = tokio::fs::canonicalize(&path).await else {
            report.errors += 1;
            continue;
        };
        if canonical_dir == real_base || !canonical_dir.starts_with(&real_base) {
            report.skipped_protected += 1;
            continue;
        }
        match newest_mtime_in_tree(&canonical_dir).await {
            Some(newest) => {
                let age = now.duration_since(newest).unwrap_or(Duration::ZERO);
                if age < ttl {
                    report.skipped_recent += 1;
                    continue;
                }
            }
            None => {
                report.errors += 1;
                continue;
            }
        }

        // Re-check live in-memory state right before removing to close any race
        // with a newly enqueued batch or retry entry.
        let live_protected = collect_in_memory_protected(&real_base, queue, registry);
        if live_protected.contains(&name) {
            report.skipped_protected += 1;
            continue;
        }

        match tokio::fs::remove_dir_all(&canonical_dir).await {
            Ok(()) => report.removed.push(canonical_dir),
            Err(e) => {
                warn!(
                    "Could not reap orphaned download folder {}: {e}",
                    canonical_dir.display()
                );
                report.errors += 1;
            }
        }
    }

    Ok(report)
}

/// Returns the set of top-level directory names directly inside `real_base`
/// that are currently referenced by any active job in SQLite, any in-flight
/// transfer batch, or any kept/queued `ImportQueue` job.
async fn collect_protected_folders(
    real_base: &Path,
    db: &SqlitePool,
    queue: &ImportQueue,
    registry: &TransferRegistry,
) -> Result<HashSet<String>, String> {
    let mut protected = collect_in_memory_protected(real_base, queue, registry);

    // Active ledger jobs (`jobs.monitor_batch_id` + `jobs.batch_label`).
    let active_jobs: Vec<(Option<String>, Option<String>)> = sqlx::query_as(&format!(
        "SELECT monitor_batch_id, batch_label FROM jobs WHERE state NOT IN {TERMINAL_SQL}"
    ))
    .fetch_all(db)
    .await
    .map_err(|e| format!("could not read active jobs from ledger: {e}"))?;
    for (batch_id, batch_label) in active_jobs {
        if let Some(batch_id) = batch_id {
            let label = batch_label.as_deref().unwrap_or("");
            protected.insert(batch_folder(label, &batch_id));
        }
    }

    // Active ledger job slots (`import_job` paths + `last_row` batch/local_path).
    let active_slots: Vec<(Option<String>, Option<String>)> = sqlx::query_as(&format!(
        "SELECT import_job, last_row FROM job_tracks WHERE state NOT IN {TERMINAL_SQL}"
    ))
    .fetch_all(db)
    .await
    .map_err(|e| format!("could not read active job slots from ledger: {e}"))?;
    for (import_job, last_row) in active_slots {
        if let Some(raw) = import_job {
            match serde_json::from_str::<StoredImport>(&raw) {
                Ok(stored) => {
                    for path in stored.sources.iter().chain(stored.files.iter()) {
                        insert_top_level_under(real_base, path, &mut protected);
                    }
                }
                Err(e) => {
                    return Err(format!(
                        "could not decode active import_job JSON (aborting sweep safely): {e}"
                    ));
                }
            }
        }
        if let Some(raw) = last_row {
            if let Ok(row) = serde_json::from_str::<DownloadProgress>(&raw) {
                if let Some(batch_id) = &row.batch_id {
                    let label = row.batch_label.as_deref().unwrap_or("");
                    protected.insert(batch_folder(label, batch_id));
                }
                if let Some(local_path) = &row.local_path {
                    insert_top_level_under(real_base, Path::new(local_path), &mut protected);
                }
            }
        }
    }

    Ok(protected)
}

fn collect_in_memory_protected(
    real_base: &Path,
    queue: &ImportQueue,
    registry: &TransferRegistry,
) -> HashSet<String> {
    let mut protected = HashSet::new();
    for dest in registry.active_destinations() {
        let first = Path::new(&dest)
            .components()
            .next()
            .and_then(|c| c.as_os_str().to_str());
        if let Some(name) = first {
            protected.insert(name.to_string());
        }
    }
    for path in queue.active_staging_paths() {
        insert_top_level_under(real_base, &path, &mut protected);
    }
    protected
}

fn insert_top_level_under(real_base: &Path, path: &Path, out: &mut HashSet<String>) {
    if let Ok(rel) = path.strip_prefix(real_base) {
        if let Some(first) = rel.components().next().and_then(|c| c.as_os_str().to_str()) {
            out.insert(first.to_string());
            return;
        }
    }
    if let Ok(canon) = std::fs::canonicalize(path) {
        if let Ok(rel) = canon.strip_prefix(real_base) {
            if let Some(first) = rel.components().next().and_then(|c| c.as_os_str().to_str()) {
                out.insert(first.to_string());
                return;
            }
        }
    }
    // Fallback when download_base is mounted under a different prefix: match any
    // component that looks like a Soulbeet batch folder name.
    for comp in path.components() {
        if let Some(name) = comp.as_os_str().to_str() {
            if is_soulbeet_batch_dir(name) {
                out.insert(name.to_string());
            }
        }
    }
}

/// Returns the newest modification time of `dir` and every entry inside it
/// (without following symlinks). Returns `None` if metadata cannot be read so
/// callers fail safely and skip the folder.
async fn newest_mtime_in_tree(dir: &Path) -> Option<SystemTime> {
    let root_meta = tokio::fs::symlink_metadata(dir).await.ok()?;
    let mut newest = root_meta.modified().ok()?;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(current) = stack.pop() {
        let mut entries = tokio::fs::read_dir(&current).await.ok()?;
        while let Ok(Some(entry)) = entries.next_entry().await {
            let meta = tokio::fs::symlink_metadata(entry.path()).await.ok()?;
            if let Ok(modified) = meta.modified() {
                if modified > newest {
                    newest = modified;
                }
            }
            if meta.file_type().is_dir() {
                stack.push(entry.path());
            }
        }
    }
    Some(newest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::UserId;
    use crate::import_queue::test_support::{alice, no_match, StubImporter};
    use crate::import_queue::tests::{file, finish, job, owned, queue};
    use crate::ledger::{JobKind, JobState, Ledger, NewJob};
    use crate::transfer_registry::{BatchRef, TransferKey, TransferOwner};
    use shared::download::{DownloadQuery, DownloadableItem};
    use soulbeet::ImportMode;

    #[test]
    fn batch_dir_pattern_matches_only_soulbeet_folders() {
        assert!(is_soulbeet_batch_dir("Untrue [1a2b3c4d]"));
        assert!(is_soulbeet_batch_dir("Download [ABCDEF12]"));
        assert!(!is_soulbeet_batch_dir("incomplete"));
        assert!(!is_soulbeet_batch_dir("My Manual Album"));
        assert!(!is_soulbeet_batch_dir(" [1a2b3c4d]"));
        assert!(!is_soulbeet_batch_dir("Album [123]"));
        assert!(!is_soulbeet_batch_dir("Album [123456789]"));
        assert!(!is_soulbeet_batch_dir("Album [1a2b3c4-]"));
    }

    #[tokio::test]
    async fn reaps_only_old_unreferenced_soulbeet_batch_dirs() {
        let tmp = tempfile::tempdir().unwrap();
        let dl = tmp.path().join("downloads");
        std::fs::create_dir_all(&dl).unwrap();

        let db = crate::db::test_db::migrated().await;
        let folder_id = crate::core::folder_of(&db, "alice").await;
        let ledger = Ledger::start(db.clone());
        let (import_queue, stub, _) = queue(StubImporter::new());
        let registry = TransferRegistry::default();

        // 1. Orphaned Soulbeet batch dir (should be reaped when past TTL).
        let orphan_dir = dl.join("Orphan Album [a1b2c3d4]");
        file(&orphan_dir, "01.flac");

        // 2. Non-Soulbeet user folder & loose file (must NEVER be touched).
        let user_dir = dl.join("My Personal Music");
        file(&user_dir, "song.flac");
        let loose_file = file(&dl, "readme.txt");

        // 3. Symlink masquerading as a Soulbeet batch dir (must NEVER be followed/removed).
        let outside = tmp.path().join("outside");
        file(&outside, "important.flac");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, dl.join("Symlinked [11223344]")).unwrap();

        // 4. Protected by RetryStore (pending skipped import).
        stub.script(no_match(1));
        let retry_file = file(&dl, "Skipped Album [deadbeef]/01.flac");
        let mut skipped_job = owned(
            job(retry_file.clone(), &tmp.path().join("lib")),
            &alice(),
            &["skipped"],
        );
        skipped_job.cleanup_root = Some(dl.clone());
        finish(import_queue.submit(skipped_job).await).await;

        // 5. Protected by TransferRegistry (active download).
        let active_transfer_dir = dl.join("Active Transfer [cafebabe]");
        file(&active_transfer_dir, "01.flac");
        let batch = BatchRef::new(
            TransferOwner {
                user_id: alice(),
                batch_id: "cafebabe-0000-0000-0000-000000000000".into(),
            },
            "Active Transfer".into(),
            tmp.path().join("lib"),
            ImportMode::Album,
            "slskd".into(),
        );
        registry.claim(
            &[TransferKey {
                backend: "slskd",
                peer: "peer".into(),
                filename: "01.flac".into(),
            }],
            &batch,
        );

        // 6. Protected by active Ledger job.
        let ledger_dir = dl.join("Ledger Active [99887766]");
        file(&ledger_dir, "01.flac");
        ledger
            .create(
                NewJob {
                    id: "job-active".into(),
                    user: UserId::new("alice"),
                    folder_id,
                    wanted: DownloadQuery::new(vec![]),
                    import_mode: ImportMode::Album,
                    state: JobState::Downloading,
                    search_id: None,
                    picked: vec![(
                        0,
                        DownloadableItem {
                            id: "1".into(),
                            backend: "slskd".into(),
                            source: "peer".into(),
                            title: "Track".into(),
                            artist: "Artist".into(),
                            album: "Ledger Active".into(),
                            size: Some(10),
                            duration: None,
                            quality: "FLAC".into(),
                            quality_score: 1.0,
                            backend_data: None,
                            match_score: 1.0,
                            below_floor: false,
                            facts: Default::default(),
                        },
                    )],
                    kind: JobKind::Album,
                    options: None,
                },
                None,
            )
            .await
            .unwrap();
        ledger.settled().await;
        sqlx::query(
            "UPDATE jobs SET monitor_batch_id = '99887766-1111', batch_label = 'Ledger Active' \
             WHERE id = 'job-active'",
        )
        .execute(&db)
        .await
        .unwrap();

        // First sweep at `now` (0s elapsed): orphan is too recent, nothing removed.
        let recent_report = reap_orphaned_downloads_in(
            &dl,
            &db,
            &import_queue,
            &registry,
            DEFAULT_ORPHAN_TTL,
            SystemTime::now(),
        )
        .await
        .unwrap();
        assert!(recent_report.removed.is_empty());
        assert_eq!(recent_report.skipped_recent, 1);
        assert!(orphan_dir.exists());

        // Second sweep 25 hours later: ONLY the orphaned Soulbeet batch dir is removed.
        let future = SystemTime::now() + Duration::from_secs(25 * 60 * 60);
        let report = reap_orphaned_downloads_in(
            &dl,
            &db,
            &import_queue,
            &registry,
            DEFAULT_ORPHAN_TTL,
            future,
        )
        .await
        .unwrap();

        assert_eq!(report.removed.len(), 1);
        assert!(!orphan_dir.exists());
        assert!(user_dir.join("song.flac").exists());
        assert!(loose_file.exists());
        assert!(outside.join("important.flac").exists());
        assert!(retry_file.exists());
        assert!(active_transfer_dir.join("01.flac").exists());
        assert!(ledger_dir.join("01.flac").exists());
        assert_eq!(report.skipped_protected, 3);
    }
}
