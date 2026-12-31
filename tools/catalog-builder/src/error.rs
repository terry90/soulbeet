use std::path::{Path, PathBuf};

pub type Result<T> = std::result::Result<T, BuildError>;

#[derive(Debug, thiserror::Error)]
pub enum BuildError {
    #[error("{path}: {source}")]
    File {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("{table}, line {line}: {problem}")]
    Row {
        table: &'static str,
        line: u64,
        problem: String,
    },
    #[error("the export cannot be used: {0}")]
    Export(String),
    #[error("the snapshot is wrong: {0}")]
    Snapshot(String),
    #[error("nothing can be added to this catalog: {0}")]
    Base(String),
    #[error(
        "{} is not a signing key, which is 32 bytes in base64",
        crate::pack::SIGNING_KEY
    )]
    Key,
    #[error(transparent)]
    Manifest(#[from] soulbeet::local_catalog::manifest::ManifestError),
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
}

impl BuildError {
    pub fn file(path: &Path) -> impl FnOnce(std::io::Error) -> Self + '_ {
        |source| Self::File {
            path: path.to_path_buf(),
            source,
        }
    }
}
