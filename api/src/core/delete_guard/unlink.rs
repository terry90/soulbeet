//! A file's identity, taken when it is checked and compared when it is removed.

use rustix::fs::{AtFlags, Dir, FileType, Gid, Mode, OFlags, RenameFlags, Stat, Uid};
use rustix::io::Errno;
use std::ffi::OsStr;
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path};
use std::time::{Duration, SystemTime};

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
    fn of_stat(stat: &Stat) -> FileId {
        FileId {
            dev: stat.st_dev as u64,
            ino: stat.st_ino as u64,
            size: stat.st_size as u64,
            mtime: stat.st_mtime as i64,
            mtime_nsec: stat.st_mtime_nsec as i64,
        }
    }

    /// The storage the file is on.
    pub(crate) fn device(&self) -> u64 {
        self.dev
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

/// Why a reviewed file was not replaced. The listener's file is still at the path, or, when a file
/// that arrived during the swap cannot get its name back, beside it under [`KEPT`].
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

/// Start of the name of a file that is still being written, removed by [`remove_leftovers`].
const SPARE: &str = ".soulbeet-replace-";
/// As [`SPARE`], from tracks::extras.
pub(crate) const NEW_FILE: &str = ".soulbeet-extras-";
/// Start of the visible name of a listener's file whose own name was taken.
const KEPT: &str = "soulbeet-kept-";
/// Larger covers or lyrics are not read, so they are kept.
const MAX_READ: u64 = 64 * 1024 * 1024;
const LEFTOVER_AGE: Duration = Duration::from_secs(24 * 60 * 60);

/// Puts `bytes` in the place of the file at `path` when its identity is `expected`. The new file
/// and the old one swap names in one step and the identity is read again from what came out, so
/// a file that arrived after the check is swapped back instead of lost.
pub(crate) fn replace_if_same(
    path: &Path,
    expected: FileId,
    bytes: &[u8],
) -> Result<(), ReplaceError> {
    replace_if_same_with(path, expected, bytes, exchange)
}

fn exchange(dir: &OwnedFd, one: &OsStr, other: &OsStr) -> Result<(), Errno> {
    rustix::fs::renameat_with(dir, one, dir, other, RenameFlags::EXCHANGE)
}

fn replace_if_same_with(
    path: &Path,
    expected: FileId,
    bytes: &[u8],
    mut swap: impl FnMut(&OwnedFd, &OsStr, &OsStr) -> Result<(), Errno>,
) -> Result<(), ReplaceError> {
    let (dir, name, _) = located(path).map_err(|e| match e {
        Located::Errno(e) => ReplaceError::from(e),
        Located::NotCanonical(e) => ReplaceError::Io(e),
    })?;
    let old = rustix::fs::statat(&dir, name, AtFlags::SYMLINK_NOFOLLOW)?;
    if FileId::of_stat(&old) != expected {
        return Err(ReplaceError::Changed);
    }
    let spare = spare_name();
    let spare = OsStr::new(&spare);
    let discard = || {
        let _ = rustix::fs::unlinkat(&dir, spare, AtFlags::empty());
    };
    let written = write_spare(&dir, spare, bytes, Some(&old)).inspect_err(|_| discard())?;
    let spare_is = |id: FileId| {
        rustix::fs::statat(&dir, spare, AtFlags::SYMLINK_NOFOLLOW)
            .is_ok_and(|stat| FileId::of_stat(&stat) == id)
    };
    let swapped = swap(&dir, spare, name);
    if spare_is(expected) {
        discard();
        return Ok(());
    }
    if swapped.is_ok() {
        // Not the reviewed file came out: give it its name back.
        let _ = swap(&dir, spare, name);
    }
    if spare_is(written) {
        discard();
    } else {
        keep(&dir, spare, name, path);
    }
    swapped?;
    Err(ReplaceError::Changed)
}

fn spare_name() -> String {
    format!("{SPARE}{}.tmp", uuid::Uuid::new_v4())
}

/// Gives the listener's file under the hidden name `spare` its `name` back if nothing has it, else
/// a visible one that nothing here ever removes.
fn keep(dir: &OwnedFd, spare: &OsStr, name: &OsStr, path: &Path) {
    let extension = path.extension().unwrap_or_default().to_string_lossy();
    let visible = format!("{KEPT}{}.{extension}", uuid::Uuid::new_v4());
    for to in [name, OsStr::new(&visible)] {
        if rustix::fs::renameat_with(dir, spare, dir, to, RenameFlags::NOREPLACE).is_ok() {
            tracing::warn!(
                "{} arrived while it was being replaced and is kept as {}",
                path.display(),
                path.with_file_name(to).display()
            );
            return;
        }
    }
    tracing::error!(
        "{} arrived while it was being replaced and is left as {}",
        path.display(),
        path.with_file_name(spare).display()
    );
}

/// Writes a new file, with the rights of `like` as far as the server may give them.
fn write_spare(
    dir: &OwnedFd,
    name: &OsStr,
    bytes: &[u8],
    like: Option<&Stat>,
) -> Result<FileId, ReplaceError> {
    use std::io::Write;
    let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut file = std::fs::File::from(rustix::fs::openat(
        dir,
        name,
        flags,
        Mode::from_raw_mode(0o666),
    )?);
    if let Some(old) = like {
        let (owner, group) = (Uid::from_raw(old.st_uid), Gid::from_raw(old.st_gid));
        if rustix::fs::fchown(&file, Some(owner), Some(group)).is_err() {
            let _ = rustix::fs::fchown(&file, None, Some(group));
        }
        let _ = rustix::fs::fchmod(&file, Mode::from_raw_mode(old.st_mode & 0o777));
    }
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(ReplaceError::Io)?;
    let meta = file.metadata().map_err(ReplaceError::Io)?;
    Ok(FileId::of(&meta))
}

/// The content of the file at `path` while its identity is `expected`, read through no link.
pub(crate) fn read_if_same(path: &Path, expected: FileId) -> Option<Vec<u8>> {
    use std::io::Read;
    let (dir, name, _) = located(path).ok()?;
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let opened = rustix::fs::openat(&dir, name, flags, Mode::empty()).ok()?;
    let mut file = std::fs::File::from(opened);
    let same = |file: &std::fs::File| file.metadata().is_ok_and(|m| FileId::of(&m) == expected);
    if !same(&file) || expected.size > MAX_READ {
        return None;
    }
    let mut bytes = Vec::with_capacity(expected.size as usize);
    file.read_to_end(&mut bytes).ok()?;
    same(&file).then_some(bytes)
}

/// Whether two files in the folder `dir` can swap names in one step, tried with two new files that
/// are removed again. None: nothing can be written here, so it is not known.
pub(crate) fn can_swap(dir: &Path) -> Option<bool> {
    can_swap_with(dir, exchange)
}

fn can_swap_with(
    dir: &Path,
    swap: impl FnOnce(&OwnedFd, &OsStr, &OsStr) -> Result<(), Errno>,
) -> Option<bool> {
    let dir = open_folder(dir).ok()?;
    let names = [spare_name(), spare_name()];
    let [one, other] = names.each_ref().map(OsStr::new);
    let written = [one, other]
        .into_iter()
        .all(|name| write_spare(&dir, name, b"", None).is_ok());
    let swapped = written.then(|| swap(&dir, one, other).map_err(ReplaceError::from));
    for name in [one, other] {
        let _ = rustix::fs::unlinkat(&dir, name, AtFlags::empty());
    }
    match swapped? {
        Ok(()) => Some(true),
        Err(ReplaceError::Unsupported) => Some(false),
        Err(_) => None,
    }
}

/// Removes what a crash left in `dir`, a folder inside `folder`: regular files under exactly the
/// names of [`SPARE`] and [`NEW_FILE`] that nothing touched for a day. Never follows a link.
pub(crate) fn remove_leftovers(folder: &Path, dir: &Path, now: SystemTime) {
    if !dir.starts_with(folder) {
        return;
    }
    let Some((opened, entries)) = (open_folder(dir).ok()).and_then(|opened| {
        Dir::read_from(&opened)
            .ok()
            .map(|entries| (opened, entries))
    }) else {
        return;
    };
    for entry in entries.flatten() {
        let name = OsStr::from_bytes(entry.file_name().to_bytes());
        if !is_leftover(name) {
            continue;
        }
        let Ok(stat) = rustix::fs::statat(&opened, name, AtFlags::SYMLINK_NOFOLLOW) else {
            continue;
        };
        if !FileType::from_raw_mode(stat.st_mode).is_file() || !untouched_for_a_day(&stat, now) {
            continue;
        }
        if rustix::fs::unlinkat(&opened, name, AtFlags::empty()).is_ok() {
            tracing::info!("Removed the unfinished file {}", dir.join(name).display());
        }
    }
}

fn is_leftover(name: &OsStr) -> bool {
    let id = name.to_str().and_then(|name| {
        let id = name.strip_prefix(SPARE).or(name.strip_prefix(NEW_FILE))?;
        id.strip_suffix(".tmp")
    });
    id.is_some_and(|id| {
        uuid::Uuid::try_parse(id).is_ok_and(|parsed| parsed.hyphenated().to_string() == id)
    })
}

/// The change time counts too: a swapped file keeps the modification time of its content.
#[allow(
    clippy::unnecessary_cast,
    reason = "the widths of struct stat's fields differ between targets"
)]
fn untouched_for_a_day(stat: &Stat, now: SystemTime) -> bool {
    let touched = (stat.st_mtime as i64).max(stat.st_ctime as i64);
    let touched = SystemTime::UNIX_EPOCH + Duration::from_secs(touched.max(0) as u64);
    now.duration_since(touched)
        .is_ok_and(|age| age > LEFTOVER_AGE)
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
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(not_canonical());
    };
    let dir = open_folder(parent)?;
    let stat = rustix::fs::statat(&dir, name, AtFlags::SYMLINK_NOFOLLOW)?;
    Ok((dir, name, FileId::of_stat(&stat)))
}

