//! Reads rows of a snapshot and gives them the shape the rest of Soulbeet knows.

use std::collections::HashMap;

use itertools::Itertools;
use serde::Serialize;
use shared::catalog_key::CatalogKey;
use shared::metadata::{
    format_duration_secs, CatalogAlbum, CatalogArtist, CatalogProvider, CatalogTrack, Track,
};
use shared::search_norm::search_text;
use sqlx::{FromRow, SqliteConnection};

use super::files::Id;
use super::rank::{Album, Name, Song};
use super::schema::{
    decode_date, decode_mbid, encode_mbid, stands_for_nobody, CodeOf, Kind, Mbid, RecordingFlags,
    STATUS_OFFICIAL,
};
use crate::catalog_track::CreditedArtist;
use crate::release_rules::{format_summary, PrimaryType};

/// For `json_each`, which takes a list of any length as one value.
pub fn json_list(values: &(impl Serialize + ?Sized)) -> String {
    serde_json::to_string(values).expect("numbers and words are plain JSON")
}

pub fn mbid_text(mbid: &[u8]) -> String {
    decode_mbid(mbid).unwrap_or_default()
}

/// All zeroes for one that is none, which the builder lets in no file.
fn mbid_of(bytes: &[u8]) -> Mbid {
    bytes.try_into().unwrap_or_default()
}

/// Artists of one name that are told apart. Some names have hundreds.
const NAMESAKES: i64 = 200;

/// The rows of `code`.
pub struct Codes(HashMap<(i64, i64), String>);

impl Codes {
    pub async fn load(db: &mut SqliteConnection) -> sqlx::Result<Self> {
        let rows = sqlx::query_as::<_, (i64, i64, String)>("SELECT of, id, name FROM code");
        let rows = rows.fetch_all(db).await?.into_iter();
        Ok(Self(rows.map(|(of, id, name)| ((of, id), name)).collect()))
    }

    /// With the kinds and formats that only a later file knows.
    pub fn extend(&mut self, later: Self) {
        self.0.extend(later.0);
    }

    fn name(&self, of: CodeOf, id: i64) -> Option<&str> {
        self.0.get(&(of as i64, id)).map(String::as_str)
    }

    pub fn format(&self, id: i64) -> Option<&str> {
        self.name(CodeOf::MediumFormat, id)
    }

    /// The names of the bits of `album.kinds`.
    pub fn secondary(&self, kinds: i64) -> Vec<String> {
        let set = (0..63).filter(|bit| kinds & 1 << bit != 0);
        set.filter_map(|bit| self.name(CodeOf::SecondaryAlbumKind, bit + 1))
            .map(str::to_string)
            .collect()
    }

    pub fn primary(&self, kind: Option<i64>) -> Option<&str> {
        self.name(CodeOf::AlbumKind, kind?)
    }

    pub fn release_types(&self, kind: Option<i64>, kinds: i64) -> Vec<String> {
        let primary = self.primary(kind).map(str::to_string);
        primary.into_iter().chain(self.secondary(kinds)).collect()
    }
}

pub fn primary_type(name: Option<&str>) -> PrimaryType {
    match name {
        Some("Album") => PrimaryType::Album,
        Some("Single" | "EP") => PrimaryType::SingleOrEp,
        _ => PrimaryType::Other,
    }
}

#[derive(FromRow)]
struct CreditRow {
    id: i64,
    artist: Option<i64>,
    mbid: Option<Vec<u8>>,
    own: Option<String>,
    credited: Option<String>,
    join_phrase: Option<String>,
}

impl CreditRow {
    fn name(&self) -> &str {
        let credited = self.credited.as_deref().or(self.own.as_deref());
        credited.unwrap_or_default()
    }
}

/// The name or alias by which an artist was typed.
pub type TypedNames = HashMap<i64, String>;

