//! A handful of albums in the format of the export, for the tests of whoever reads a snapshot.

use std::path::{Path, PathBuf};

use crate::error::Result;
use crate::{build, Options};

pub const GENERATION: &str = "20261230-002619-1";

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
    }
}

/// Writes the snapshot of the fixture to `out`.
pub fn build_snapshot(out: &Path) -> Result<()> {
    build(&options(out)).map(|_| ())
}
