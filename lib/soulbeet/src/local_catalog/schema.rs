//! What a catalog snapshot holds. `tools/catalog-builder` writes it, the reader opens it.
//!
//! Ids belong to one snapshot. A lower `artist`, `album` or `recording` id is a better known
//! one, so the first rows of a search or of a list are the best known.
//!
//! `track`, `medium` and `edition` share one numbering: a disc has the id of its first track
//! and an edition that of its first disc. Editions stand in the order of their albums, the main
//! one of an album first. So a lookup is a walk along one table:
//! - discs or tracks of an edition: `id BETWEEN edition.id AND edition.id + edition.tracks - 1`
//! - tracks of a disc: `id BETWEEN medium.id AND medium.id + medium.tracks - 1`
//! - editions of an album: `id BETWEEN album.main_edition AND album.last_edition`
//! - disc or edition of a track: the last with `id <= track.id`
//!
//! Additions are a second, small file of the same layout with the albums that are newer than all
//! in a full catalog, and whatever is on them. An id there is the place among everything of a
//! later export, so it compares with the ids of the full catalog, and the ids of `artist`, `album`
//! and `recording` have gaps. An artist or a recording can be in both files, under two ids.
//!
//! A row is found by its MBID with `substr(mbid, 1, 5) = substr(:mbid, 1, 5) AND mbid = :mbid`.

use shared::search_norm::TrackVariantKind;

/// The layout this version writes. Raise it with every change that a reader of the old one cannot
/// read, also one of `manifest::FORMAT`: each layout is published at its own address. The reader
/// has to go on reading the one before.
pub const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OtherLayout {
    TooNew,
    TooOld,
}

/// Whether this version reads catalogs of this layout.
pub fn reads(layout: u32) -> Result<(), OtherLayout> {
    readable_by(SCHEMA_VERSION, layout)
}

/// A Soulbeet reads its own layout and the one before.
fn readable_by(own: u32, layout: u32) -> Result<(), OtherLayout> {
    if layout > own {
        Err(OtherLayout::TooNew)
    } else if layout == 0 || layout + 1 < own {
        Err(OtherLayout::TooOld)
    } else {
        Ok(())
    }
}

/// Keys of `meta`. A full catalog has no kind.
pub const KIND: &str = "kind";
pub const KIND_ADDITIONS: &str = "additions";
/// The generation of the full catalog that additions belong to.
pub const BASE: &str = "base";
/// The highest number that the export of a full catalog gives a release group.
pub const LAST_ALBUM: &str = "last_album";

/// Various Artists, and the ones in brackets like "[unknown]" and "[traditional]".
pub fn stands_for_nobody(artist: &str) -> bool {
    artist == "Various Artists" || artist.starts_with('[') && artist.ends_with(']')
}

/// Recordings kept in `artist_recording` for one artist, the best known.
pub const RECORDINGS_PER_ARTIST: usize = 200;

/// `edition.status` of an official release.
pub const STATUS_OFFICIAL: i64 = 1;

pub const TABLES: &str = "
-- 'schema', 'generation', 'source_date', 'listeners' and the row counts. 'last_album' in a full
-- catalog, 'kind' and 'base' in additions.
CREATE TABLE meta(key TEXT PRIMARY KEY, value NOT NULL) WITHOUT ROWID;

-- Names of the numbers that MusicBrainz gives formats, types and the like. See CodeOf.
CREATE TABLE code(of INTEGER, id INTEGER, name TEXT NOT NULL, PRIMARY KEY(of, id)) WITHOUT ROWID;

-- note tells namesakes apart. kind is a CodeOf::ArtistKind.
CREATE TABLE artist(
  id INTEGER PRIMARY KEY, mbid BLOB NOT NULL, name TEXT NOT NULL, note TEXT, kind INTEGER);

-- key is search_text() of the name or of an alias.
CREATE TABLE artist_name(
  key TEXT, artist INTEGER, PRIMARY KEY(key, artist)) WITHOUT ROWID;

