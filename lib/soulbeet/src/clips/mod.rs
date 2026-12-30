//! Half a minute of a song that is not in the library, found at another service by its facts.

pub mod itunes;
mod lookup;
mod matching;
#[cfg(test)]
mod tests;

pub use itunes::Itunes;
pub use lookup::{lookups, ClipLookup};
pub use matching::{clip_of, FoundClip, NoClip};

use shared::clips::{ClipAddress, ClipRegion};

/// How long every clip of Apple is.
pub const CLIP_SECS: u32 = 30;

/// A song or a video that a `ClipSource` sells.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipRow {
    pub id: u64,
    /// The edition that has it.
    pub release: u64,
    pub is_video: bool,
    /// None: a region that is not known.
    pub region: Option<ClipRegion>,
    pub artist: String,
    pub title: String,
    pub album: String,
    /// Said when it is not `artist`.
    pub album_artist: Option<String>,
    pub disc: u32,
    pub disc_count: u32,
    pub position: u32,
    /// On its disc.
    pub track_count: u32,
    /// Often that of the first edition.
    pub year: Option<String>,
    pub duration_ms: Option<u32>,
    pub words: Wording,
    pub album_words: Wording,
    pub address: Option<ClipAddress>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wording {
    Explicit,
    /// The cleaned twin of an explicit one.
    Clean,
    /// There was nothing to clean.
    Plain,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ClipError {
    #[error("the service asked to wait")]
    Refused,
    #[error("the service did not answer")]
    Unavailable,
}