/// The artists with one of `names`, the best known of them when there are many.
pub async fn typed_names(db: &mut SqliteConnection, names: &[String]) -> sqlx::Result<TypedNames> {
    let sql = "SELECT n.artist, n.key FROM json_each(?) j CROSS JOIN artist_name n
                   ON n.key = j.value ORDER BY n.artist LIMIT ?";
    let rows = sqlx::query_as::<_, (i64, String)>(sql).bind(json_list(names));
    let rows = rows.bind(NAMESAKES).fetch_all(db).await?.into_iter();
    // The longest that was typed.
    Ok(rows.sorted_by_key(|(_, name)| name.len()).collect())
}

/// The credits of some rows by their ids.
pub struct Credits(HashMap<i64, Vec<CreditRow>>);

impl Credits {
    pub async fn load(
        db: &mut SqliteConnection,
        ids: impl Iterator<Item = i64>,
    ) -> sqlx::Result<Self> {
        let ids: Vec<i64> = ids.unique().collect();
        let sql = "SELECT c.id, c.artist, a.mbid, a.name AS own, c.name AS credited, c.join_phrase
                     FROM json_each(?) j CROSS JOIN credit c ON c.id = j.value
                     LEFT JOIN artist a ON a.id = c.artist ORDER BY c.id, c.at";
        let rows = sqlx::query_as::<_, CreditRow>(sql).bind(json_list(&ids));
        let rows = rows.fetch_all(db).await?.into_iter();
        Ok(Self(rows.into_group_map_by(|row| row.id)))
    }

    fn of(&self, id: i64) -> &[CreditRow] {
        self.0.get(&id).map(Vec::as_slice).unwrap_or_default()
    }

    /// As it is printed, like "Daft Punk feat. Romanthony".
    pub fn text(&self, id: i64) -> String {
        let parts = self.of(id).iter();
        parts
            .flat_map(|row| [row.name(), row.join_phrase.as_deref().unwrap_or_default()])
            .collect()
    }

    /// The MBID of the artist who is named first.
    pub fn first_artist(&self, id: i64) -> Option<String> {
        self.of(id).first()?.mbid.as_deref().and_then(decode_mbid)
    }

    pub fn artists(&self, id: i64) -> Vec<CreditedArtist> {
        let rows = self.of(id).iter();
        rows.map(|row| CreditedArtist {
            mbid: row.mbid.as_deref().map(mbid_text).unwrap_or_default(),
            own_name: row.own.as_deref().unwrap_or(row.name()).to_string(),
            name: row.name().to_string(),
            own_name: row.own.clone().unwrap_or_default(),
            join_phrase: row.join_phrase.clone().unwrap_or_default(),
        })
        .collect()
    }

    fn names(&self, id: i64, typed: &TypedNames) -> Vec<Name> {
        let rows = self.of(id).iter();
        rows.map(|row| {
            let own = search_text(row.own.as_deref().unwrap_or_default());
            let alias = row.artist.and_then(|artist| typed.get(&artist));
            let forms = [Some(own), Some(search_text(row.name())), alias.cloned()];
            Name(forms.into_iter().flatten().unique().collect())
        })
        .collect()
    }

    fn first_mbid(&self, id: i64) -> Option<Mbid> {
        self.of(id).first()?.mbid.as_deref().map(mbid_of)
    }
}

/// The `most` best known rows of `table` after the id `after` for an FTS5 expression.
pub async fn matches(
    db: &mut SqliteConnection,
    table: &str,
    expression: &str,
    after: i64,
    most: usize,
) -> sqlx::Result<Vec<i64>> {
    let sql = format!(
        "SELECT rowid FROM {table}_fts WHERE {table}_fts MATCH ? AND rowid > ?
          ORDER BY rowid LIMIT ?"
    );
    let ids = sqlx::query_scalar(&sql).bind(expression).bind(after);
    ids.bind(most as i64).fetch_all(db).await
}

