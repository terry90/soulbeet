//! Copy-on-Write (CoW) hardlink breaker for in-place audio file mutations.
//!
//! When a track is shared via filesystem hardlink (`st_nlink > 1`), any
//! in-place tag write (such as `beet modify` or `beet import -C -M`) would
//! silently mutate the other user's file bytes, size, and mtime. Breaking the
//! hardlink into a private inode before writing guarantees complete isolation.

use crate::core::delete_guard::unlink::FileId;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio::sync::{OwnedRwLockReadGuard, OwnedRwLockWriteGuard, RwLock};

/// Per-folder `RwLock` barrier preventing concurrent hardlink creation
/// (`share_tracks`, `migrate_legacy`) from racing with CoW + in-place
/// mutators (`ModifyTags`, `RematchInPlace`, `ImportInPlace`,
/// `Import != CopyOnly`, `stamp_in_place_tags_with_cow`).
///
/// Deadlock-freedom invariant:
/// - Mutators acquire at most one write lock (their canonical folder key) and
///   never wait on another folder's lock.
/// - Hardlink creators acquire read locks on `(source_root, target_root)` in
///   strictly sorted canonical path order (deduplicating when equal) and
///   release them before enqueuing any `ImportQueue` work.
#[derive(Default)]
pub struct FolderMutationLocks {
    locks: Mutex<HashMap<PathBuf, Arc<RwLock<()>>>>,
}

/// Holds one or two per-folder read guards acquired in canonical sorted order.
pub struct FolderReadGuards {
    _first: OwnedRwLockReadGuard<()>,
    _second: Option<OwnedRwLockReadGuard<()>>,
}

impl FolderMutationLocks {
    pub fn new() -> Self {
        Self::default()
    }

    fn canonical_key(folder: &Path) -> PathBuf {
        std::fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf())
    }

    fn lock_for_key(&self, key: PathBuf) -> Arc<RwLock<()>> {
        let mut map = self.locks.lock().unwrap_or_else(|e| e.into_inner());
        map.entry(key)
            .or_insert_with(|| Arc::new(RwLock::new(())))
            .clone()
    }

    /// Acquires the exclusive write lock for `folder` across CoW + mutation.
    pub async fn write(&self, folder: &Path) -> OwnedRwLockWriteGuard<()> {
        let lock = self.lock_for_key(Self::canonical_key(folder));
        lock.write_owned().await
    }

    /// Acquires shared read lock(s) for `a` and `b` in strictly sorted
    /// canonical path order, deduplicating when both resolve to the same path.
    pub async fn read_pair(&self, a: &Path, b: &Path) -> FolderReadGuards {
        let ka = Self::canonical_key(a);
        let kb = Self::canonical_key(b);
        if ka == kb {
            let lock = self.lock_for_key(ka);
            return FolderReadGuards {
                _first: lock.read_owned().await,
                _second: None,
            };
        }
        let (first_key, second_key) = if ka < kb { (ka, kb) } else { (kb, ka) };
        let first_lock = self.lock_for_key(first_key);
        let second_lock = self.lock_for_key(second_key);
        let first = first_lock.read_owned().await;
        let second = second_lock.read_owned().await;
        FolderReadGuards {
            _first: first,
            _second: Some(second),
        }
    }
}

/// If `path` is a hardlinked regular file (`st_nlink > 1`), atomically replaces
/// the directory entry with a private copy (`st_nlink == 1`), preserving its
/// content and modification time. Returns `Ok(true)` if a hardlink was broken,
/// `Ok(false)` if the file already had a single link.
pub fn break_hardlink_if_shared(path: &Path) -> std::io::Result<bool> {
    detach_shared_file(path, None).map(|id| id.is_some())
}

