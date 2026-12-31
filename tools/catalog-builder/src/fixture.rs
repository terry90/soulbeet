//! A handful of albums in the format of the export, for the tests of whoever reads a snapshot.

use std::fs;
use std::path::{Path, PathBuf};

use crate::error::{BuildError, Result};
use crate::{build, Base, Options, Unfinished};

pub const GENERATION: &str = "20261230-002619-1";
/// Of the additions.
pub const ADDITIONS_GENERATION: &str = "20270127-002619-1";
/// The highest number of an album in the full catalog.
pub const LAST_ALBUM: u32 = 10;

fn folder() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures")
}

/// Listener counts for some of what is in it.
pub fn listeners() -> PathBuf {
    folder().join("listeners.tsv")
}

pub fn options(out: &Path) -> Options {
    Options {
        export: folder(),
        out: out.to_path_buf(),
        generation: GENERATION.to_string(),
        listeners: None,
        remove_export: false,
        additions_to: None,
    }
}

/// Writes the snapshot of the fixture to `out`.
pub fn build_snapshot(out: &Path) -> Result<()> {
    build(&options(out)).map(|_| ())
}

/// Writes a later export to the new folder `out`: the fixture with a few more albums.
pub fn later_export(out: &Path) -> Result<()> {
    let tables = out.join("mbdump");
    fs::create_dir_all(&tables).map_err(BuildError::file(&tables))?;
    let read = |file: &Path| fs::read_to_string(file).map_err(BuildError::file(file));
    let write =
        |file: PathBuf, text: String| fs::write(&file, text).map_err(BuildError::file(&file));
    let more = folder().join("additions");
    let sequence = read(&folder().join("SCHEMA_SEQUENCE"))?;
    write(out.join("SCHEMA_SEQUENCE"), sequence)?;
    write(out.join("TIMESTAMP"), read(&more.join("TIMESTAMP"))?)?;
    let fixture = folder().join("mbdump");
    for table in fs::read_dir(&fixture).map_err(BuildError::file(&fixture))? {
        let table = table.map_err(BuildError::file(&fixture))?;
        let mut rows = read(&table.path())?;
        let added = more.join("mbdump").join(table.file_name());
        if added.exists() {
            rows += &read(&added)?;
        }
        write(tables.join(table.file_name()), rows)?;
    }
    Ok(())
}

/// For the additions of a later `export` to the snapshot of the fixture.
pub fn additions_options(export: &Path, out: &Path) -> Options {
    Options {
        export: export.to_path_buf(),
        generation: ADDITIONS_GENERATION.to_string(),
        additions_to: Some(Base {
            generation: GENERATION.parse().expect("it is a generation"),
            last_album: LAST_ALBUM,
        }),
        ..options(out)
    }
}

/// Writes additions to `out` that belong to the snapshot of `build_snapshot`.
pub fn build_additions(out: &Path) -> Result<()> {
    let export = Unfinished::new(out, ".export")?;
    later_export(&export.0)?;
    build(&additions_options(&export.0, out)).map(|_| ())
}