/// The ids and titles of those rows whose title has at most `longest` letters.
pub async fn titles(
    db: &mut SqliteConnection,
    table: &str,
    ids: &[i64],
    longest: usize,
) -> sqlx::Result<Vec<(i64, String)>> {
    let sql = format!(
        "SELECT r.id, r.title FROM json_each(?) j CROSS JOIN {table} r ON r.id = j.value
          WHERE length(r.title) <= ?"
    );
    let rows = sqlx::query_as(&sql).bind(json_list(ids));
    rows.bind(longest as i64).fetch_all(db).await
}

/// The recordings `ids` as they are ranked, their albums still unread.
pub async fn songs(
    db: &mut SqliteConnection,
    file: usize,
    typed: &TypedNames,
    ids: &[i64],
) -> sqlx::Result<Vec<Song>> {
    #[derive(FromRow)]
    struct Row {
        id: i64,
        mbid: Vec<u8>,
        title: String,
        note: Option<String>,
        flags: i64,
        credit: i64,
        home: Option<i64>,
    }
    let sql = "SELECT r.id, r.mbid, r.title, r.note, r.flags, r.credit, r.home
                 FROM json_each(?) j CROSS JOIN recording r ON r.id = j.value";
    let rows = sqlx::query_as::<_, Row>(sql).bind(json_list(ids));
    let rows = rows.fetch_all(&mut *db).await?;
    let credits = Credits::load(db, rows.iter().map(|row| row.credit)).await?;
    let song = |row: Row| {
        let flags = RecordingFlags::decode(row.flags);
        Song {
            id: Id { row: row.id, file },
            mbid: mbid_of(&row.mbid),
            place: row.id,
            artist: credits.first_mbid(row.credit),
            names: credits.names(row.credit, typed),
            credit: credits.text(row.credit),
            title: row.title,
            note: row.note,
            variant: flags.variant,
            // One on no release at all is nobody's bootleg.
            is_official: flags.is_on_official_edition || row.home.is_none(),
            home: row.home,
            album: None,
            edition: None,
        }
    };
    Ok(rows.into_iter().map(song).collect())
}

/// Each of `tracks` that is on an album, with the title of that and the one of the edition.
pub async fn titles_of_tracks(
    db: &mut SqliteConnection,
    tracks: &[i64],
) -> sqlx::Result<Vec<(i64, String, Option<String>)>> {
    let sql = "SELECT j.value, a.title, e.title FROM json_each(?) j CROSS JOIN edition e
                   ON e.id = (SELECT max(id) FROM edition WHERE id <= j.value)
                 JOIN album a ON a.id = e.album";
    let rows = sqlx::query_as(sql).bind(json_list(tracks));
    rows.fetch_all(db).await
}

/// The albums `ids` as they are ranked, without whether they are official.
pub async fn albums(
    db: &mut SqliteConnection,
    file: usize,
    codes: &Codes,
    typed: &TypedNames,
    ids: &[i64],
) -> sqlx::Result<Vec<Album>> {
    #[derive(FromRow)]
    struct Row {
        id: i64,
        mbid: Vec<u8>,
        title: String,
        credit: i64,
        kind: Option<i64>,
        kinds: i64,
        main_edition: i64,
    }
    let sql = "SELECT a.id, a.mbid, a.title, a.credit, a.kind, a.kinds, a.main_edition
                 FROM json_each(?) j CROSS JOIN album a ON a.id = j.value";
    let rows = sqlx::query_as::<_, Row>(sql).bind(json_list(ids));
    let rows = rows.fetch_all(&mut *db).await?;
    let credits = Credits::load(db, rows.iter().map(|row| row.credit)).await?;
    let id = |row| Id { row, file };
    let album = |row: Row| Album {
        id: id(row.id),
        mbid: mbid_of(&row.mbid),
        names: credits.names(row.credit, typed),
        credit: credits.text(row.credit),
        title: row.title,
        primary: primary_type(codes.primary(row.kind)),
        kinds: codes.secondary(row.kinds),
        main_edition: id(row.main_edition),
        is_official: None,
    };
    Ok(rows.into_iter().map(album).collect())
}

