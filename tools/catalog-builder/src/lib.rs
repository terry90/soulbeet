//! Builds the local music catalog, a read-only SQLite file, from a MusicBrainz core export.
//! `soulbeet::local_catalog::schema` says what is in it.
//!
//! The same export, listener counts and generation give the same bytes.

mod check;
mod compact;
mod copy;
mod deezer;
mod error;
mod export;
pub mod fixture;
mod listeners;
pub mod pack;
mod plan;
mod prominence;
mod report;
mod tables;
#[cfg(test)]
mod tests;
mod words;
mod write;

use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::types::Value;
use rusqlite::Connection;
use serde::Deserialize;
use soulbeet::local_catalog::manifest::{Generation, Manifest};
use soulbeet::local_catalog::schema::{BASE, KIND, KIND_ADDITIONS, LAST_ALBUM, SCHEMA_VERSION};

use check::{Disc, Expected};
use export::Export;
use listeners::Listeners;
use plan::Plan;

pub use error::{BuildError, Result};
pub use report::report;

pub struct Options {
    /// The folder that `mbdump.tar.bz2` unpacks to, with `mbdump/` and `SCHEMA_SEQUENCE` in it.
    pub export: PathBuf,
    pub out: PathBuf,
    /// Names the snapshot: the export, a hyphen and a number that rises with each build of it.
    pub generation: String,
    pub listeners: Option<PathBuf>,
    /// Deletes the tables of the export once they are read, to make room for the snapshot.
    pub remove_export: bool,
    /// Writes only the albums that this full catalog cannot know.
    pub additions_to: Option<Base>,
}

/// The full catalog that additions belong to.
#[derive(Debug, Clone, Deserialize)]
pub struct Base {
    pub generation: Generation,
    /// The highest number that its export gave an album.
    pub last_album: u32,
}

impl Base {
    /// From the manifest of the catalog.
    pub fn read(manifest: &Path) -> Result<Self> {
        let bytes = fs::read(manifest).map_err(BuildError::file(manifest))?;
        Manifest::parse(&bytes)?;
        serde_json::from_slice(&bytes).map_err(|e| BuildError::Base(e.to_string()))
    }
}

#[derive(Debug)]
pub struct Built {
    /// Why the listener counts are missing although there was a file to read.
    pub listeners_problem: Option<String>,
}

/// The rows of `meta`.
type Meta = Vec<(String, Value)>;

fn remove(path: &Path) -> std::io::Result<()> {
    match path.is_dir() {
        true => fs::remove_dir_all(path),
        false => fs::remove_file(path),
    }
}

/// A file or a folder that is gone when the build stops before it is moved to its place.
struct Unfinished(PathBuf);

impl Unfinished {
    fn new(out: &Path, suffix: &str) -> Result<Self> {
        let mut name = out.as_os_str().to_owned();
        name.push(suffix);
        let path = PathBuf::from(name);
        match remove(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(BuildError::file(&path)(e)),
            _ => Ok(Self(path)),
        }
    }
}

impl Drop for Unfinished {
    fn drop(&mut self) {
        let _ = remove(&self.0);
    }
}

/// Writes the snapshot to `options.out` once it has passed every check.
pub fn build(options: &Options) -> Result<Built> {
    let (listeners, listeners_problem) = match options.listeners.as_deref().map(Listeners::read) {
        None => (Listeners::default(), None),
        Some(Ok(listeners)) => (listeners, None),
        Some(Err(problem)) => (Listeners::default(), Some(problem)),
    };
    tracing::info!("reading the export");
    let export = Export::read(&options.export)?;
    if options.remove_export {
        let tables = options.export.join("mbdump");
        fs::remove_dir_all(&tables).map_err(BuildError::file(&tables))?;
    }
    tracing::info!("sorting by prominence");
    let base = options.additions_to.as_ref();
    let last_album = base.map(|base| base.last_album);
    let plan = plan::plan(&export, &listeners, last_album)?;
    if let Some(last) = last_album.filter(|_| plan.albums.rows.is_empty()) {
        let problem = format!("the export has no album after number {last}");
        return Err(BuildError::Base(problem));
    }
    let meta = meta(options, &export, &plan, listeners.len());
    let expected = expected(&export, &plan, base.is_some());
    drop(listeners);

    let draft = Unfinished::new(&options.out, ".draft")?;
    write::write(&draft.0, &export, &plan, &meta)?;
    drop((export, plan));

    tracing::info!("packing");
    let packed = Unfinished::new(&options.out, ".unchecked")?;
    let db = Connection::open(&draft.0)?;
    db.execute("VACUUM INTO ?1", [packed.0.to_string_lossy()])?;
    drop(db);
    drop(draft);

    tracing::info!("checking");
    let db = Connection::open(&packed.0)?;
    check::check(&db, &expected)?;
    drop(db);
    fs::rename(&packed.0, &options.out).map_err(BuildError::file(&options.out))?;
    Ok(Built { listeners_problem })
}

fn meta(options: &Options, export: &Export, plan: &Plan, listeners: usize) -> Meta {
    let count = |rows: usize| Value::from(rows as i64);
    let mut meta = vec![
        ("schema".to_string(), SCHEMA_VERSION.into()),
        ("generation".to_string(), options.generation.clone().into()),
        ("source_date".to_string(), export.source_date.clone().into()),
    ];
    let mut add = |key: &str, value: Value| meta.push((key.to_string(), value));
    match &options.additions_to {
        Some(base) => {
            add(KIND, KIND_ADDITIONS.to_string().into());
            add(BASE, base.generation.to_string().into());
        }
        None => {
            let last = export.albums.numbers.iter().max();
            add(LAST_ALBUM, count(last.map_or(0, |last| *last as usize)));
        }
    }
    if listeners > 0 {
        meta.push(("listeners".to_string(), count(listeners)));
    }
    for tally in &plan.tallies {
        let table = tally.table;
        meta.push((format!("read.{table}"), count(tally.read)));
        for (reason, rows) in &tally.skipped {
            meta.push((format!("skipped.{table}.{reason}"), count(*rows)));
        }
        meta.push((format!("rows.{table}"), count(tally.kept())));
    }
    meta
}

/// Counted from the export alone, so that a mistake of the plan shows.
fn expected(export: &Export, plan: &Plan, has_holes: bool) -> Expected {
    let none = Disc {
        first_position: u16::MAX,
        tracks: 0,
    };
    let mut discs = vec![none; export.media.editions.len()];
    let tracks = &export.tracks;
    for (track, medium) in tracks.media.iter().enumerate() {
        if !export.recordings.is_video[tracks.recordings[track] as usize] {
            let disc = &mut discs[*medium as usize];
            disc.first_position = disc.first_position.min(tracks.positions[track]);
            disc.tracks += 1;
        }
    }
    let written = plan.editions.iter().flat_map(|edition| &edition.discs);
    Expected {
        rows: (plan.tallies.iter())
            .map(|tally| (tally.table, tally.kept()))
            .collect(),
        discs: written.map(|(medium, _)| discs[*medium as usize]).collect(),
        has_holes,
    }
}
