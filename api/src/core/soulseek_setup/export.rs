//! A read-only view for slskd. No path outside the dedicated export is ever
//! configured as a share. A random child and marker keep pre-existing host
//! content out of both the mirror and its cleanup.
use super::config::Grant;
use crate::db::DB;
use crate::folder_policy::{canonical_folder_path, overlap, PolicyFolder, PolicyRows};
use crate::import_queue::IMPORT_QUEUE;
use crate::models::discovery_playlist::DiscoveryTrackRow;
use crate::models::legacy_folder::LegacyFolder;
use rustix::fs::{self, AtFlags, Dir, FileType, Mode, OFlags};
use rustix::io::Errno;
use soulbeet::audio::is_audio_path;
use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use uuid::Uuid;

const MUSIC: &str = "/music";
const PUBLIC: &str = ".soulbeet-public";
const MARKER: &str = ".soulbeet-owned";
const PENDING: &str = ".scan-pending";

#[derive(Default)]
pub(super) struct Snapshot {
    pub files: u64,
    pub changed: bool,
    pub pending: bool,
}

fn target<'a>(owner: &str, folders: &'a [PolicyFolder]) -> Option<&'a PolicyFolder> {
    let folder = folders
        .iter()
        .find(|f| f.user_id == owner && f.owner_is_admin)?;
    let path = folder.path.as_deref().ok()?;
    let public = Path::new(MUSIC).join(PUBLIC);
    if path != folder.stored_path
        || path.parent() != Some(Path::new(MUSIC))
        || !path.file_name().is_some_and(allowed)
        || folders.iter().any(|f| {
            f.path.as_ref().map_or(true, |p| {
                (f.id != folder.id && overlap(path, p).is_some()) || overlap(&public, p).is_some()
            })
        })
    {
        return None;
    }
    Some(folder)
}

pub(super) async fn select(owner: &str) -> Result<Grant, String> {
    let rows = PolicyRows::load().await.map_err(|_| "storage")?;
    let (folders, _) = rows.inputs();
    let folder = target(owner, &folders).ok_or("sharing")?;
    Ok(Grant {
        id: Uuid::new_v4(),
        folder: folder.id.clone(),
        owner: owner.into(),
        path: folder.stored_path.clone(),
    })
}

fn still_selected(grant: &Grant, folders: &[PolicyFolder]) -> bool {
    target(&grant.owner, folders)
        .is_some_and(|f| f.stored_path == grant.path && f.id == grant.folder)
}

pub(super) async fn authorized(grant: &Grant) -> bool {
    PolicyRows::load()
        .await
        .is_ok_and(|rows| still_selected(grant, &rows.inputs().0))
}

pub(super) async fn refresh(grant: &Grant) -> Result<Snapshot, String> {
    let guard = IMPORT_QUEUE
        .folder_locks()
        .read_pair(&grant.path, &Path::new(MUSIC).join(PUBLIC))
        .await;
    if !authorized(grant).await {
        return Err("sharing".into());
    }
    let pending = DiscoveryTrackRow::pending_for_user_in(&DB, &grant.owner)
        .await
        .map_err(|_| "storage")?;
    let legacy = LegacyFolder::unmigrated_paths_for_user_in(&DB, &grant.owner)
        .await
        .map_err(|_| "storage")?;
    let grant = grant.clone();
    tokio::task::spawn_blocking(move || {
        let _guard = guard;
        let mut skip = HashSet::new();
        for path in pending.into_iter().map(|t| t.path).chain(legacy) {
            let path = canonical_folder_path(Path::new(&path)).map_err(|_| "sharing")?;
            if grant.path.starts_with(&path) {
                return Err("sharing");
            }
            skip.insert(path);
        }
        mirror(Path::new(MUSIC), &grant, &skip).map_err(|_| "sharing")
    })
    .await
    .map_err(|_| "sharing")?
    .map_err(String::from)
}

pub(super) async fn revoke(grant: &Grant) -> Result<(), String> {
    let id = grant.id;
    tokio::task::spawn_blocking(move || remove(Path::new(MUSIC), id))
        .await
        .map_err(|_| "sharing")?
        .map_err(|_| "sharing".into())
}

fn allowed(name: &OsStr) -> bool {
    name.to_str().is_some_and(|s| !super::reserved_segment(s))
}

