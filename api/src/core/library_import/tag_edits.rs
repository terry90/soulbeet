//! In-place imports must present the real paths to beets. Keep a recoverable
//! original for each edit until the driver reports which files it accepted.

use crate::core::delete_guard::unlink::FileId;
use crate::core::tracks::cow::{detach_shared_file, FolderMutationLocks};
use crate::import_queue::stamp_tags_on_files;
use crate::models::library_import::ManifestFile;
use shared::download::AsIsTagOverrides;
use shared::failure::{Failure, FailureCode, RetryAdvice, Service, Stage};
use soulbeet::tags::{merge_tags_checked, WantedTags};
use soulbeet::{ImportMode, ImportOutcome, ImportResult};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

struct Original {
    path: PathBuf,
    backup: PathBuf,
    backup_identity: FileId,
    identity: FileId,
    edited: Option<FileId>,
}

impl Original {
    fn save(path: &Path, identity: FileId) -> io::Result<Self> {
        let meta = fs::symlink_metadata(path)?;
        if !meta.is_file() || path.canonicalize()? != path || FileId::of(&meta) != identity {
            return Err(io::Error::other("The file changed after it was scanned"));
        }
        let backup =
            path.with_file_name(format!(".soulbeet-original-{}.tmp", uuid::Uuid::new_v4()));
        let backup_identity = if meta.nlink() > 1 {
            // On refusal, restore the original sharing relationship too.
            fs::hard_link(path, &backup)?;
            identity
        } else {
            let mut source = fs::File::open(path)?;
            if FileId::of(&source.metadata()?) != identity {
                return Err(io::Error::other("The file changed after it was scanned"));
            }
            let mut saved = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&backup)?;
            let mut copy = || -> io::Result<FileId> {
                let bytes = io::copy(&mut source, &mut saved)?;
                if bytes != meta.len() || source.metadata()?.modified()? != meta.modified()? {
                    return Err(io::Error::other("The file changed while saving a copy"));
                }
                saved.set_modified(meta.modified()?)?;
                saved.set_permissions(meta.permissions())?;
                saved.sync_all()?;
                Ok(FileId::of(&saved.metadata()?))
            };
            copy().inspect_err(|_| {
                let _ = fs::remove_file(&backup);
            })?
        };
        Ok(Self {
            path: path.to_owned(),
            backup,
            backup_identity,
            identity,
            edited: None,
        })
    }

    fn isolate(&mut self) -> io::Result<()> {
        self.edited = detach_shared_file(&self.path, Some(self.identity))?;
        Ok(())
    }

    fn write(&mut self, tags: &WantedTags) -> Result<(), String> {
        self.isolate().map_err(|e| e.to_string())?;
        let expected = self.edited.unwrap_or(self.identity);
        let output = merge_tags_checked(&self.path, tags, |meta| FileId::of(meta) == expected)
            .map_err(|e| e.to_string())?;
        self.edited = Some(FileId::of(&output));
        Ok(())
    }

    fn restore(&self) -> io::Result<()> {
        let Some(edited) = self.edited else {
            // A later track may never have reached its first write.
            return fs::remove_file(&self.backup);
        };
        if FileId::of(&fs::symlink_metadata(&self.backup)?) != self.backup_identity {
            return Err(io::Error::other("The saved original changed during import"));
        }
        match fs::symlink_metadata(&self.path) {
            Ok(meta) if FileId::of(&meta) != edited => {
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
pub(crate) struct PendingTagEdits(Vec<Original>);

impl PendingTagEdits {
    /// Keep a link to each shared original while the importer chooses a match.
    /// A skipped song must retain the exact inode recorded by the scan.
    pub(crate) fn isolate_shared(files: &[PathBuf]) -> io::Result<Self> {
        let mut edits = Self::default();
        for path in files {
            let meta = fs::symlink_metadata(path)?;
            if !meta.is_file() || path.canonicalize()? != *path {
                return Err(io::Error::other("The selected file changed before import"));
            }
            if meta.nlink() > 1 {
                let mut original = Original::save(path, FileId::of(&meta))?;
                if let Err(error) = original.isolate() {
                    original.restore()?;
                    return Err(error);
                }
                edits.0.push(original);
            }
        }
        Ok(edits)
    }

    /// Called by the queue while it still holds the folder write lock.
    pub(crate) async fn finish_isolation(mut self, result: &ImportResult) {
        if self.0.is_empty() {
            return;
        }
        let files: Vec<_> = self.0.iter().map(|f| f.path.clone()).collect();
        let remaining: HashSet<_> = super::runner::remaining_files(result, &files, &files)
            .into_iter()
            .collect();
        let imported = matches!(result.outcome, ImportOutcome::Imported { .. });
        if let Err(error) = tokio::task::spawn_blocking(move || {
            let _ = self.complete(|p| imported && !remaining.contains(p));
        })
        .await
        {
            tracing::error!(%error, "Could not finish isolating shared files");
        }
    }

    pub(super) fn apply(
        manifest: &mut [ManifestFile],
        mode: ImportMode,
        overrides: &AsIsTagOverrides,
    ) -> Result<Self, String> {
        let mut edits = Self::default();
        let files: Vec<_> = manifest.iter().map(|f| f.path.clone()).collect();
        let expected: HashMap<_, _> = manifest
            .iter()
            .map(|f| (f.path.as_path(), f.identity))
            .collect();
        let result = stamp_tags_on_files(&files, mode, overrides, |path, tags| {
            let identity = expected.get(path).ok_or("Unexpected track")?;
            let original = Original::save(path, *identity).map_err(|e| e.to_string())?;
            edits.0.push(original);
            edits.0.last_mut().expect("just saved").write(tags)
        });
        if let Err(error) = result {
            // A successful earlier write will roll back to the saved copy.
            // Retain the scanned identity of every file we never changed.
            let restored = edits.backup_identities();
            edits
                .complete(|_| false)
                .map_err(|e| format!("{error}. Could not restore all the original files: {e}"))?;
            for entry in manifest {
                if let Some(identity) = restored.get(&entry.path) {
                    entry.identity = *identity;
                }
            }
            return Err(error);
        }
        Ok(edits)
    }

    /// Successful rollback installs the saved inode. Keep its known identity
    /// instead of trusting whatever happens to be at the path after the run.
    pub(super) fn backup_identities(&self) -> HashMap<PathBuf, FileId> {
        self.0
            .iter()
            .filter(|f| f.edited.is_some())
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