/// Those of the editions `ids` that are no bootleg.
pub async fn official(db: &mut SqliteConnection, ids: &[i64]) -> sqlx::Result<Vec<i64>> {
    let sql = "SELECT e.id FROM json_each(?) j CROSS JOIN edition e ON e.id = j.value
                WHERE ifnull(e.status, ?2) = ?2";
    let official = sqlx::query_scalar(sql).bind(json_list(ids));
    official.bind(STATUS_OFFICIAL).fetch_all(db).await
}

/// The artists in the credit of a row of `table`, without those who stand for nobody.
pub async fn artists_of(
    db: &mut SqliteConnection,
    table: &str,
    row: i64,
) -> sqlx::Result<Vec<i64>> {
    let sql = format!(
        "SELECT a.id, a.name FROM {table} r JOIN credit c ON c.id = r.credit
           JOIN artist a ON a.id = c.artist WHERE r.id = ? ORDER BY c.at"
    );
    let artists = sqlx::query_as::<_, (i64, String)>(&sql).bind(row);
    let artists = artists.fetch_all(db).await?.into_iter();
    let artists = artists.filter(|(_, name)| !stands_for_nobody(name));
    Ok(artists.map(|(id, _)| id).collect())
}

/// Each edition in `ids` with its formats, like "2xCD".
pub async fn formats(
    db: &mut SqliteConnection,
    codes: &Codes,
    ids: &[i64],
) -> sqlx::Result<HashMap<i64, String>> {
    let sql = "SELECT e.id, m.format FROM json_each(?) j CROSS JOIN edition e ON e.id = j.value
                 CROSS JOIN medium m ON m.id BETWEEN e.id AND e.id + e.tracks - 1
                WHERE m.format IS NOT NULL ORDER BY e.id, m.id";
    let rows = sqlx::query_as::<_, (i64, i64)>(sql).bind(json_list(ids));
    let of_edition = rows.fetch_all(db).await?.into_iter().into_group_map();
    let summaries = of_edition.into_iter().filter_map(|(edition, formats)| {
        let names = formats.iter().filter_map(|format| codes.format(*format));
        Some((edition, format_summary(names)?))
    });
    Ok(summaries.collect())
}

/// The rows of recordings, each on the track it is shown with, in the order of `places`.
pub async fn tracks(
    db: &mut SqliteConnection,
    places: &[(i64, Option<i64>)],
) -> sqlx::Result<Vec<CatalogTrack>> {
    #[derive(FromRow)]
    struct Row {
        mbid: Vec<u8>,
        title: String,
        credit: i64,
        flags: i64,
        length: Option<i64>,
        track_mbid: Option<Vec<u8>>,
        position: Option<i64>,
        disc: Option<i64>,
        release: Option<Vec<u8>>,
        release_title: Option<String>,
        date: Option<i64>,
        release_group: Option<Vec<u8>>,
        is_elsewhere: bool,
    }
    let sql = "SELECT r.mbid, r.title, r.credit, r.flags, ifnull(r.length, t.length) AS length,
                      t.mbid AS track_mbid, t.position, m.disc, e.mbid AS release,
                      ifnull(e.title, a.title) AS release_title, e.date, a.mbid AS release_group,
                      EXISTS (SELECT 1 FROM appearance WHERE recording = r.id) AS is_elsewhere
                 FROM json_each(?) j CROSS JOIN recording r ON r.id = j.value ->> 0
                 LEFT JOIN track t ON t.id = j.value ->> 1
                 LEFT JOIN medium m ON m.id = (SELECT max(id) FROM medium WHERE id <= t.id)
                 LEFT JOIN edition e ON e.id = (SELECT max(id) FROM edition WHERE id <= t.id)
                 LEFT JOIN album a ON a.id = e.album ORDER BY j.key";
    let rows = sqlx::query_as::<_, Row>(sql).bind(json_list(places));
    let rows = rows.fetch_all(&mut *db).await?;
    let credits = Credits::load(db, rows.iter().map(|row| row.credit)).await?;
    let track = |row: Row| {
        let mbid = mbid_text(&row.mbid);
        let flags = RecordingFlags::decode(row.flags);
        let release = row.release.as_deref().and_then(decode_mbid);
        let key = release.as_deref().and_then(|release| {
            // Additions only have the new albums of an older song.
            if row.is_elsewhere || flags.is_on_several_editions {
                return CatalogKey::recording(release, &mbid);
            }
            CatalogKey::track(release, &decode_mbid(row.track_mbid.as_deref()?)?)
        });
        let track = Track {
            id: mbid.clone(),
            title: row.title,
            artist: credits.text(row.credit),
            album_id: release.clone(),
            album_title: row.release_title,
            release_date: row.date.map(decode_date),
            duration: duration(row.length),
            mbid: Some(mbid),
            release_mbid: release,
            key: key.map(|key| key.to_string()),
            disc: row.disc.map(|disc| disc as u32),
            position: row.position.map(|position| position as u32),
        };
        let label = flags.variant.label();
        CatalogTrack {
            artist_id: credits.first_artist(row.credit),
            release_group_mbid: row.release_group.as_deref().and_then(decode_mbid),
            ..CatalogTrack::from_mb_track(track, label.map(str::to_string))
        }
    };
    Ok(rows.into_iter().map(track).collect())
}

