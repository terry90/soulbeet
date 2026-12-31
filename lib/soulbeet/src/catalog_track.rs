//! Everything known of one track of one release, for whoever has to be sure which song it is.

use shared::catalog_key::CatalogKey;
use shared::metadata::{CatalogAlbum, CatalogArtist, CatalogTrack};
use shared::search_norm::TrackVariantKind;

/// One name of an artist credit, in the order of the credit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreditedArtist {
    pub mbid: String,
    /// The name of the artist.
    pub own_name: String,
    /// As credited, which can differ from it.
    pub name: String,
    /// The name of the artist, however this credit writes it.
    pub own_name: String,
    /// What follows the name, like " feat. ".
    pub join_phrase: String,
}

/// A track of an edition. None and empty stand for "not known", never for "does not apply".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackOccurrence {
    pub key: CatalogKey,
    pub recording_mbid: String,
    pub release_mbid: String,
    pub release_track_mbid: String,
    pub release_group_mbid: Option<String>,
    pub title: String,
    pub recording_title: String,
    /// What tells this recording from others of that title, like "single version".
    pub recording_note: Option<String>,
    pub credits: Vec<CreditedArtist>,
    pub release_title: String,
    pub release_credits: Vec<CreditedArtist>,
    /// Of the release group, like "Live" or "Compilation".
    pub release_types: Vec<String>,
    /// What tells this edition from the others.
    pub edition: Option<String>,
    /// YYYY, YYYY-MM or YYYY-MM-DD.
    pub date: Option<String>,
    pub country: Option<String>,
    pub format: Option<String>,
    /// As text, so that leading zeroes stay.
    pub barcode: Option<String>,
    pub disc: u32,
    pub disc_count: u32,
    pub position: u32,
    /// On its disc.
    pub track_count: u32,
    pub duration_ms: Option<u32>,
    pub isrcs: Vec<String>,
    pub variant: TrackVariantKind,
    pub is_explicit: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrackFound {
    One(Box<TrackOccurrence>),
    /// The recording is on several releases. At most `MAX_OCCURRENCES`, best known first.
    Several(Vec<TrackOccurrence>),
    /// The release is there without this track, or gone.
    Gone,
}

/// A release with all that is on it, by disc and position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WholeRelease {
    /// Like "Official".
    pub status: Option<String>,
    /// Of the first release of the album.
    pub first_date: Option<String>,
    pub discs: Vec<Disc>,
    pub tracks: Vec<TrackOccurrence>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Disc {
    pub number: u32,
    pub format: Option<String>,
    pub title: Option<String>,
}

pub const MAX_OCCURRENCES: usize = 40;

/// Whose catalog to open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArtistRef<'a> {
    Mbid(&'a str),
    /// The best known one of that name, with the others of it beside.
    Name(&'a str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditionsOf<'a> {
    /// A release or a release group.
    Mbid(&'a str),
    Named {
        artist: &'a str,
        title: &'a str,
    },
}

/// Late albums are looked up for artists with up to so many known ones. Thousands take so many
/// questions that nobody else gets a turn.
pub const LATE_ALBUMS_KNOWN: usize = 1800;

/// An album that MusicBrainz has beside those that were known.
#[derive(Debug, Clone, PartialEq)]
pub struct LateAlbum {
    pub album: CatalogAlbum,
    /// Its releases by MBID. One that is known tells that the album only got another MBID.
    pub releases: Vec<String>,
}

/// An id that Soulbeet kept from a catalog it no longer reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DeezerId {
    Album(u64),
    Artist(u64),
    Track(u64),
}

impl DeezerId {
    pub fn parse(id: &str) -> Option<Self> {
        let (kind, number) = id.strip_prefix("deezer:")?.split_once(':')?;
        let number = number.parse().ok().filter(|number| *number > 0)?;
        match kind {
            "album" => Some(Self::Album(number)),
            "artist" => Some(Self::Artist(number)),
            "track" => Some(Self::Track(number)),
            _ => None,
        }
    }
}

/// What MusicBrainz links to a `DeezerId`. More than one is a question, not an answer.
#[derive(Debug, Clone, PartialEq)]
pub enum LinkedToDeezer {
    Albums(Vec<CatalogAlbum>),
    Artists(Vec<CatalogArtist>),
    Tracks(Vec<CatalogTrack>),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kept_deezer_id_says_what_it_names() {
        assert_eq!(
            DeezerId::parse("deezer:album:1408080"),
            Some(DeezerId::Album(1408080))
        );
        assert_eq!(
            DeezerId::parse("deezer:artist:692"),
            Some(DeezerId::Artist(692))
        );
        assert_eq!(
            DeezerId::parse("deezer:track:3135553"),
            Some(DeezerId::Track(3135553))
        );
        for id in [
            "deezer:album:0",
            "deezer:album:-1",
            "deezer:playlist:1",
            "album:1",
            "",
        ] {
            assert_eq!(DeezerId::parse(id), None, "{id:?}");
        }
    }
}