-- The credited artists in order, joined as name || join_phrase. name is NULL when it is the
-- artist's own. artist is NULL for the few credits that name nobody.
CREATE TABLE credit(
  id INTEGER, at INTEGER, artist INTEGER, name TEXT, join_phrase TEXT,
  PRIMARY KEY(id, at)) WITHOUT ROWID;

-- A release group. kind is a CodeOf::AlbumKind, kinds the bits of its secondary ones. date is
-- that of its first release. Its editions go from main_edition to last_edition.
CREATE TABLE album(
  id INTEGER PRIMARY KEY, mbid BLOB NOT NULL, title TEXT NOT NULL, credit INTEGER NOT NULL,
  kind INTEGER, kinds INTEGER NOT NULL, date INTEGER, main_edition INTEGER NOT NULL,
  last_edition INTEGER NOT NULL);

-- A release. title and credit are NULL when they are the album's. note is what tells it from
-- the other editions. discs and tracks count the ones that are here.
CREATE TABLE edition(
  id INTEGER PRIMARY KEY, mbid BLOB NOT NULL, album INTEGER NOT NULL, title TEXT, credit INTEGER,
  date INTEGER, country TEXT, barcode TEXT, status INTEGER, note TEXT, discs INTEGER NOT NULL,
  tracks INTEGER NOT NULL);

-- disc is the number MusicBrainz gives it: a video disc before it leaves a gap.
CREATE TABLE medium(
  id INTEGER PRIMARY KEY, disc INTEGER NOT NULL, format INTEGER, title TEXT,
  tracks INTEGER NOT NULL);

-- position is the number on the disc, 0 for a pregap. title, credit and length are NULL when
-- they are the recording's, length also when nobody knows it.
CREATE TABLE track(
  id INTEGER PRIMARY KEY, mbid BLOB NOT NULL, recording INTEGER NOT NULL,
  position INTEGER NOT NULL, title TEXT, credit INTEGER, length INTEGER);

-- length is in milliseconds. flags is a RecordingFlags. home is the track it is best shown
-- with, NULL for a recording on no release.
CREATE TABLE recording(
  id INTEGER PRIMARY KEY, mbid BLOB NOT NULL, title TEXT NOT NULL, credit INTEGER NOT NULL,
  length INTEGER, note TEXT, flags INTEGER NOT NULL, home INTEGER);

-- The tracks of a recording besides its home.
CREATE TABLE appearance(
  recording INTEGER, track INTEGER, PRIMARY KEY(recording, track)) WITHOUT ROWID;

CREATE TABLE artist_album(
  artist INTEGER, album INTEGER, PRIMARY KEY(artist, album)) WITHOUT ROWID;

-- The best known RECORDINGS_PER_ARTIST of each artist.
CREATE TABLE artist_recording(
  artist INTEGER, recording INTEGER, PRIMARY KEY(artist, recording)) WITHOUT ROWID;

CREATE TABLE isrc(recording INTEGER, code TEXT, PRIMARY KEY(recording, code)) WITHOUT ROWID;

-- What a Deezer number is linked to. kind is Artist, Edition or Recording.
CREATE TABLE deezer(
  kind INTEGER, number INTEGER, id INTEGER, PRIMARY KEY(kind, number, id)) WITHOUT ROWID;

-- MBIDs that were merged into another. kind is a Kind.
CREATE TABLE redirect(
  kind INTEGER, mbid BLOB, id INTEGER NOT NULL, PRIMARY KEY(kind, mbid)) WITHOUT ROWID;

-- For spelling. weight is the number of recordings with the word in their search text.
CREATE TABLE word(term TEXT PRIMARY KEY, weight INTEGER NOT NULL) WITHOUT ROWID;
";