pub fn duration(ms: Option<i64>) -> Option<String> {
    format_duration_secs(u32::try_from(ms? / 1000).ok()?)
}

/// The editions `ids` as album rows, in that order.
pub async fn editions(
    db: &mut SqliteConnection,
    codes: &Codes,
    ids: &[i64],
) -> sqlx::Result<Vec<CatalogAlbum>> {
    #[derive(FromRow)]
    struct Row {
        id: i64,
        mbid: Vec<u8>,
        title: String,
        credit: i64,
        date: Option<i64>,
        country: Option<String>,
        note: Option<String>,
        tracks: i64,
        release_group: Vec<u8>,
        kind: Option<i64>,
        kinds: i64,
        first_date: Option<i64>,
    }
    let sql = "SELECT e.id, e.mbid, ifnull(e.title, a.title) AS title,
                      ifnull(e.credit, a.credit) AS credit, e.date, e.country, e.note, e.tracks,
                      a.mbid AS release_group, a.kind, a.kinds, a.date AS first_date
                 FROM json_each(?) j CROSS JOIN edition e ON e.id = j.value
                 JOIN album a ON a.id = e.album ORDER BY j.key";
    let rows = sqlx::query_as::<_, Row>(sql).bind(json_list(ids));
    let rows = rows.fetch_all(&mut *db).await?;
    let credits = Credits::load(db, rows.iter().map(|row| row.credit)).await?;
    let mut formats = formats(db, codes, ids).await?;
    let album = |row: Row| {
        let mbid = mbid_text(&row.mbid);
        let types = codes.release_types(row.kind, row.kinds);
        CatalogAlbum {
            id: mbid.clone(),
            title: row.title,
            artist: credits.text(row.credit),
            artist_id: credits.first_artist(row.credit),
            release_date: row.date.map(decode_date),
            first_release_date: row.first_date.map(decode_date),
            cover_url: Some(format!(
                "https://coverartarchive.org/release/{mbid}/front-250"
            )),
            mbid: Some(mbid),
            release_types: (!types.is_empty()).then_some(types),
            track_count: Some(row.tracks as u32),
            provider: CatalogProvider::Musicbrainz,
            release_group_mbid: decode_mbid(&row.release_group),
            country: row.country,
            format: formats.remove(&row.id),
            edition: row.note,
        }
    };
    Ok(rows.into_iter().map(album).collect())
}