fn directory(parent: &OwnedFd, name: &OsStr) -> rustix::io::Result<OwnedFd> {
    fs::openat(
        parent,
        name,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC | OFlags::NOFOLLOW,
        Mode::empty(),
    )
}

fn ensure(parent: &OwnedFd, name: &OsStr) -> io::Result<OwnedFd> {
    match fs::mkdirat(parent, name, Mode::RWXU) {
        Ok(_) | Err(Errno::EXIST) => Ok(directory(parent, name)?),
        Err(e) => Err(e.into()),
    }
}

fn root(path: &Path) -> rustix::io::Result<OwnedFd> {
    fs::open(
        path,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
}

fn owned(public: &OwnedFd, id: &str, create: bool) -> io::Result<OwnedFd> {
    if create {
        match fs::mkdirat(public, id, Mode::RWXU) {
            Ok(()) => {
                let folder = directory(public, id.as_ref())?;
                let fd = fs::openat(
                    &folder,
                    MARKER,
                    OFlags::CREATE | OFlags::WRONLY | OFlags::EXCL | OFlags::CLOEXEC,
                    Mode::RUSR | Mode::WUSR,
                )?;
                File::from(fd).write_all(id.as_bytes())?;
                return Ok(folder);
            }
            Err(Errno::EXIST) => (),
            Err(e) => return Err(e.into()),
        }
    }
    let folder = directory(public, id.as_ref())?;
    let fd = fs::openat(
        &folder,
        MARKER,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    let mut marker = String::new();
    File::from(fd).take(100).read_to_string(&mut marker)?;
    if marker != id {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(folder)
}

fn names(dir: &OwnedFd) -> io::Result<HashSet<OsString>> {
    let mut names = HashSet::new();
    for entry in Dir::read_from(dir)? {
        let entry = entry?;
        let name = OsStr::from_bytes(entry.file_name().to_bytes());
        if name != "." && name != ".." {
            names.insert(name.to_owned());
        }
    }
    Ok(names)
}

fn delete(parent: &OwnedFd, name: &OsStr) -> io::Result<()> {
    let stat = fs::statat(parent, name, AtFlags::SYMLINK_NOFOLLOW)?;
    if FileType::from_raw_mode(stat.st_mode).is_dir() {
        let dir = directory(parent, name)?;
        for child in names(&dir)? {
            delete(&dir, &child)?;
        }
        fs::unlinkat(parent, name, AtFlags::REMOVEDIR)?;
    } else {
        fs::unlinkat(parent, name, AtFlags::empty())?;
    }
    Ok(())
}

fn remove(music: &Path, id: Uuid) -> io::Result<()> {
    let id = id.to_string();
    let public = directory(&root(music)?, PUBLIC.as_ref())?;
    if matches!(directory(&public, id.as_ref()), Err(Errno::NOENT)) {
        return Ok(());
    }
    let folder = owned(&public, &id, false)?;
    if names(&folder)?.contains(OsStr::new("Music")) {
        delete(&folder, "Music".as_ref())?;
    }
    clear_pending(&folder)?;
    fs::unlinkat(&folder, MARKER, AtFlags::empty())?;
    fs::unlinkat(&public, id.as_str(), AtFlags::REMOVEDIR)?;
    Ok(())
}

fn clear_pending(folder: &OwnedFd) -> io::Result<()> {
    match fs::unlinkat(folder, PENDING, AtFlags::empty()) {
        Ok(()) | Err(Errno::NOENT) => Ok(()),
        Err(e) => Err(e.into()),
    }
}

pub(super) fn scanned(id: Uuid) -> io::Result<()> {
    let public = directory(&root(Path::new(MUSIC))?, PUBLIC.as_ref())?;
    clear_pending(&owned(&public, &id.to_string(), false)?)
}

fn mirror(music: &Path, grant: &Grant, skip: &HashSet<PathBuf>) -> io::Result<Snapshot> {
    let root = root(music)?;
    let owner = grant.path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    if grant.path.parent() != Some(music) || !allowed(owner) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let source = directory(&root, owner)?;
    let public = ensure(&root, PUBLIC.as_ref())?;
    let work = owned(&public, &grant.id.to_string(), true)?;
    let target = ensure(&work, "Music".as_ref())?;
    let pending = match fs::statat(&work, PENDING, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(_) => true,
        Err(Errno::NOENT) => false,
        Err(e) => return Err(e.into()),
    };
    let mut view = Mirror {
        work,
        skip,
        snapshot: Snapshot {
            pending,
            ..Default::default()
        },
    };
    view.sync(&source, &target, &grant.path)?;
    Ok(view.snapshot)
}

struct Mirror<'a> {
    work: OwnedFd,
    skip: &'a HashSet<PathBuf>,
    snapshot: Snapshot,
}

impl Mirror<'_> {
    // slskd can restore its old index even after a restart. Record the need
    // to scan before the first change, including renames with the same count.
    fn changing(&mut self) -> io::Result<()> {
        if !self.snapshot.pending {
            fs::openat(
                &self.work,
                PENDING,
                OFlags::CREATE | OFlags::WRONLY | OFlags::EXCL | OFlags::CLOEXEC,
                Mode::RUSR | Mode::WUSR,
            )?;
            self.snapshot.pending = true;
        }
        self.snapshot.changed = true;
        Ok(())
    }

    /// Walk via directory descriptors so switching a parent for a symlink can
    /// never cause a descent into another user's library.
    fn sync(&mut self, src: &OwnedFd, dst: &OwnedFd, path: &Path) -> io::Result<bool> {
        let mut stale = names(dst)?;
        let mut populated = false;
        for name in names(src)?.into_iter().filter(|n| allowed(n)) {
            let child = path.join(&name);
            if self.skip.contains(&child) {
                continue;
            }
            let source = fs::statat(src, &name, AtFlags::SYMLINK_NOFOLLOW)?;
            let kind = FileType::from_raw_mode(source.st_mode);
            if kind.is_dir() {
                let sub = directory(src, &name)?;
                let dest = ensure(dst, &name)?;
                if self.sync(&sub, &dest, &child)? {
                    populated = true;
                } else {
                    fs::unlinkat(dst, &name, AtFlags::REMOVEDIR)?;
                }
            } else if kind.is_file() && is_audio_path(&child) {
                populated = true;
                self.snapshot.files += 1;
                let matches = |s: fs::Stat| {
                    s.st_dev == source.st_dev
                        && s.st_ino == source.st_ino
                        && FileType::from_raw_mode(s.st_mode).is_file()
                };
                if !fs::statat(dst, &name, AtFlags::SYMLINK_NOFOLLOW).is_ok_and(matches) {
                    self.changing()?;
                    // Stage outside the share, verify the inode, then publish.
                    let tmp = Uuid::new_v4().to_string();
                    fs::linkat(src, &name, &self.work, &tmp, AtFlags::empty())?;
                    if !fs::statat(&self.work, &tmp, AtFlags::SYMLINK_NOFOLLOW).is_ok_and(matches) {
                        fs::unlinkat(&self.work, &tmp, AtFlags::empty())?;
                        return Err(io::ErrorKind::InvalidData.into());
                    }
                    if let Err(e) = fs::renameat(&self.work, &tmp, dst, &name) {
                        fs::unlinkat(&self.work, &tmp, AtFlags::empty())?;
                        return Err(e.into());
                    }
                }
            } else {
                continue;
            }
            stale.remove(&name);
        }
        for name in stale {
            self.changing()?;
            delete(dst, name.as_os_str())?;
        }
        Ok(populated)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::{symlink, MetadataExt};

    fn fixture() -> (tempfile::TempDir, Grant, PathBuf) {
        let temp = tempfile::tempdir().unwrap();
        let grant = Grant {
            id: Uuid::new_v4(),
            owner: "owner".into(),
            folder: "library".into(),
            path: temp.path().join("first"),
        };
        fs::create_dir(&grant.path).unwrap();
        let target = temp
            .path()
            .join(PUBLIC)
            .join(grant.id.to_string())
            .join("Music");
        (temp, grant, target)
    }

    #[test]
    fn grant_never_follows_a_reassigned_recreated_or_overlapping_folder() {
        let path = PathBuf::from("/music/first");
        let grant = Grant {
            id: Uuid::new_v4(),
            owner: "owner".into(),
            folder: "library".into(),
            path: path.clone(),
        };
        let owned = PolicyFolder {
            id: grant.folder.clone(),
            user_id: grant.owner.clone(),
            owner_is_admin: true,
            path: Ok(path.clone()),
            stored_path: path.clone(),
        };
        assert!(still_selected(&grant, std::slice::from_ref(&owned)));
        assert!(!still_selected(&grant, &[]));
        let moved = PathBuf::from("/music/reassigned");
        for changed in [
            PolicyFolder {
                user_id: "other".into(),
                ..owned.clone()
            },
            PolicyFolder {
                owner_is_admin: false,
                ..owned.clone()
            },
            PolicyFolder {
                id: "new-id".into(),
                ..owned.clone()
            },
            PolicyFolder {
                path: Ok(moved.clone()),
                stored_path: moved,
                ..owned.clone()
            },
        ] {
            assert!(!still_selected(&grant, &[changed]));
        }
        let other = PolicyFolder {
            id: "new-id".into(),
            user_id: "other".into(),
            path: Ok(path.join("other")),
            ..owned.clone()
        };
        assert!(!still_selected(&grant, &[owned, other]));
    }

    #[test]
    fn empty_then_populated_library_uses_only_regular_permitted_audio() {
        let (temp, grant, target) = fixture();
        let skip = HashSet::from([grant.path.join("pending.ogg")]);
        let sync = || mirror(temp.path(), &grant, &skip).unwrap();
        assert!(!sync().changed);
        assert!(target.is_dir());
        let other = temp.path().join("other");
        fs::create_dir(&other).unwrap();
        fs::write(other.join("other.mp3"), []).unwrap();
        symlink(&other, grant.path.join("other")).unwrap();
        symlink(other.join("other.mp3"), grant.path.join("leak.mp3")).unwrap();
        for path in [
            "pending.ogg",
            "notes.txt",
            "discoveRY/mix.mp3",
            ".hidden.mp3",
            ".hidden/a.flac",
            "downloads/live.mp3",
            "Album/Track.FLAC",
        ] {
            let path = grant.path.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, []).unwrap();
        }
        assert!(sync().changed);
        assert!(!sync().changed, "no rescan for an unchanged library");
        assert_eq!(fs::read_dir(&target).unwrap().count(), 1);
        let track = grant.path.join("Album/Track.FLAC");
        assert_eq!(
            fs::metadata(&track).unwrap().ino(),
            fs::metadata(target.join("Album/Track.FLAC")).unwrap().ino()
        );
        fs::remove_file(&track).unwrap();
        assert!(sync().changed);
        assert_eq!(fs::read_dir(&target).unwrap().count(), 0);
        fs::write(&track, []).unwrap();
        assert!(sync().changed);
        remove(temp.path(), grant.id).unwrap();
        remove(temp.path(), grant.id).unwrap();
        assert!(!target.exists());
        assert!(track.is_file());
        assert!(other.join("other.mp3").is_file());
    }

    #[test]
    fn interrupted_export_stays_pending_even_after_a_same_count_rename() {
        let (temp, grant, target) = fixture();
        let sync = || mirror(temp.path(), &grant, &HashSet::new()).unwrap();
        let work = || root(target.parent().unwrap()).unwrap();
        let a = grant.path.join("a.flac");
        let b = grant.path.join("b.flac");
        fs::write(&a, []).unwrap();
        assert!(sync().pending);
        clear_pending(&work()).unwrap();
        assert!(!sync().pending);
        fs::rename(a, &b).unwrap();
        assert!(sync().changed);
        let resumed = sync();
        assert!(!resumed.changed && resumed.pending);
        assert_eq!(resumed.files, 1);
        clear_pending(&work()).unwrap();
        assert!(!sync().pending);
        fs::remove_file(b).unwrap();
        assert!(sync().pending);
        assert_eq!(sync().files, 0);
        remove(temp.path(), grant.id).unwrap();
        assert!(!target.parent().unwrap().exists());
    }

    #[test]
    fn unknown_export_or_symlink_root_is_never_modified() {
        let (temp, grant, target) = fixture();
        fs::create_dir_all(&target).unwrap();
        let private = target.join("private.mp3");
        fs::write(&private, []).unwrap();
        assert!(mirror(temp.path(), &grant, &HashSet::new()).is_err());
        assert!(remove(temp.path(), grant.id).is_err());
        assert!(private.is_file());
        let renamed = temp.path().join("private");
        fs::rename(temp.path().join(PUBLIC), &renamed).unwrap();
        symlink(&renamed, temp.path().join(PUBLIC)).unwrap();
        assert!(mirror(temp.path(), &grant, &HashSet::new()).is_err());
        assert!(remove(temp.path(), grant.id).is_err());
        assert!(private.is_file());
    }
}
