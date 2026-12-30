//! Names one row of the catalog so that it can be found again after a rebuild.

use std::fmt;
use std::str::FromStr;

const TRACK: &str = "mb:track:";
const RECORDING: &str = "mb:recording:";

/// Both kinds carry the release, which is how the row is looked up.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum CatalogKey {
    /// One appearance: this track of this release.
    Track { release: String, track: String },
    /// A recording found in several places, shown with one of them. Ambiguous until resolved.
    Recording { release: String, recording: String },
}

impl CatalogKey {
    pub fn track(release: &str, track: &str) -> Option<Self> {
        let (release, track) = (canonical_mbid(release)?, canonical_mbid(track)?);
        Some(Self::Track { release, track })
    }

    pub fn recording(release: &str, recording: &str) -> Option<Self> {
        let (release, recording) = (canonical_mbid(release)?, canonical_mbid(recording)?);
        Some(Self::Recording { release, recording })
    }

    pub fn release(&self) -> &str {
        match self {
            Self::Track { release, .. } | Self::Recording { release, .. } => release,
        }
    }

    pub fn is_exact(&self) -> bool {
        matches!(self, Self::Track { .. })
    }
}

impl fmt::Display for CatalogKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Track { release, track } => write!(f, "{TRACK}{release}:{track}"),
            Self::Recording { release, recording } => {
                write!(f, "{RECORDING}{release}:{recording}")
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotACatalogKey;

impl FromStr for CatalogKey {
    type Err = NotACatalogKey;

    fn from_str(key: &str) -> Result<Self, NotACatalogKey> {
        let read = |rest: &str, make: fn(&str, &str) -> Option<Self>| {
            let (release, of) = rest.split_once(':')?;
            make(release, of)
        };
        let found = match (key.strip_prefix(TRACK), key.strip_prefix(RECORDING)) {
            (Some(rest), _) => read(rest, Self::track),
            (_, Some(rest)) => read(rest, Self::recording),
            _ => None,
        };
        found.ok_or(NotACatalogKey)
    }
}

/// The lower case, hyphenated spelling, or None for anything that is not an MBID.
pub fn canonical_mbid(id: &str) -> Option<String> {
    let id = id.trim();
    let is_mbid = id.len() == 36
        && id.bytes().enumerate().all(|(at, byte)| match at {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        });
    is_mbid.then(|| id.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    const RELEASE: &str = "49cb7f86-ab04-4108-a527-3b73e2961584";
    const TRACK_ID: &str = "0b0e7d61-93f1-3a6f-8f3f-4d2f1c6f1a11";

    #[test]
    fn a_key_reads_back_as_written() {
        for key in [
            CatalogKey::track(RELEASE, TRACK_ID).unwrap(),
            CatalogKey::recording(RELEASE, TRACK_ID).unwrap(),
        ] {
            assert_eq!(key.to_string().parse(), Ok(key.clone()));
            assert_eq!(key.release(), RELEASE);
        }
        assert!(CatalogKey::track(RELEASE, TRACK_ID).unwrap().is_exact());
        assert!(!CatalogKey::recording(RELEASE, TRACK_ID).unwrap().is_exact());
    }

    #[test]
    fn the_spelling_of_an_mbid_makes_no_other_key() {
        let loud = CatalogKey::track(&RELEASE.to_uppercase(), TRACK_ID);
        assert_eq!(loud, CatalogKey::track(RELEASE, TRACK_ID));
    }

    #[test]
    fn row_numbers_and_other_catalogs_are_no_keys() {
        for key in [
            "",
            "12",
            "mb:track:12",
            "mb:track:12:13",
            "deezer:track:3135553",
            TRACK_ID,
            &format!("mb:track:{RELEASE}"),
            &format!("mb:track:{RELEASE}:{TRACK_ID}:1"),
            &format!("mb:release:{RELEASE}:{TRACK_ID}"),
        ] {
            assert_eq!(key.parse::<CatalogKey>(), Err(NotACatalogKey), "{key:?}");
        }
    }
}