/// The MBIDs and own names of the artists `ids`.
pub async fn artist_names(
    db: &mut SqliteConnection,
    ids: &[i64],
) -> sqlx::Result<Vec<(i64, Mbid, String)>> {
    let sql = "SELECT a.id, a.mbid, a.name FROM json_each(?) j
                 CROSS JOIN artist a ON a.id = j.value";
    let rows = sqlx::query_as::<_, (i64, Vec<u8>, String)>(sql).bind(json_list(ids));
    let rows = rows.fetch_all(db).await?.into_iter();
    Ok(rows
        .map(|(id, mbid, name)| (id, mbid_of(&mbid), name))
        .collect())
}

/// The `most` best known recordings of `artist`.
pub async fn recordings_of(
    db: &mut SqliteConnection,
    artist: i64,
    most: usize,
) -> sqlx::Result<Vec<i64>> {
    let sql = "SELECT recording FROM artist_recording WHERE artist = ? ORDER BY recording LIMIT ?";
    let ids = sqlx::query_scalar(sql).bind(artist).bind(most as i64);
    ids.fetch_all(db).await
}

/// Each of `artists` who is here and has a song, with the best known one.
pub async fn best_known_songs(
    db: &mut SqliteConnection,
    artists: &[Mbid],
) -> sqlx::Result<Vec<(Mbid, i64)>> {
    let sql = "SELECT a.mbid, (SELECT min(recording) FROM artist_recording WHERE artist = a.id)
                 FROM json_each(?) j
                 CROSS JOIN artist a ON substr(a.mbid, 1, 5) = substr(unhex(j.value, '-'), 1, 5)
                                    AND a.mbid = unhex(j.value, '-')";
    let artists: Vec<String> = artists.iter().map(|mbid| mbid_text(mbid)).collect();
    let rows = sqlx::query_as::<_, (Vec<u8>, Option<i64>)>(sql).bind(json_list(&artists));
    let rows = rows.fetch_all(db).await?.into_iter();
    Ok(rows
        .filter_map(|(mbid, song)| Some((mbid_of(&mbid), song?)))
        .collect())
}

/// An album as the page of its artist sorts it.
#[derive(Debug)]
pub struct AlbumOfArtist {
    pub id: Id,
    pub title: String,
    pub kind: Option<i64>,
    pub kinds: i64,
    pub date: Option<i64>,
    pub main_edition: Id,
    pub is_official: bool,
}

/// The `most` best known albums of `artist`.
pub async fn albums_of(
    db: &mut SqliteConnection,
    file: usize,
    artist: i64,
    most: usize,
) -> sqlx::Result<Vec<AlbumOfArtist>> {
    #[derive(FromRow)]
    struct Row {
        id: i64,
        title: String,
        kind: Option<i64>,
        kinds: i64,
        date: Option<i64>,
        main_edition: i64,
        status: Option<i64>,
    }
    let sql = "SELECT a.id, a.title, a.kind, a.kinds, a.date, a.main_edition, e.status
                 FROM (SELECT album FROM artist_album WHERE artist = ? ORDER BY album LIMIT ?) o
                 CROSS JOIN album a ON a.id = o.album JOIN edition e ON e.id = a.main_edition
                ORDER BY a.id";
    let rows = sqlx::query_as::<_, Row>(sql).bind(artist).bind(most as i64);
    let id = |row| Id { row, file };
    let album = |row: Row| AlbumOfArtist {
        id: id(row.id),
        title: row.title,
        kind: row.kind,
        kinds: row.kinds,
        date: row.date,
        main_edition: id(row.main_edition),
        is_official: row.status.is_none_or(|status| status == STATUS_OFFICIAL),
    };
    Ok(rows.fetch_all(db).await?.into_iter().map(album).collect())
}

/// The recordings `ids` in that order, each with its home.
pub async fn homes(
    db: &mut SqliteConnection,
    ids: &[i64],
) -> sqlx::Result<Vec<(i64, Option<i64>)>> {
    let sql = "SELECT r.id, r.home FROM json_each(?) j CROSS JOIN recording r ON r.id = j.value
                ORDER BY j.key";
    sqlx::query_as(sql).bind(json_list(ids)).fetch_all(db).await
}

