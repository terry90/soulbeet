//! The files of the catalog:
//!
//! ```text
//! <dir>/snapshots/<generation>/{catalog.db, manifest.json, manifest.json.sig}
//! <dir>/additions/<generation>/{additions.db, manifest.json, manifest.json.sig}
//! <dir>/staging/{catalog.db or additions.db, manifest.json, manifest.json.sig, parts_done}
//! ```

use std::fs::{self, File};
use std::io::{self, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use chrono::NaiveDate;
use soulbeet::local_catalog::manifest::{
    Generation, Listed, Manifest, MANIFEST_FILE, SIGNATURE_SUFFIX,
};
use soulbeet::partial::sync_dir;

use super::download::Wanted;

const PARTS_DONE_FILE: &str = "parts_done";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Full,
    Additions,
}

impl Kind {
    pub(super) const ALL: [Self; 2] = [Self::Full, Self::Additions];

    pub(super) fn file(self) -> &'static str {
        match self {
            Self::Full => "catalog.db",
            Self::Additions => "additions.db",
        }
    }

    fn folder(self) -> &'static str {
        match self {
            Self::Full => "snapshots",
            Self::Additions => "additions",
        }
    }

    pub(super) fn listed_in(self, manifest: &Manifest) -> Option<Listed> {
        match self {
            Self::Full => Some(manifest.full()),
            Self::Additions => (manifest.additions.as_ref()).map(|additions| additions.listed()),
        }
    }
}

/// One file that is or was installed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Id {
    pub kind: Kind,
    pub generation: Generation,
}

/// What the manifest beside an installed file says about it.
pub(super) struct Entry {
    pub source_date: NaiveDate,
    pub file_bytes: u64,
    /// The full catalog of additions.
    pub base: Option<Generation>,
}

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

    fn folder_of(&self, kind: Kind) -> PathBuf {
        self.dir.join(kind.folder())
    }

    pub(super) fn folder(&self, id: Id) -> PathBuf {
        self.folder_of(id.kind).join(id.generation.to_string())
    }

    /// Whether the disk is the one that a catalog was put on.
    pub(super) fn is_there(&self) -> bool {
        self.folder_of(Kind::Full).is_dir()
    }

    fn staging(&self) -> PathBuf {
        self.dir.join("staging")
    }

    pub(super) fn staged_file(&self, kind: Kind) -> PathBuf {
        self.staging().join(kind.file())
    }

    /// The manifest of an interrupted installation and its signature.
    pub(super) fn staged(&self) -> Option<(Vec<u8>, String)> {
        let staging = self.staging();
        Some((
            fs::read(staging.join(MANIFEST_FILE)).ok()?,
            fs::read_to_string(staging.join(signature_file())).ok()?,
        ))
    }

    /// How many parts of exactly this file are staged and checked.
    pub(super) fn parts_done(&self, wanted: &Wanted) -> usize {
        let staged = (self.staged()).and_then(|(bytes, _)| Manifest::parse(&bytes).ok());
        // The rest of a manifest can change while the file stays the same.
        let staged = staged.and_then(|staged| wanted.kind.listed_in(&staged));
        if staged.as_ref() != Some(&wanted.listed) {
            return 0;
        }
        let done = (fs::read_to_string(self.staging().join(PARTS_DONE_FILE)).ok())
            .and_then(|done| done.parse().ok())
            .filter(|done| *done <= wanted.listed.parts.len())
            .unwrap_or(0);
        let there = fs::metadata(self.staged_file(wanted.kind)).map_or(0, |file| file.len());
        if there < raw_bytes(&wanted.listed, done) {
            0
        } else {
            done
        }
    }

    /// Makes room for `wanted` in the staging folder, and keeps the parts of it that are there.
    pub(super) fn stage(&self, wanted: &Wanted) -> io::Result<usize> {
        let done = self.parts_done(wanted);
        if done == 0 {
            self.discard_staged()?;
            let staging = self.staging();
            fs::create_dir_all(&staging)?;
            fs::create_dir_all(self.folder_of(wanted.kind))?;
            sync_dir(&self.dir)?;
            let signed = &wanted.signed;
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
        let [full, additions] = Kind::ALL.map(Kind::file);
        let ours = [full, additions, MANIFEST_FILE, &signature_file()];
        // One with none of these is somebody else's.
        if !ours.iter().any(|name| staging.join(name).exists()) {
            return Ok(());
        }
        remove_folder(&staging)
    }

    /// Moves the staged file to its place in one step.
    pub(super) fn promote(&self, id: Id) -> io::Result<()> {
        let (staging, folder) = (self.staging(), self.folder(id));
        sync_dir(&staging)?;
        fs::rename(&staging, &folder)?;
        sync_dir(&self.folder_of(id.kind))?;
        sync_dir(&self.dir)?;
        fs::remove_file(folder.join(PARTS_DONE_FILE))
    }

    /// What is known of an installed file that is whole.
    pub(super) fn installed(&self, id: Id) -> Result<Entry, String> {
        let folder = self.folder(id);
        let bytes = fs::read(folder.join(MANIFEST_FILE)).map_err(|e| e.to_string())?;
        let manifest = Manifest::parse(&bytes).map_err(|e| e.to_string())?;
        let file = fs::metadata(folder.join(id.kind.file())).map_err(|e| e.to_string())?;
        let listed = id.kind.listed_in(&manifest);
        let is_listed =
            |listed: &Listed| (listed.generation, listed.file_bytes) == (id.generation, file.len());
        if !listed.as_ref().is_some_and(is_listed) {
            return Err("the file is not the one its manifest lists".into());
        }
        let additions = manifest.additions.filter(|_| id.kind == Kind::Additions);
        Ok(Entry {
            source_date: (additions.as_ref()).map_or(manifest.source_date, |a| a.source_date),
            file_bytes: file.len(),
            base: additions.map(|additions| additions.base),
        })
    }

    /// Everything that is installed but `kept`.
    pub(super) fn others(&self, kept: &[Id]) -> Vec<Id> {
        let installed = |kind| {
            (fs::read_dir(self.folder_of(kind)).into_iter().flatten())
                .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse().ok())
                .map(move |generation| Id { kind, generation })
        };
        (Kind::ALL.into_iter().flat_map(installed))
            .filter(|id| !kept.contains(id))
            .collect()
    }

    pub(super) fn remove_others(&self, kept: &[Id]) -> io::Result<()> {
        (self.others(kept).into_iter()).try_for_each(|old| remove_folder(&self.folder(old)))
    }

    /// What must still be written for all of `wanted`, less what goes before it is written, which
    /// is everything but `stays`.
    pub(super) fn bytes_to_add(&self, wanted: &[Wanted], stays: &[Id]) -> i64 {
        let mut left = 0;
        let mut has_parts = false;
        for wanted in wanted {
            let done = self.parts_done(wanted);
            has_parts |= done > 0;
            left += wanted.listed.file_bytes - raw_bytes(&wanted.listed, done);
        }
        let mut goes: u64 = (self.others(stays).into_iter())
            .map(|old| folder_bytes(&self.folder(old)))
            .sum();
        if !has_parts {
            goes += folder_bytes(&self.staging());
        }
        left as i64 - goes as i64
    }
}

fn signature_file() -> String {
    format!("{MANIFEST_FILE}{SIGNATURE_SUFFIX}")
}

fn raw_bytes(listed: &Listed, parts: usize) -> u64 {
    (listed.parts[..parts].iter())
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