/// Return the identity read from our private copy before publishing it. A
/// caller that may roll the change back must never adopt a later replacement.
pub(crate) fn detach_shared_file(
    path: &Path,
    expected: Option<FileId>,
) -> std::io::Result<Option<FileId>> {
    let meta = std::fs::symlink_metadata(path)?;
    let original = FileId::of(&meta);
    let changed = || std::io::Error::other("The file changed while making a private copy");
    if expected.is_some_and(|id| id != original) {
        return Err(changed());
    }
    if meta.file_type().is_symlink() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "Refusing to break hardlink on a symbolic link",
        ));
    }
    if !meta.is_file() {
        return Ok(None);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() <= 1 {
            return Ok(None);
        }
    }
    #[cfg(not(unix))]
    {
        return Ok(None);
    }

    let parent = path.parent().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "File path has no parent directory",
        )
    })?;
    let mtime = meta.modified().ok();
    let tmp = parent.join(format!(".soulbeet-cow-{}.tmp", uuid::Uuid::new_v4()));

    let result = (|| -> std::io::Result<FileId> {
        let mut src = std::fs::File::open(path)?;
        if FileId::of(&src.metadata()?) != original {
            return Err(changed());
        }
        let mut dst = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        if std::io::copy(&mut src, &mut dst)? != meta.len() {
            return Err(changed());
        }
        let _ = dst.set_permissions(meta.permissions());
        if let Some(mtime) = mtime {
            let _ = dst.set_modified(mtime);
        }
        dst.sync_all()?;
        let private = FileId::of(&dst.metadata()?);
        if FileId::of(&std::fs::symlink_metadata(path)?) != original {
            return Err(changed());
        }
        std::fs::rename(&tmp, path)?;
        Ok(private)
    })();

    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result.map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::MetadataExt;

    #[test]
    fn breaks_shared_hardlink_and_isolates_mutations() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("alice.flac");
        let b = dir.path().join("bob.flac");
        std::fs::write(&a, b"original audio bytes").unwrap();
        std::fs::hard_link(&a, &b).unwrap();
        assert_eq!(std::fs::symlink_metadata(&a).unwrap().nlink(), 2);
        assert_eq!(
            std::fs::symlink_metadata(&a).unwrap().ino(),
            std::fs::symlink_metadata(&b).unwrap().ino()
        );

        let mtime_before = std::fs::symlink_metadata(&a).unwrap().modified().unwrap();
        assert!(break_hardlink_if_shared(&a).unwrap());

        assert_eq!(std::fs::symlink_metadata(&a).unwrap().nlink(), 1);
        assert_eq!(std::fs::symlink_metadata(&b).unwrap().nlink(), 1);
        assert_ne!(
            std::fs::symlink_metadata(&a).unwrap().ino(),
            std::fs::symlink_metadata(&b).unwrap().ino()
        );
        assert_eq!(
            std::fs::symlink_metadata(&a).unwrap().modified().unwrap(),
            mtime_before
        );

        // Mutating A in place leaves B untouched.
        std::fs::write(&a, b"retagged bytes for alice").unwrap();
        assert_eq!(std::fs::read(&b).unwrap(), b"original audio bytes");

        // Second call on private file is a no-op.
        assert!(!break_hardlink_if_shared(&a).unwrap());
    }

    #[tokio::test]
    async fn folder_locks_allow_concurrent_reads_and_block_write_until_reads_drop() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("alice");
        let b = dir.path().join("bob");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();

        let locks = Arc::new(FolderMutationLocks::new());
        // Two concurrent read_pair calls in opposite path orders succeed simultaneously.
        let r1 = locks.read_pair(&a, &b).await;
        let r2 = locks.read_pair(&b, &a).await;
        // Same-path dedup acquires once without self-deadlock.
        let r_same = locks.read_pair(&a, &a).await;

        let locks_w = Arc::clone(&locks);
        let a_w = a.clone();
        let write_acquired = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let write_acquired_c = Arc::clone(&write_acquired);
        let writer = tokio::spawn(async move {
            let _wg = locks_w.write(&a_w).await;
            write_acquired_c.store(true, std::sync::atomic::Ordering::SeqCst);
        });

        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        assert!(
            !write_acquired.load(std::sync::atomic::Ordering::SeqCst),
            "write lock must wait while read_pair guards are held"
        );

        drop(r1);
        drop(r2);
        drop(r_same);
        tokio::time::timeout(std::time::Duration::from_secs(2), writer)
            .await
            .expect("writer should acquire lock once all readers drop")
            .unwrap();
        assert!(write_acquired.load(std::sync::atomic::Ordering::SeqCst));
    }

    #[tokio::test]
    async fn folder_locks_canonicalize_keys_and_never_deadlock_under_crossed_pairs() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("alpha");
        let b = dir.path().join("beta");
        let a_alias = dir.path().join("alpha-link");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        symlink(&a, &a_alias).unwrap();

        let locks = Arc::new(FolderMutationLocks::new());
        // Acquiring read_pair on (a, a_alias) deduplicates via canonicalization.
        let _dedup = locks.read_pair(&a, &a_alias).await;
        drop(_dedup);

        // Concurrent readers in opposite orders + writers on each folder complete cleanly.
        let mut handles = Vec::new();
        for i in 0..16 {
            let l = Arc::clone(&locks);
            let p1 = if i % 2 == 0 { a.clone() } else { b.clone() };
            let p2 = if i % 2 == 0 { b.clone() } else { a_alias.clone() };
            handles.push(tokio::spawn(async move {
                for _ in 0..20 {
                    let _g = l.read_pair(&p1, &p2).await;
                    tokio::task::yield_now().await;
                }
            }));
        }
        for target in [a.clone(), b.clone()] {
            let l = Arc::clone(&locks);
            handles.push(tokio::spawn(async move {
                for _ in 0..20 {
                    let _g = l.write(&target).await;
                    tokio::task::yield_now().await;
                }
            }));
        }

        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            for h in handles {
                h.await.unwrap();
            }
        })
        .await
        .expect("crossed read_pair + single-folder write must never deadlock");
    }
}
