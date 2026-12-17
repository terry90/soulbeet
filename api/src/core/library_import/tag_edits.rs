//! In-place imports must present the real paths to beets. Keep a recoverable
//! original for each edit until the driver reports which files it accepted.

use crate::core::delete_guard::unlink::FileId;
use crate::core::tracks::cow::FolderMutationLocks;
use crate::import_queue::stamp_tags_on_files;
use shared::download::AsIsTagOverrides;
use shared::failure::{Failure, FailureCode, RetryAdvice, Service, Stage};
use soulbeet::{ImportMode, ImportOutcome};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

struct Original {
    path: PathBuf,
    backup: PathBuf,
    backup_identity: FileId,
    inode: (u64, u64),
    edited_inode: Option<(u64, u64)>,
}

fn inode(meta: &fs::Metadata) -> (u64, u64) {
    (meta.dev(), meta.ino())
}

impl Original {
    fn save(path: &Path) -> io::Result<Self> {
        let meta = fs::symlink_metadata(path)?;
        if !meta.is_file() || path.canonicalize()? != path {
            return Err(io::Error::other("The file changed after it was scanned"));
        }
        let backup =
            path.with_file_name(format!(".soulbeet-original-{}.tmp", uuid::Uuid::new_v4()));
        if meta.nlink() > 1 {
            // On refusal, restore the original sharing relationship too.
            fs::hard_link(path, &backup)?;
        } else {
            let mut source = fs::File::open(path)?;
            if inode(&source.metadata()?) != inode(&meta) {
                return Err(io::Error::other("The file changed after it was scanned"));
            }
            let mut saved = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&backup)?;
            let mut copy = || -> io::Result<()> {
                let bytes = io::copy(&mut source, &mut saved)?;
                if bytes != meta.len() || source.metadata()?.modified()? != meta.modified()? {
                    return Err(io::Error::other("The file changed while saving a copy"));
                }
                saved.set_modified(meta.modified()?)?;
                saved.set_permissions(meta.permissions())?;
                saved.sync_all()
            };
            if let Err(error) = copy() {
                let _ = fs::remove_file(&backup);
                return Err(error);
            }
        }
        let backup_identity = FileId::of(&fs::symlink_metadata(&backup)?);
        Ok(Self {
            path: path.to_owned(),
            backup,
            backup_identity,
            inode: inode(&meta),
            edited_inode: None,
        })
    }

    fn restore(&self) -> io::Result<()> {
        match fs::symlink_metadata(&self.path) {
            Ok(meta) if self.edited_inode.is_none() && inode(&meta) == self.inode => {
                return fs::remove_file(&self.backup);
            }
            Ok(meta) if self.edited_inode.is_some_and(|id| id != inode(&meta)) => {
                // Never overwrite another operation's replacement. Leave the
                // saved copy available for recovery.
                return Err(io::Error::other("The file changed during import"));
            }
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        fs::rename(&self.backup, &self.path)
    }
}

/// Dropping an unconfirmed edit (including a cancelled task) restores the
/// original bytes. Files live beside their backups for atomic restoration.
#[derive(Default)]
pub(super) struct PendingTagEdits(Vec<Original>);

impl PendingTagEdits {
    pub(super) fn apply(
        files: &[PathBuf],
        mode: ImportMode,
        overrides: &AsIsTagOverrides,
    ) -> Result<Self, String> {
        let mut edits = Self::default();
        for path in files {
            match Original::save(path) {
                Ok(original) => edits.0.push(original),
                Err(error) => {
                    // Tagging has not started yet. Discard only our copies.
                    edits.complete(|_| true).map_err(|e| e.to_string())?;
                    return Err(error.to_string());
                }
            }
        }
        if let Err(error) = stamp_tags_on_files(files, mode, overrides, true) {
            edits
                .complete(|_| false)
                .map_err(|e| format!("{error}. Could not restore all the original files: {e}"))?;
            return Err(error);
        }
        for original in &mut edits.0 {
            let meta = fs::symlink_metadata(&original.path).map_err(|e| e.to_string())?;
            original.edited_inode = Some(inode(&meta));
        }
        Ok(edits)
    }

    /// Successful rollback installs the saved inode. Keep its known identity
    /// instead of trusting whatever happens to be at the path after the run.
    pub(super) fn backup_identities(&self) -> HashMap<PathBuf, FileId> {
        self.0
            .iter()
            .map(|f| (f.path.clone(), f.backup_identity))
            .collect()
    }

    pub(super) async fn finish(
        mut self,
        locks: &FolderMutationLocks,
        folder: &Path,
        outcome: &ImportOutcome,
        remaining: &[PathBuf],
    ) -> Result<(), Failure> {
        // Use the same remaining paths as the persisted retry. A failed
        // import has no accepted files even if its retry list is empty.
        let imported = matches!(outcome, ImportOutcome::Imported { .. });
        let remaining: HashSet<_> = remaining.iter().cloned().collect();
        let guard = locks.write(folder).await;
        tokio::task::spawn_blocking(move || {
            let _guard = guard;
            self.complete(|path| imported && !remaining.contains(path))
        })
        .await
        .map_err(io::Error::other)
        .and_then(|r| r)
        .map_err(|e| {
            Failure::new(
                FailureCode::ImportBeetsFailed,
                Stage::Import,
                RetryAdvice::NeedsUser,
                "Could not finish saving your edits. Check the original files before trying again.",
            )
            .with_cause(Service::Filesystem, None, e.to_string())
        })
    }

    fn complete(&mut self, keep: impl Fn(&Path) -> bool) -> io::Result<()> {
        let mut result = Ok(());
        for original in self.0.drain(..) {
            let action = if keep(&original.path) {
                fs::remove_file(&original.backup)
            } else {
                original.restore()
            };
            if let Err(error) = action {
                tracing::error!(
                    path = %original.path.display(),
                    backup = %original.backup.display(),
                    %error,
                    "Could not finalize in-place tag edit"
                );
                result = Err(error);
            }
        }
        result
    }
}

impl Drop for PendingTagEdits {
    fn drop(&mut self) {
        let _ = self.complete(|_| false);
    }
}