/// Made once their tables are full.
pub const INDEXES: &str = "
CREATE INDEX artist_by_mbid ON artist(substr(mbid, 1, 5));
CREATE INDEX album_by_mbid ON album(substr(mbid, 1, 5));
CREATE INDEX edition_by_mbid ON edition(substr(mbid, 1, 5));
";

/// The searchable tables have an index of the words by their first letters, this many.
pub const INDEXED_START: usize = 3;

/// The searchable tables, their rowids the ids of `artist`, `album` and `recording`.
pub const SEARCHES: [&str; 3] = ["artist_fts", "album_fts", "recording_fts"];

/// The text is that of `search_text`, which alone decides what a word is. The tokenizer only
/// parts it at the spaces.
pub fn create_search(table: &str) -> String {
    format!(
        "CREATE VIRTUAL TABLE {table} USING fts5(text, content='', detail=none, columnsize=0, \
         prefix='{INDEXED_START}', tokenize=\"unicode61 remove_diacritics 0 categories 'L* M* N* P* S* Co'\")"
    )
}

/// `code.of`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i64)]
pub enum CodeOf {
    ArtistKind = 1,
    AlbumKind = 2,
    /// The id less one is the bit in `album.kinds`.
    SecondaryAlbumKind = 3,
    EditionStatus = 4,
    MediumFormat = 5,
}

/// `deezer.kind` and `redirect.kind`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i64)]
pub enum Kind {
    Artist = 1,
    Album = 2,
    Edition = 3,
    Recording = 4,
    Track = 5,
}

/// `recording.flags`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecordingFlags {
    pub variant: TrackVariantKind,
    pub is_on_several_editions: bool,
    pub is_on_official_edition: bool,
}

const VARIANTS: [TrackVariantKind; 7] = [
    TrackVariantKind::Studio,
    TrackVariantKind::Live,
    TrackVariantKind::Remix,
    TrackVariantKind::Acoustic,
    TrackVariantKind::Demo,
    TrackVariantKind::Instrumental,
    TrackVariantKind::Karaoke,
];

impl RecordingFlags {
    pub fn encode(self) -> i64 {
        let variant = VARIANTS.iter().position(|kind| *kind == self.variant);
        variant.unwrap_or(0) as i64
            | i64::from(self.is_on_several_editions) << 3
            | i64::from(self.is_on_official_edition) << 4
    }

    pub fn decode(flags: i64) -> Self {
        Self {
            variant: (VARIANTS.get((flags & 7) as usize).copied())
                .unwrap_or(TrackVariantKind::Studio),
            is_on_several_editions: flags & 1 << 3 != 0,
            is_on_official_edition: flags & 1 << 4 != 0,
        }
    }
}

/// 19940000 for 1994, 19941100 for November of it. None without a year.
pub fn encode_date(year: Option<u32>, month: Option<u32>, day: Option<u32>) -> Option<i64> {
    let year = year.filter(|year| (1..=9999).contains(year))?;
    let month = month.filter(|month| (1..=12).contains(month)).unwrap_or(0);
    let day = day
        .filter(|day| month > 0 && (1..=31).contains(day))
        .unwrap_or(0);
    Some(i64::from(year * 10_000 + month * 100 + day))
}

/// YYYY, YYYY-MM or YYYY-MM-DD.
pub fn decode_date(date: i64) -> String {
    let (year, month, day) = (date / 10_000, date / 100 % 100, date % 100);
    match (month, day) {
        (0, _) => format!("{year:04}"),
        (_, 0) => format!("{year:04}-{month:02}"),
        _ => format!("{year:04}-{month:02}-{day:02}"),
    }
}

/// The 16 bytes of an MBID in its hyphenated spelling.
pub type Mbid = [u8; 16];

pub fn encode_mbid(mbid: &str) -> Option<Mbid> {
    let hyphenated = mbid.len() == 36;
    let id = uuid::Uuid::try_parse(mbid).ok().filter(|_| hyphenated)?;
    Some(id.into_bytes())
}

