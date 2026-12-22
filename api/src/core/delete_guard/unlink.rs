//! A file's identity, taken when it is checked and compared when it is removed.

use rustix::fs::{AtFlags, Mode, OFlags, RenameFlags};
use rustix::io::Errno;
use std::ffi::OsStr;
use std::os::fd::OwnedFd;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path};

/// What makes a file the one that was checked: the same inode, size and modification time. A
/// confirmation token stores it, so a confirm deletes only the file its preview checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FileId {
    dev: u64,
    ino: u64,
    size: u64,
    mtime: i64,
    mtime_nsec: i64,
}

impl FileId {
    /// The identity in `meta`, as `std::fs::symlink_metadata` read it.
    pub(crate) fn of(meta: &std::fs::Metadata) -> FileId {
        FileId {
            dev: meta.dev(),
            ino: meta.ino(),
            size: meta.size(),
            mtime: meta.mtime(),
            mtime_nsec: meta.mtime_nsec(),
        }
    }

    /// The identity in `stat`, cast as std casts the same fields (std::os::linux::fs::MetadataExt).
    #[allow(
        clippy::unnecessary_cast,
        reason = "the widths of struct stat's fields differ between targets"
    )]
    fn of_stat(stat: &rustix::fs::Stat) -> FileId {
        FileId {
            dev: stat.st_dev as u64,
            ino: stat.st_ino as u64,
            size: stat.st_size as u64,
            mtime: stat.st_mtime as i64,
            mtime_nsec: stat.st_mtime_nsec as i64,
        }
    }
}

/// Why a file was not removed.
pub(super) enum UnlinkError {
    /// The path no longer leads, without a symbolic link, to the file that was checked.
    Changed,
    Io(std::io::Error),
}

impl From<Errno> for UnlinkError {
    fn from(e: Errno) -> UnlinkError {
        match e {
            Errno::LOOP | Errno::NOTDIR | Errno::NOENT => UnlinkError::Changed,
            e => UnlinkError::Io(e.into()),
        }
    }
}

/// Opens every directory of `path` from "/" with O_DIRECTORY|O_NOFOLLOW|O_CLOEXEC, stats the last
/// component with AT_SYMLINK_NOFOLLOW, and unlinks it only when its identity is `expected`.
/// A symlinked component (ELOOP, ENOTDIR), a missing one (ENOENT) or another identity is Changed.
pub(super) fn unlink_if_same(path: &Path, expected: FileId) -> Result<(), UnlinkError> {
    let (dir, name, found) = located(path)?;
    if found != expected {
        return Err(UnlinkError::Changed);
    }
    rustix::fs::unlinkat(&dir, name, AtFlags::empty())?;
    Ok(())
}

/// Why a reviewed file was not replaced. In every case the file at the path is still there.
#[derive(Debug)]
pub(crate) enum ReplaceError {
    /// The path no longer leads, without a symbolic link, to the file that was reviewed.
    Changed,
    /// This storage cannot swap two files in one step.
    Unsupported,
    Io(std::io::Error),
}

impl From<Errno> for ReplaceError {
    fn from(e: Errno) -> ReplaceError {
        match e {
            Errno::LOOP | Errno::NOTDIR | Errno::NOENT => ReplaceError::Changed,
            Errno::INVAL | Errno::NOSYS | Errno::OPNOTSUPP => ReplaceError::Unsupported,
            e => ReplaceError::Io(e.into()),
        }
    }
}

/// Puts `bytes` in the place of the file at `path` when its identity is `expected`. The new file
/// and the old one swap names in one step and the identity is read again from what came out, so
/// a file that arrived after the check is swapped back instead of lost.
pub(crate) fn replace_if_same(
    path: &Path,
    expected: FileId,
    bytes: &[u8],
) -> Result<(), ReplaceError> {
    replace_if_same_with(path, expected, bytes, || {})
}

