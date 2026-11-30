//! Filesystem linking primitives for Track Sharing and Legacy Folder Migration.
//!
//! Strategy for [`link_or_copy_file`]:
//! 1. On Linux, try a zero-copy `FICLONE` reflink into a sibling temp file first
//!    (0 extra disk bytes AND an independent inode `st_nlink == 1` on OpenZFS 2.2+,
//!    Btrfs, and XFS).
//! 2. If reflink is unsupported (ext4, tmpfs, non-Linux), fall back to
//!    `std::fs::hard_link` (0 extra disk bytes on the same filesystem).
//! 3. If hardlink fails across devices (`EXDEV`), perform an atomic regular file
//!    copy preserving permissions and modification time and syncing to disk.

use super::{is_album_art, Sidecars};
use crate::models::track_share::LinkMode;
use std::ffi::OsStr;
use std::path::Path;

/// Predicts whether `src` and `dst_root` sit on the same filesystem device
/// (`st_dev` match -> `LinkMode::Hardlink` zero-copy estimate, otherwise
/// `LinkMode::Copy` as a conservative dry-run estimate; actual Linux writes
/// try `FICLONE` reflink first before falling back to hardlink). Walks
/// `dst_root.ancestors()` to find the nearest existing directory so dry-run
/// previews stay accurate even before `dst_root` is created on disk.
pub fn predict_link_mode(src: &Path, dst_root: &Path) -> LinkMode {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let Ok(a) = std::fs::symlink_metadata(src) else {
            return LinkMode::Copy;
        };
        for ancestor in dst_root.ancestors() {
            if let Ok(b) = std::fs::metadata(ancestor) {
                return if a.dev() == b.dev() {
                    LinkMode::Hardlink
                } else {
                    LinkMode::Copy
                };
            }
        }
        LinkMode::Copy
    }
    #[cfg(not(unix))]
    {
        let _ = (src, dst_root);
        LinkMode::Copy
    }
}

fn validate_copy_endpoints<'a>(
    src: &Path,
    dst: &'a Path,
) -> std::io::Result<(&'a Path, std::fs::Metadata)> {
    let src_meta = std::fs::symlink_metadata(src)?;
    if src_meta.file_type().is_symlink() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "Refusing to share a symbolic link",
        ));
    }
    if !src_meta.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "Source path is not a regular file",
        ));
    }
    if dst.try_exists()? {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "Destination file already exists",
        ));
    }
    let parent = dst.parent().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "Destination path has no parent directory",
        )
    })?;
    std::fs::create_dir_all(parent)?;
    Ok((parent, src_meta))
}

/// Reflinks (Linux `FICLONE`), hardlinks, or atomically copies `src` to `dst`
/// without altering `src`. Refuses symbolic links on `src` and refuses existing
/// destinations.
pub fn link_or_copy_file(src: &Path, dst: &Path) -> std::io::Result<LinkMode> {
    let (parent, src_meta) = validate_copy_endpoints(src, dst)?;

    #[cfg(target_os = "linux")]
    if try_reflink_file(src, dst, parent, &src_meta)? {
        return Ok(LinkMode::Reflink);
    }

    match std::fs::hard_link(src, dst) {
        Ok(()) => return Ok(LinkMode::Hardlink),
        Err(e) if is_cross_device(&e) => {}
        Err(e) => return Err(e),
    }

    atomic_copy_file(src, dst, parent, &src_meta)?;
    Ok(LinkMode::Copy)
}

/// Reflinks (Linux `FICLONE`) or atomically copies `src` to `dst` without
/// altering `src` and without ever creating a hardlink. Refuses symbolic links
/// on `src` and refuses existing destinations.
pub fn copy_or_reflink_file(src: &Path, dst: &Path) -> std::io::Result<LinkMode> {
    let (parent, src_meta) = validate_copy_endpoints(src, dst)?;

    #[cfg(target_os = "linux")]
    if try_reflink_file(src, dst, parent, &src_meta)? {
        return Ok(LinkMode::Reflink);
    }

    atomic_copy_file(src, dst, parent, &src_meta)?;
    Ok(LinkMode::Copy)
}