pub fn decode_mbid(mbid: &[u8]) -> Option<String> {
    Some(uuid::Uuid::from_slice(mbid).ok()?.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_soulbeet_reads_its_own_layout_and_the_one_before() {
        use OtherLayout::{TooNew, TooOld};
        let read = |own, layouts: std::ops::Range<u32>| -> Vec<_> {
            layouts.map(|layout| readable_by(own, layout)).collect()
        };
        assert_eq!(read(1, 0..3), [Err(TooOld), Ok(()), Err(TooNew)]);
        assert_eq!(
            read(3, 0..5),
            [Err(TooOld), Err(TooOld), Ok(()), Ok(()), Err(TooNew)]
        );
    }

    #[test]
    fn a_date_keeps_what_is_known_of_it() {
        for (parts, text) in [
            ((Some(1994), Some(11), Some(1)), "1994-11-01"),
            ((Some(1994), Some(11), None), "1994-11"),
            ((Some(1994), None, None), "1994"),
            ((Some(1994), None, Some(5)), "1994"),
            ((Some(988), None, None), "0988"),
        ] {
            let date = encode_date(parts.0, parts.1, parts.2).unwrap();
            assert_eq!(decode_date(date), text);
        }
        assert_eq!(encode_date(None, Some(11), Some(1)), None);
    }

    #[test]
    fn dates_sort_with_the_vague_one_first() {
        let date = |month, day| encode_date(Some(1994), month, day);
        assert!(date(None, None) < date(Some(1), None));
        assert!(date(Some(1), None) < date(Some(1), Some(1)));
    }

    #[test]
    fn an_mbid_takes_sixteen_bytes_and_reads_back() {
        let mbid = "49cb7f86-ab04-4108-a527-3b73e2961584";
        let bytes = encode_mbid(mbid).unwrap();
        assert_eq!(decode_mbid(&bytes).as_deref(), Some(mbid));
        assert_eq!(encode_mbid(&mbid.to_uppercase()), Some(bytes));
        for wrong in ["", "12", "49cb7f86ab044108a5273b73e2961584"] {
            assert_eq!(encode_mbid(wrong), None, "{wrong:?}");
        }
        assert_eq!(decode_mbid(&bytes[..15]), None);
    }

    #[test]
    fn the_flags_of_a_recording_read_back() {
        for variant in VARIANTS {
            for (several, official) in [(false, true), (true, false)] {
                let flags = RecordingFlags {
                    variant,
                    is_on_several_editions: several,
                    is_on_official_edition: official,
                };
                assert_eq!(RecordingFlags::decode(flags.encode()), flags);
            }
        }
    }

    #[tokio::test]
    async fn the_server_reads_a_built_snapshot_that_nobody_may_change() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("catalog.sqlite");
        catalog_builder::fixture::build_snapshot(&file).unwrap();
        let options = sqlx::sqlite::SqliteConnectOptions::new()
            .filename(&file)
            .read_only(true)
            .immutable(true);
        let pool = sqlx::SqlitePool::connect_with(options).await.unwrap();

        let schema = sqlx::query_scalar::<_, u32>("SELECT value FROM meta WHERE key = 'schema'");
        assert_eq!(schema.fetch_one(&pool).await.unwrap(), SCHEMA_VERSION);
        let found = sqlx::query_as::<_, (String, i64)>(
            "SELECT title, flags FROM recording_fts f JOIN recording r ON r.id = f.rowid
              WHERE recording_fts MATCH '\"unplugged\"' ORDER BY f.rowid",
        );
        let (title, flags) = found.fetch_one(&pool).await.unwrap();
        assert_eq!(title, "Come as You Are");
        assert_eq!(RecordingFlags::decode(flags).variant, TrackVariantKind::Live);
        assert!(sqlx::query("DELETE FROM word").execute(&pool).await.is_err());
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);
    }
}