/// Opens every directory of the canonical `path` from "/" without following a link.
fn open_folder(path: &Path) -> Result<OwnedFd, Located> {
    let mut parts = path.components();
    if parts.next() != Some(Component::RootDir) {
        return Err(not_canonical());
    }
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut dir: OwnedFd = rustix::fs::open("/", flags, Mode::empty())?;
    for part in parts {
        let Component::Normal(child) = part else {
            return Err(not_canonical());
        };
        dir = rustix::fs::openat(&dir, child, flags, Mode::empty())?;
    }
    Ok(dir)
}

fn not_canonical() -> Located {
    Located::NotCanonical(std::io::Error::new(
        std::io::ErrorKind::InvalidInput,
        "Not a canonical path to a file",
    ))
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

    /// The real swap, with `arrives` run before the first one and `again` before the second.
    fn swap_after(
        arrives: impl Fn(),
        again: impl Fn() -> Result<(), Errno>,
    ) -> impl FnMut(&OwnedFd, &OsStr, &OsStr) -> Result<(), Errno> {
        let mut swaps = 0;
        move |dir, one, other| {
            swaps += 1;
            match swaps {
                1 => arrives(),
                _ => again()?,
            }
            exchange(dir, one, other)
        }
    }

    /// Puts another file at `path`, as a program that saves over it does.
    fn save(path: &Path, content: &[u8]) {
        let theirs = path.with_extension("theirs");
        std::fs::write(&theirs, content).unwrap();
        std::fs::rename(&theirs, path).unwrap();
    }

    fn assert_changed(result: Result<(), ReplaceError>) {
        assert!(matches!(result, Err(ReplaceError::Changed)), "{result:?}");
    }

    #[test]
    fn a_file_changed_since_the_review_is_kept() {
        let (dir, path, id) = reviewed(b"old");
        save(&path, b"mine now");
        let never = |_: &OwnedFd, _: &OsStr, _: &OsStr| panic!("it must not be swapped at all");
        assert_changed(replace_if_same_with(&path, id, b"new", never));
        assert_eq!(std::fs::read(&path).unwrap(), b"mine now");
        assert_eq!(names(dir.path()), ["cover.jpg"]);
    }

    #[test]
    fn a_file_that_arrives_between_the_check_and_the_swap_is_kept() {
        let (dir, path, id) = reviewed(b"old");
        let swap = swap_after(|| save(&path, b"arrived late"), || Ok(()));
        assert_changed(replace_if_same_with(&path, id, b"new", swap));
        assert_eq!(std::fs::read(&path).unwrap(), b"arrived late");
        assert_eq!(names(dir.path()), ["cover.jpg"]);
    }

    #[test]
    fn a_file_removed_before_the_swap_does_not_come_back() {
        let (dir, path, id) = reviewed(b"old");
        let swap = swap_after(|| std::fs::remove_file(&path).unwrap(), || Ok(()));
        assert_changed(replace_if_same_with(&path, id, b"new", swap));
        assert!(names(dir.path()).is_empty());
    }

    #[test]
    fn a_late_file_gets_its_free_name_back_when_the_swap_back_fails() {
        let (dir, path, id) = reviewed(b"old");
        let removed = || {
            std::fs::remove_file(&path).unwrap();
            Ok(())
        };
        let swap = swap_after(|| save(&path, b"arrived late"), removed);
        assert_changed(replace_if_same_with(&path, id, b"new", swap));
        assert_eq!(std::fs::read(&path).unwrap(), b"arrived late");
        assert_eq!(names(dir.path()), ["cover.jpg"]);
    }

    #[test]
    fn a_late_file_is_kept_beside_a_taken_name_when_the_swap_back_fails() {
        for (second, failure) in [
            (&b"new"[..], Err(Errno::IO)),
            (&b"arrived last"[..], Ok(())),
        ] {
            let (dir, path, id) = reviewed(b"old");
            let again = || {
                if failure.is_ok() {
                    save(&path, second);
                }
                failure
            };
            let swap = swap_after(|| save(&path, b"arrived late"), again);
            assert_changed(replace_if_same_with(&path, id, b"new", swap));
            let mut kept = names(dir.path());
            assert_eq!(kept.len(), 2, "{kept:?}");
            let beside = kept.remove(1);
            assert!(
                beside.starts_with(KEPT) && beside.ends_with(".jpg"),
                "{beside}"
            );
            let mut contents = [
                std::fs::read(&path).unwrap(),
                std::fs::read(dir.path().join(&beside)).unwrap(),
            ];
            contents.sort();
            let mut wanted = [second.to_vec(), b"arrived late".to_vec()];
            wanted.sort();
            assert_eq!(contents, wanted);
            remove_leftovers(dir.path(), dir.path(), in_days(9));
            assert_eq!(names(dir.path()), ["cover.jpg", beside.as_str()]);
        }
    }

    #[test]
    fn storage_that_cannot_swap_keeps_the_file() {
        for refusal in [Errno::INVAL, Errno::NOSYS, Errno::OPNOTSUPP] {
            let (dir, path, id) = reviewed(b"old");
            let refused = replace_if_same_with(&path, id, b"new", |_, _, _| Err(refusal));
            assert!(matches!(refused, Err(ReplaceError::Unsupported)));
            assert_eq!(std::fs::read(&path).unwrap(), b"old");
            assert_eq!(
                can_swap_with(dir.path(), |_, _, _| Err(refusal)),
                Some(false)
            );
            assert_eq!(names(dir.path()), ["cover.jpg"]);
        }
    }

    #[test]
    fn a_folder_is_asked_whether_it_can_swap_and_stays_as_it_was() {
        let (dir, _, _) = reviewed(b"old");
        assert_eq!(can_swap(dir.path()), Some(true));
        assert_eq!(can_swap_with(dir.path(), |_, _, _| Err(Errno::IO)), None);
        assert_eq!(can_swap(&dir.path().join("gone")), None);
        assert_eq!(names(dir.path()), ["cover.jpg"]);
    }

    #[test]
    fn the_new_file_has_the_rights_of_the_old_one() {
        use std::os::unix::fs::PermissionsExt;
        for mode in [0o600, 0o664, 0o666] {
            let (_dir, path, _) = reviewed(b"old");
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
            let old = std::fs::symlink_metadata(&path).unwrap();
            replace_if_same(&path, FileId::of(&old), b"new").unwrap();
            let new = std::fs::symlink_metadata(&path).unwrap();
            assert_ne!(new.ino(), old.ino());
            assert_eq!(
                (new.mode() & 0o777, new.uid(), new.gid()),
                (mode, old.uid(), old.gid())
            );
        }
    }

    fn in_days(days: u64) -> SystemTime {
        SystemTime::now() + Duration::from_secs(days * 24 * 60 * 60 + 60)
    }

    fn leftovers() -> [String; 2] {
        [
            spare_name(),
            format!("{NEW_FILE}{}.tmp", uuid::Uuid::new_v4()),
        ]
    }

    #[test]
    fn unfinished_files_go_after_a_day_and_not_before() {
        let (dir, _, _) = reviewed(b"old");
        let root = dir.path().canonicalize().unwrap();
        for name in leftovers() {
            std::fs::write(root.join(name), b"half").unwrap();
        }
        remove_leftovers(&root, &root, in_days(0));
        assert_eq!(names(&root).len(), 3);
        remove_leftovers(&root, &root, in_days(1));
        assert_eq!(names(&root), ["cover.jpg"]);
    }

    #[test]
    fn a_name_that_is_only_similar_is_never_removed() {
        let (dir, _, _) = reviewed(b"old");
        let root = dir.path().canonicalize().unwrap();
        let id = uuid::Uuid::new_v4();
        let similar = [
            format!(".soulbeet-cow-{id}.tmp"),
            format!(".soulbeet-replace-{}.tmp", id.simple()),
            format!(".soulbeet-replace-{id}.jpg"),
            ".soulbeet-replace-mine.tmp".to_string(),
            format!("soulbeet-extras-{id}.tmp"),
        ];
        for name in &similar {
            std::fs::write(root.join(name), b"theirs").unwrap();
        }
        remove_leftovers(&root, &root, in_days(9));
        assert_eq!(names(&root).len(), similar.len() + 1);
    }

    #[test]
    fn only_regular_files_are_removed() {
        let (dir, path, _) = reviewed(b"old");
        let root = dir.path().canonicalize().unwrap();
        let [link, folder] = leftovers();
        std::os::unix::fs::symlink(&path, root.join(link)).unwrap();
        std::fs::create_dir(root.join(folder)).unwrap();
        remove_leftovers(&root, &root, in_days(9));
        assert_eq!(names(&root).len(), 3);
    }

    #[test]
    fn nothing_is_removed_outside_the_folder_or_through_a_link() {
        let (dir, _, _) = reviewed(b"old");
        let root = dir.path().canonicalize().unwrap();
        let (mine, theirs) = (root.join("mine"), root.join("theirs"));
        std::fs::create_dir_all(mine.join("Album")).unwrap();
        std::fs::create_dir(&theirs).unwrap();
        let [one, other] = leftovers();
        std::fs::write(theirs.join(&one), b"half").unwrap();
        std::fs::write(mine.join("Album").join(&other), b"half").unwrap();
        std::os::unix::fs::symlink(&theirs, mine.join("linked")).unwrap();
        remove_leftovers(&mine, &theirs, in_days(9));
        remove_leftovers(&mine, &mine.join("linked"), in_days(9));
        remove_leftovers(&mine, &mine.join("../theirs"), in_days(9));
        assert_eq!(names(&theirs), [one]);
        remove_leftovers(&mine, &mine.join("Album"), in_days(9));
        assert!(names(&mine.join("Album")).is_empty());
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