/// As replace_if_same, with `before_swap` run between the check and the swap.
fn replace_if_same_with(
    path: &Path,
    expected: FileId,
    bytes: &[u8],
    before_swap: impl FnOnce(),
) -> Result<(), ReplaceError> {
    let (dir, name, found) = located(path).map_err(|e| match e {
        Located::Errno(e) => ReplaceError::from(e),
        Located::NotCanonical(e) => ReplaceError::Io(e),
    })?;
    if found != expected {
        return Err(ReplaceError::Changed);
    }
    let spare = format!(".soulbeet-replace-{}.tmp", uuid::Uuid::new_v4());
    let spare = OsStr::new(&spare);
    let discard = || {
        let _ = rustix::fs::unlinkat(&dir, spare, AtFlags::empty());
    };
    let written = write_spare(&dir, spare, bytes).inspect_err(|_| discard())?;
    before_swap();
    let swap = || rustix::fs::renameat_with(&dir, spare, &dir, name, RenameFlags::EXCHANGE);
    if let Err(e) = swap() {
        discard();
        return Err(e.into());
    }
    let holds =
        || rustix::fs::statat(&dir, spare, AtFlags::SYMLINK_NOFOLLOW).map(|s| FileId::of_stat(&s));
    if holds().is_ok_and(|out| out == expected) {
        discard();
        return Ok(());
    }
    // Not the reviewed file: give it its name back, and drop only the file written above.
    swap()?;
    if holds().is_ok_and(|out| out == written) {
        discard();
    }
    Err(ReplaceError::Changed)
}

fn write_spare(dir: &OwnedFd, name: &OsStr, bytes: &[u8]) -> Result<FileId, ReplaceError> {
    use std::io::Write;
    let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut file = std::fs::File::from(rustix::fs::openat(
        dir,
        name,
        flags,
        Mode::from_raw_mode(0o666),
    )?);
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(ReplaceError::Io)?;
    let meta = file.metadata().map_err(ReplaceError::Io)?;
    Ok(FileId::of(&meta))
}

/// What a look at the path of a file that was checked finds.
#[derive(Debug)]
pub(super) enum Look {
    /// The checked file (its device and inode), whether it changed since or not.
    There,
    /// Nothing is at the path.
    Gone,
    /// Another file (another device or inode) is at the path: the checked file is gone.
    Replaced,
    /// The path cannot be read without following a link (ELOOP, ENOTDIR), or reading it failed.
    Unreadable(std::io::Error),
}

/// Looks at `path`, read as unlink_if_same reads it, for the file whose identity was `expected`.
pub(super) fn look(path: &Path, expected: FileId) -> Look {
    match located(path) {
        Ok((_, _, found)) if (found.dev, found.ino) == (expected.dev, expected.ino) => Look::There,
        Ok(_) => Look::Replaced,
        Err(Located::Errno(Errno::NOENT)) => Look::Gone,
        Err(e) => Look::Unreadable(e.into()),
    }
}

/// Why located found nothing.
enum Located {
    Errno(Errno),
    /// The path is not canonical.
    NotCanonical(std::io::Error),
}

impl From<Errno> for Located {
    fn from(e: Errno) -> Located {
        Located::Errno(e)
    }
}

impl From<Located> for std::io::Error {
    fn from(e: Located) -> std::io::Error {
        match e {
            Located::Errno(e) => e.into(),
            Located::NotCanonical(e) => e,
        }
    }
}

impl From<Located> for UnlinkError {
    fn from(e: Located) -> UnlinkError {
        match e {
            Located::Errno(e) => e.into(),
            Located::NotCanonical(e) => UnlinkError::Io(e),
        }
    }
}