/// The artists `ids` in that order.
pub async fn artists(db: &mut SqliteConnection, ids: &[i64]) -> sqlx::Result<Vec<CatalogArtist>> {
    let sql = "SELECT a.mbid, a.name, a.note FROM json_each(?) j
                 CROSS JOIN artist a ON a.id = j.value ORDER BY j.key";
    let rows = sqlx::query_as::<_, (Vec<u8>, String, Option<String>)>(sql).bind(json_list(ids));
    let artist = |(mbid, name, note): (Vec<u8>, String, Option<String>)| CatalogArtist {
        id: mbid_text(&mbid),
        name,
        disambiguation: note,
        picture_url: None,
        fan_count: None,
        mbid: decode_mbid(&mbid),
        provider: CatalogProvider::Musicbrainz,
    };
    Ok(rows.fetch_all(db).await?.into_iter().map(artist).collect())
}

/// The MBIDs that albums of this file had before they were merged.
pub async fn merged_albums(db: &mut SqliteConnection) -> sqlx::Result<Vec<String>> {
    let sql = "SELECT mbid FROM redirect WHERE kind = ?";
    let merged = sqlx::query_scalar::<_, Vec<u8>>(sql).bind(Kind::Album as i64);
    let merged = merged.fetch_all(db).await?;
    Ok(merged.iter().map(|mbid| mbid_text(mbid)).collect())
}

/// The row with this MBID, or the one it was merged into. Recordings and tracks are not indexed
/// and have only the latter.
pub async fn id_of(db: &mut SqliteConnection, kind: Kind, mbid: &str) -> sqlx::Result<Option<i64>> {
    let Some(mbid) = encode_mbid(mbid) else {
        return Ok(None);
    };
    let table = match kind {
        Kind::Artist => Some("artist"),
        Kind::Album => Some("album"),
        Kind::Edition => Some("edition"),
        Kind::Recording | Kind::Track => None,
    };
    if let Some(table) = table {
        let sql = format!(
            "SELECT id FROM {table} WHERE substr(mbid, 1, 5) = substr(?1, 1, 5) AND mbid = ?1"
        );
        let found = sqlx::query_scalar(&sql).bind(&mbid[..]);
        if let Some(id) = found.fetch_optional(&mut *db).await? {
            return Ok(Some(id));
        }
    }
    let merged = sqlx::query_scalar("SELECT id FROM redirect WHERE kind = ? AND mbid = ?");
    merged
        .bind(kind as i64)
        .bind(&mbid[..])
        .fetch_optional(db)
        .await
}

/// The main editions of the albums that `tracks` are on, each once.
pub async fn main_editions(db: &mut SqliteConnection, tracks: &[i64]) -> sqlx::Result<Vec<i64>> {
    let sql = "SELECT a.main_edition FROM json_each(?) j CROSS JOIN edition e
                   ON e.id = (SELECT max(id) FROM edition WHERE id <= j.value)
                 JOIN album a ON a.id = e.album ORDER BY j.key";
    let editions = sqlx::query_scalar::<_, i64>(sql).bind(json_list(tracks));
    Ok(editions.fetch_all(db).await?.into_iter().unique().collect())
}

/// Artists with a name or an alias that `search_text` turns into `key`, and whether it is their
/// own name. The best known of those first, then of the aliases.
pub async fn artists_named(db: &mut SqliteConnection, key: &str) -> sqlx::Result<Vec<(i64, bool)>> {
    let sql = "SELECT a.id, a.name FROM artist_name n JOIN artist a ON a.id = n.artist
                WHERE n.key = ? ORDER BY n.artist LIMIT ?";
    let rows = sqlx::query_as::<_, (i64, String)>(sql);
    let rows = rows.bind(key).bind(NAMESAKES).fetch_all(db).await?;
    let mut named: Vec<(i64, bool)> = (rows.into_iter())
        .map(|(id, name)| (id, search_text(&name) == key))
        .collect();
    named.sort_by_key(|(id, is_own)| (!is_own, *id));
    Ok(named)
}