fn is_cross_device(e: &std::io::Error) -> bool {
    #[cfg(unix)]
    const EXDEV: i32 = 18;
    #[cfg(not(unix))]
    const EXDEV: i32 = -1;
    e.kind() == std::io::ErrorKind::CrossesDevices || e.raw_os_error() == Some(EXDEV)
}

fn finalize_temp_file(
    dst_file: std::fs::File,
    tmp: &Path,
    dst: &Path,
    src_meta: &std::fs::Metadata,
) -> std::io::Result<()> {
    let _ = dst_file.set_permissions(src_meta.permissions());
    if let Ok(mtime) = src_meta.modified() {
        let _ = dst_file.set_modified(mtime);
    }
    dst_file.sync_all()?;
    drop(dst_file);

    if dst.try_exists()? {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "Destination file appeared during share",
        ));
    }
    std::fs::rename(tmp, dst)
}

/// Attempts a Linux `FICLONE` CoW reflink from `src` into a sibling temp file,
/// preserving permissions and mtime and atomically renaming into `dst`.
///
/// Returns `Ok(true)` if the reflink succeeded, `Ok(false)` (with the temp file
/// immediately removed) if `ioctl_ficlone` returned an error such as `EOPNOTSUPP`,
/// `EXDEV`, or `EINVAL`, or `Err` on unexpected I/O / race errors.
#[cfg(target_os = "linux")]
fn try_reflink_file(
    src: &Path,
    dst: &Path,
    parent: &Path,
    src_meta: &std::fs::Metadata,
) -> std::io::Result<bool> {
    let src_file = std::fs::File::open(src)?;
    let tmp = parent.join(format!(".soulbeet-share-{}.tmp", uuid::Uuid::new_v4()));
    let dst_file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)?;

    match rustix::fs::ioctl_ficlone(&dst_file, &src_file) {
        Ok(()) => {}
        Err(_) => {
            drop(dst_file);
            let _ = std::fs::remove_file(&tmp);
            return Ok(false);
        }
    }

    if let Err(e) = finalize_temp_file(dst_file, &tmp, dst, src_meta) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(true)
}