/// The directory of the canonical `path`, opened from "/" without following a link, the name
/// of `path` in it, and the identity of what that name holds.
fn located(path: &Path) -> Result<(OwnedFd, &OsStr, FileId), Located> {
    let canonical = path.is_absolute()
        && path
            .components()
            .skip(1)
            .all(|c| matches!(c, Component::Normal(_)));
    let (true, Some(parent), Some(name)) = (canonical, path.parent(), path.file_name()) else {
        return Err(Located::NotCanonical(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "Not a canonical path to a file",
        )));
    };
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut dir: OwnedFd = rustix::fs::open("/", flags, Mode::empty())?;
    for child in parent.iter().skip(1) {
        dir = rustix::fs::openat(&dir, child, flags, Mode::empty())?;
    }
    let stat = rustix::fs::statat(&dir, name, AtFlags::SYMLINK_NOFOLLOW)?;
    Ok((dir, name, FileId::of_stat(&stat)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn reviewed(content: &[u8]) -> (tempfile::TempDir, PathBuf, FileId) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().canonicalize().unwrap().join("cover.jpg");
        std::fs::write(&path, content).unwrap();
        let id = FileId::of(&std::fs::symlink_metadata(&path).unwrap());
        (dir, path, id)
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn the_reviewed_file_is_replaced_and_nothing_is_left_beside_it() {
        let (dir, path, id) = reviewed(b"old");
        std::fs::write(dir.path().join("folder.jpg"), b"other").unwrap();
        replace_if_same(&path, id, b"new cover").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"new cover");
        assert_eq!(
            std::fs::read(dir.path().join("folder.jpg")).unwrap(),
            b"other"
        );
        assert_eq!(names(dir.path()), ["cover.jpg", "folder.jpg"]);
    }

    #[test]
    fn a_file_changed_since_the_review_is_kept() {
        let (dir, path, id) = reviewed(b"old");
        std::fs::remove_file(&path).unwrap();
        std::fs::write(&path, b"mine now").unwrap();
        assert!(matches!(
            replace_if_same_with(&path, id, b"new", || panic!("it must not be swapped at all")),
            Err(ReplaceError::Changed)
        ));
        assert_eq!(std::fs::read(&path).unwrap(), b"mine now");
        assert_eq!(names(dir.path()), ["cover.jpg"]);
    }

    #[test]
    fn a_file_that_arrives_between_the_check_and_the_swap_is_kept() {
        let (dir, path, id) = reviewed(b"old");
        let arrives = || {
            let theirs = dir.path().join("theirs");
            std::fs::write(&theirs, b"arrived late").unwrap();
            std::fs::rename(&theirs, &path).unwrap();
        };
        assert!(matches!(
            replace_if_same_with(&path, id, b"new", arrives),
            Err(ReplaceError::Changed)
        ));
        assert_eq!(std::fs::read(&path).unwrap(), b"arrived late");
        assert_eq!(names(dir.path()), ["cover.jpg"]);
    }

    #[test]
    fn a_file_removed_before_the_swap_does_not_come_back() {
        let (dir, path, id) = reviewed(b"old");
        assert!(matches!(
            replace_if_same_with(&path, id, b"new", || std::fs::remove_file(&path).unwrap()),
            Err(ReplaceError::Changed)
        ));
        assert!(names(dir.path()).is_empty());
    }

    #[test]
    fn a_link_in_the_path_is_never_followed() {
        let (dir, path, id) = reviewed(b"old");
        let root = dir.path().canonicalize().unwrap();
        let link = root.join("linked");
        std::os::unix::fs::symlink(&root, &link).unwrap();
        assert!(matches!(
            replace_if_same(&link.join("cover.jpg"), id, b"new"),
            Err(ReplaceError::Changed)
        ));
        assert_eq!(std::fs::read(&path).unwrap(), b"old");
    }

    #[test]
    fn a_shared_copy_in_another_folder_keeps_its_content() {
        let (dir, path, _) = reviewed(b"old");
        let theirs = dir.path().join("theirs.jpg");
        std::fs::hard_link(&path, &theirs).unwrap();
        let id = FileId::of(&std::fs::symlink_metadata(&path).unwrap());
        replace_if_same(&path, id, b"new").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        assert_eq!(std::fs::read(&theirs).unwrap(), b"old");
    }
}
