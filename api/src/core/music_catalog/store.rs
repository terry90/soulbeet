//! The files of the catalog:
//!
//! ```text
//! <dir>/snapshots/<generation>/{catalog.db, manifest.json, manifest.json.sig}
//! <dir>/staging/{catalog.db, manifest.json, manifest.json.sig, parts_done}
//! ```

use std::fs::{self, File};
use std::io::{self, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use soulbeet::local_catalog::manifest::{Generation, Manifest, MANIFEST_FILE, SIGNATURE_SUFFIX};
use soulbeet::partial::sync_dir;

use super::download::Signed;

pub(super) const CATALOG_FILE: &str = "catalog.db";
const PARTS_DONE_FILE: &str = "parts_done";

#[derive(Clone)]
pub(super) struct Store {
    dir: PathBuf,
}

impl Store {
    pub(super) fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// The catalog folder, or the closest folder above it that exists: where free space counts.
    pub(super) fn volume(&self) -> PathBuf {
        (self.dir.ancestors())
            .find(|dir| dir.exists())
            .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
    }

    fn snapshots(&self) -> PathBuf {
        self.dir.join("snapshots")
    }

    pub(super) fn snapshot(&self, generation: Generation) -> PathBuf {
        self.snapshots().join(generation.to_string())
    }

    /// Whether the disk is the one that a catalog was put on.
    pub(super) fn is_there(&self) -> bool {
        self.snapshots().is_dir()
    }

    fn staging(&self) -> PathBuf {
        self.dir.join("staging")
    }

    pub(super) fn staged_file(&self) -> PathBuf {
        self.staging().join(CATALOG_FILE)
    }

    /// The manifest of an interrupted installation and its signature.
    pub(super) fn staged(&self) -> Option<(Vec<u8>, String)> {
        let staging = self.staging();
        Some((
            fs::read(staging.join(MANIFEST_FILE)).ok()?,
            fs::read_to_string(staging.join(signature_file())).ok()?,
        ))
    }

    /// How many parts of exactly this catalog are staged and checked.
    pub(super) fn parts_done(&self, signed: &Signed) -> usize {
        let staged = (self.staged()).and_then(|(bytes, _)| Manifest::parse(&bytes).ok());
        // The rest of a manifest can change while its catalog stays the same.
        let of = |m: &Manifest| (m.generation, m.file_sha256.clone(), m.parts.clone());
        if staged.is_none_or(|staged| of(&staged) != of(&signed.manifest)) {
            return 0;
        }
        let done = (fs::read_to_string(self.staging().join(PARTS_DONE_FILE)).ok())
            .and_then(|done| done.parse().ok())
            .filter(|done| *done <= signed.manifest.parts.len())
            .unwrap_or(0);
        let there = fs::metadata(self.staged_file()).map_or(0, |file| file.len());
        if there < raw_bytes(&signed.manifest, done) {
            0
        } else {
            done
        }
    }

    /// Makes room for `signed` in the staging folder, and keeps the parts of it that are there.
    pub(super) fn stage(&self, signed: &Signed) -> io::Result<usize> {
        let done = self.parts_done(signed);
        if done == 0 {
            self.discard_staged()?;
            let staging = self.staging();
            fs::create_dir_all(&staging)?;
            fs::create_dir_all(self.snapshots())?;
            sync_dir(&self.dir)?;
            put(&staging, &signature_file(), signed.signature.as_bytes())?;
            put(&staging, MANIFEST_FILE, &signed.bytes)?;
        }
        Ok(done)
    }

    pub(super) fn count_parts(&self, done: usize) -> io::Result<()> {
        put(
            &self.staging(),
            PARTS_DONE_FILE,
            done.to_string().as_bytes(),
        )
    }

    pub(super) fn discard_staged(&self) -> io::Result<()> {
        let staging = self.staging();
        let ours = [CATALOG_FILE, MANIFEST_FILE, &signature_file()];
        // One with none of these is somebody else's.
        if !ours.iter().any(|name| staging.join(name).exists()) {
            return Ok(());
        }
        remove_folder(&staging)
    }

    /// Moves the staged catalog to its place in one step.
    pub(super) fn promote(&self, generation: Generation) -> io::Result<()> {
        let (staging, snapshots) = (self.staging(), self.snapshots());
        sync_dir(&staging)?;
        fs::rename(&staging, self.snapshot(generation))?;
        sync_dir(&snapshots)?;
        sync_dir(&self.dir)?;
        fs::remove_file(self.snapshot(generation).join(PARTS_DONE_FILE))
    }

    /// The manifest of an installed catalog whose file is whole.
    pub(super) fn installed(&self, generation: Generation) -> Result<Manifest, String> {
        let folder = self.snapshot(generation);
        let bytes = fs::read(folder.join(MANIFEST_FILE)).map_err(|e| e.to_string())?;
        let manifest = Manifest::parse(&bytes).map_err(|e| e.to_string())?;
        let file = fs::metadata(folder.join(CATALOG_FILE)).map_err(|e| e.to_string())?;
        if manifest.generation != generation || manifest.file_bytes != file.len() {
            return Err("the file is not the one its manifest lists".into());
        }
        Ok(manifest)
    }

    /// Every catalog on the disk but `kept`.
    pub(super) fn others(&self, kept: &[Generation]) -> Vec<Generation> {
        (fs::read_dir(self.snapshots()).into_iter().flatten())
            .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse().ok())
            .filter(|generation| !kept.contains(generation))
            .collect()
    }

    pub(super) fn remove_others(&self, kept: &[Generation]) -> io::Result<()> {
        (self.others(kept).into_iter()).try_for_each(|old| remove_folder(&self.snapshot(old)))
    }

    /// What must still be written for `signed`, less what goes before it is written, which is
    /// every catalog but `stays`.
    pub(super) fn bytes_to_add(&self, signed: &Signed, stays: Option<Generation>) -> i64 {
        let done = self.parts_done(signed);
        let left = signed.manifest.file_bytes - raw_bytes(&signed.manifest, done);
        let kept: Vec<_> = stays.into_iter().collect();
        let mut goes: u64 = (self.others(&kept).into_iter())
            .map(|old| folder_bytes(&self.snapshot(old)))
            .sum();
        if done == 0 {
            goes += folder_bytes(&self.staging());
        }
        left as i64 - goes as i64
    }
}

fn signature_file() -> String {
    format!("{MANIFEST_FILE}{SIGNATURE_SUFFIX}")
}

fn raw_bytes(manifest: &Manifest, parts: usize) -> u64 {
    manifest.parts[..parts]
        .iter()
        .map(|part| part.raw_bytes)
        .sum()
}

/// What the files take on the disk, which is less than their length where the file system
/// compresses.
fn folder_bytes(folder: &Path) -> u64 {
    (fs::read_dir(folder).into_iter().flatten())
        .filter_map(|entry| Some(entry.ok()?.metadata().ok()?.blocks() * 512))
        .sum()
}

/// Writes a small file that is either whole or not there after a crash.
fn put(folder: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    let new = folder.join(format!("{name}.new"));
    let mut file = File::create(&new)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    fs::rename(&new, folder.join(name))?;
    sync_dir(folder)
}

/// Two removals of the same folder can meet, and each finds files gone that it just listed.
pub(super) fn remove_folder(folder: &Path) -> io::Result<()> {
    loop {
        match fs::remove_dir_all(folder) {
            Err(e) if e.kind() == io::ErrorKind::NotFound && folder.exists() => continue,
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => return Ok(()),
        }
    }
}