fn atomic_copy_file(
    src: &Path,
    dst: &Path,
    parent: &Path,
    src_meta: &std::fs::Metadata,
) -> std::io::Result<()> {
    let tmp = parent.join(format!(".soulbeet-share-{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| -> std::io::Result<()> {
        let mut src_file = std::fs::File::open(src)?;
        let mut dst_file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        std::io::copy(&mut src_file, &mut dst_file)?;
        finalize_temp_file(dst_file, &tmp, dst, src_meta)
    })();

    if let Err(e) = result {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

/// Non-destructively shares track sidecars (`{stem}.lrc`, `{stem}.txt`) and
/// album artwork (`cover.jpg`, etc.) into `dst_dir`. Never removes source files
/// and never overwrites existing files or existing album art in `dst_dir`.
pub fn share_sidecars(sidecars: &Sidecars, dst_dir: &Path, new_stem: Option<&OsStr>) -> Vec<String> {
    let mut warnings = Vec::new();
    for file in &sidecars.track_files {
        let Some(file_name) = file.file_name() else {
            continue;
        };
        let target_name = match (new_stem.and_then(|s| s.to_str()), file.extension().and_then(|e| e.to_str())) {
            (Some(stem), Some(ext)) => std::ffi::OsString::from(format!("{stem}.{ext}")),
            _ => file_name.to_os_string(),
        };
        let target = dst_dir.join(target_name);
        if target.exists() {
            continue;
        }
        if let Err(e) = copy_or_reflink_file(file, &target) {
            warnings.push(format!(
                "Could not share sidecar {}: {e}",
                file_name.to_string_lossy()
            ));
        }
    }

    let dst_already_has_art = std::fs::read_dir(dst_dir)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .any(|entry| {
            entry.path().is_file()
                && entry
                    .file_name()
                    .to_str()
                    .is_some_and(is_album_art)
        });

    if !dst_already_has_art {
        for art in &sidecars.album_art {
            let Some(file_name) = art.file_name() else {
                continue;
            };
            let target = dst_dir.join(file_name);
            if target.exists() {
                continue;
            }
            if let Err(e) = copy_or_reflink_file(art, &target) {
                warnings.push(format!(
                    "Could not share cover art {}: {e}",
                    file_name.to_string_lossy()
                ));
            }
        }
    }
    warnings
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{symlink, MetadataExt};

    #[test]
    fn reflinks_or_hardlinks_same_filesystem_and_refuses_existing_or_symlinks() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("alice/Artist/Album/01.flac");
        let dst = dir.path().join("bob/Artist/Album/01.flac");
        std::fs::create_dir_all(src.parent().unwrap()).unwrap();
        std::fs::write(&src, b"flac audio").unwrap();

        let mode = link_or_copy_file(&src, &dst).unwrap();
        assert_eq!(std::fs::read(&dst).unwrap(), b"flac audio");
        match mode {
            LinkMode::Reflink => {
                assert_eq!(std::fs::symlink_metadata(&src).unwrap().nlink(), 1);
                assert_eq!(std::fs::symlink_metadata(&dst).unwrap().nlink(), 1);
                assert_ne!(
                    std::fs::symlink_metadata(&src).unwrap().ino(),
                    std::fs::symlink_metadata(&dst).unwrap().ino()
                );
            }
            LinkMode::Hardlink => {
                assert_eq!(std::fs::symlink_metadata(&src).unwrap().nlink(), 2);
                assert_eq!(
                    std::fs::symlink_metadata(&src).unwrap().ino(),
                    std::fs::symlink_metadata(&dst).unwrap().ino()
                );
            }
            LinkMode::Copy => panic!("expected Reflink or Hardlink on same filesystem"),
        }

        // Verify no leftover .soulbeet-share-*.tmp files remain after reflink or hardlink fallback.
        let leftovers: Vec<_> = std::fs::read_dir(dst.parent().unwrap())
            .unwrap()
            .flatten()
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with(".soulbeet-share-")
            })
            .collect();
        assert!(leftovers.is_empty(), "leftover temp files: {leftovers:?}");

        // Existing destination refused cleanly.
        let err = link_or_copy_file(&src, &dst).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::AlreadyExists);

        // Symlink source refused cleanly.
        let link_path = dir.path().join("alice/sym.flac");
        symlink(&src, &link_path).unwrap();
        let err = link_or_copy_file(&link_path, &dir.path().join("bob/sym.flac")).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
    }

    #[test]
    fn link_or_copy_cleans_up_temp_files_when_falling_back_from_reflink_to_hardlink() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src/01.flac");
        let dst = dir.path().join("dst/01.flac");
        std::fs::create_dir_all(src.parent().unwrap()).unwrap();
        std::fs::write(&src, b"fallback test audio bytes").unwrap();

        let mode = link_or_copy_file(&src, &dst).unwrap();
        assert!(
            matches!(mode, LinkMode::Reflink | LinkMode::Hardlink),
            "expected Reflink or Hardlink on same filesystem, got {mode:?}"
        );
        assert_eq!(std::fs::read(&dst).unwrap(), b"fallback test audio bytes");

        // Ensure dst parent has strictly the single target file and zero temp files.
        let entries: Vec<String> = std::fs::read_dir(dst.parent().unwrap())
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, vec!["01.flac".to_string()]);
    }

    #[test]
    fn share_sidecars_preserves_source_and_does_not_overwrite_existing_art() {
        let dir = tempfile::tempdir().unwrap();
        let src_dir = dir.path().join("alice/Album");
        let dst_dir = dir.path().join("bob/Album");
        std::fs::create_dir_all(&src_dir).unwrap();
        std::fs::create_dir_all(&dst_dir).unwrap();

        let lrc = src_dir.join("01.lrc");
        let art = src_dir.join("cover.jpg");
        std::fs::write(&lrc, b"[00:01] hello").unwrap();
        std::fs::write(&art, b"alice cover").unwrap();
        std::fs::write(dst_dir.join("folder.png"), b"bob cover").unwrap();

        let sidecars = Sidecars {
            track_files: vec![lrc.clone()],
            album_art: vec![art.clone()],
        };
        let warnings = share_sidecars(&sidecars, &dst_dir, None);
        assert!(warnings.is_empty());
        assert!(dst_dir.join("01.lrc").exists());
        assert!(lrc.exists());
        assert!(!dst_dir.join("cover.jpg").exists(), "should keep bob's existing art");
    }

    #[test]
    fn predict_link_mode_walks_ancestors_when_dst_root_does_not_exist_yet() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("alice/01.flac");
        std::fs::create_dir_all(src.parent().unwrap()).unwrap();
        std::fs::write(&src, b"audio").unwrap();

        let missing_dst_root = dir.path().join("bob/not/created/yet");
        assert!(!missing_dst_root.exists());
        assert_eq!(predict_link_mode(&src, &missing_dst_root), LinkMode::Hardlink);
    }

    #[test]
    fn copy_or_reflink_and_share_sidecars_never_hardlink_lrc_or_cover_art() {
        let dir = tempfile::tempdir().unwrap();
        let src_dir = dir.path().join("alice/Album");
        let dst_dir = dir.path().join("bob/Album");
        std::fs::create_dir_all(&src_dir).unwrap();
        std::fs::create_dir_all(&dst_dir).unwrap();

        let lrc = src_dir.join("01.lrc");
        let art = src_dir.join("cover.jpg");
        std::fs::write(&lrc, b"[00:01] original lyrics").unwrap();
        std::fs::write(&art, b"original cover bytes").unwrap();

        let sidecars = Sidecars {
            track_files: vec![lrc.clone()],
            album_art: vec![art.clone()],
        };
        let warnings = share_sidecars(&sidecars, &dst_dir, None);
        assert!(warnings.is_empty(), "unexpected warnings: {warnings:?}");

        let dst_lrc = dst_dir.join("01.lrc");
        let dst_art = dst_dir.join("cover.jpg");
        assert!(dst_lrc.exists());
        assert!(dst_art.exists());

        // Neither lyrics nor cover art may be hardlinked (nlink must stay 1, distinct inodes).
        assert_eq!(std::fs::symlink_metadata(&lrc).unwrap().nlink(), 1);
        assert_eq!(std::fs::symlink_metadata(&dst_lrc).unwrap().nlink(), 1);
        assert_ne!(
            std::fs::symlink_metadata(&lrc).unwrap().ino(),
            std::fs::symlink_metadata(&dst_lrc).unwrap().ino()
        );
        assert_eq!(std::fs::symlink_metadata(&art).unwrap().nlink(), 1);
        assert_eq!(std::fs::symlink_metadata(&dst_art).unwrap().nlink(), 1);
        assert_ne!(
            std::fs::symlink_metadata(&art).unwrap().ino(),
            std::fs::symlink_metadata(&dst_art).unwrap().ino()
        );

        // Mutating recipient's cover art or lyrics in place leaves sender untouched.
        std::fs::write(&dst_lrc, b"bob edited lyrics").unwrap();
        std::fs::write(&dst_art, b"bob resized cover").unwrap();
        assert_eq!(std::fs::read(&lrc).unwrap(), b"[00:01] original lyrics");
        assert_eq!(std::fs::read(&art).unwrap(), b"original cover bytes");

        // Direct copy_or_reflink_file never returns LinkMode::Hardlink.
        let direct_dst = dst_dir.join("direct.jpg");
        let mode = copy_or_reflink_file(&art, &direct_dst).unwrap();
        assert_ne!(mode, LinkMode::Hardlink);
        assert_eq!(std::fs::symlink_metadata(&direct_dst).unwrap().nlink(), 1);
    }
}
