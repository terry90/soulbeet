//! The export in memory. A row is a position in the vectors of its struct.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use shared::search_norm::{fold_latin_ascii, fold_search_text};
use soulbeet::local_catalog::schema::{encode_date, Kind};
use soulbeet::release_rules::is_non_audio_medium_format;

use crate::compact::{Ids, SparseTexts, Texts, NONE};
use crate::copy::{Mbid, Row, Table};
use crate::deezer::DeezerLink;
use crate::error::{BuildError, Result};
use crate::tables;

/// Of `release_status`. Its dates are of a release that never came out.
const CANCELLED: u8 = 6;

/// Names of formats, types and statuses by their number.
pub type Names = Vec<(u32, String)>;

pub struct Export {
    /// YYYY-MM-DD.
    pub source_date: String,
    pub artist_kinds: Names,
    pub album_kinds: Names,
    pub secondary_kinds: Names,
    pub statuses: Names,
    pub formats: Names,
    pub artists: Artists,
    pub credits: Credits,
    pub albums: Albums,
    pub editions: Editions,
    pub media: Media,
    pub recordings: Recordings,
    pub tracks: Tracks,
    pub deezer: Vec<DeezerLink>,
}

#[derive(Default)]
pub struct Artists {
    pub mbids: Vec<Mbid>,
    pub names: Texts,
    /// Of a name in another script, whose sort name is often its Latin spelling.
    pub latin_names: SparseTexts,
    pub notes: Texts,
    pub kinds: Vec<u8>,
    pub aliases: Aliases,
    pub links: Vec<u16>,
    pub redirects: Vec<(Mbid, u32)>,
    ids: Ids,
}

/// One name of a credit.
pub struct Credited {
    credit: u32,
    at: u16,
    /// `NONE` in a credit that names nobody.
    pub artist: u32,
    name: u32,
    join_phrase: u32,
}

#[derive(Default)]
pub struct Credits {
    /// By credit, then by place.
    names: Vec<Credited>,
    /// Where the names of each credit start.
    starts: Vec<u32>,
    texts: Texts,
    join_phrases: Vec<String>,
    ids: Ids,
}

#[derive(Default)]
pub struct Albums {
    /// What the export numbers them. It gives a new one a higher number than all before.
    pub numbers: Vec<u32>,
    pub mbids: Vec<Mbid>,
    pub titles: Texts,
    pub credits: Vec<u32>,
    /// 0 for none.
    pub kinds: Vec<u8>,
    /// The bits of `album.kinds`.
    pub secondary_kinds: Vec<u32>,
    pub first_dates: Vec<Date>,
    pub aliases: Aliases,
    pub links: Vec<u16>,
    pub redirects: Vec<(Mbid, u32)>,
    ids: Ids,
}

#[derive(Default)]
pub struct Editions {
    pub mbids: Vec<Mbid>,
    pub albums: Vec<u32>,
    /// Where it is not the album's.
    pub titles: SparseTexts,
    pub credits: Vec<u32>,
    /// 0 for none.
    pub statuses: Vec<u8>,
    pub barcodes: Texts,
    pub notes: Texts,
    pub events: Vec<Event>,
    pub links: Vec<u16>,
    pub redirects: Vec<(Mbid, u32)>,
    ids: Ids,
}

#[derive(Default)]
pub struct Media {
    pub editions: Vec<u32>,
    pub discs: Vec<u32>,
    /// 0 for none.
    pub formats: Vec<u32>,
    pub titles: SparseTexts,
    pub is_audio: Vec<bool>,
    ids: Ids,
}

#[derive(Default)]
pub struct Recordings {
    pub mbids: Vec<Mbid>,
    pub titles: Texts,
    pub credits: Vec<u32>,
    /// 0 for unknown.
    pub lengths: Vec<u32>,
    pub notes: Texts,
    pub is_video: Vec<bool>,
    pub aliases: Aliases,
    /// By recording.
    isrcs: Vec<(u32, [u8; 12])>,
    pub links: Vec<u16>,
    pub redirects: Vec<(Mbid, u32)>,
    ids: Ids,
}

#[derive(Default)]
pub struct Tracks {
    pub mbids: Vec<Mbid>,
    pub recordings: Vec<u32>,
    pub media: Vec<u32>,
    pub positions: Vec<u16>,
    /// Where it is not the recording's.
    pub titles: SparseTexts,
    /// `NONE` where it is the recording's.
    pub credits: Vec<u32>,
    /// 0 where it is the recording's or unknown.
    pub lengths: Vec<u32>,
    pub redirects: Vec<(Mbid, u32)>,
}

/// Other names of the rows of a table, the main one of a language first.
#[derive(Default)]
pub struct Aliases {
    /// Owner, whether it is a lesser one, id, text.
    rows: Vec<(u32, bool, u32, u32)>,
    texts: Texts,
}

/// Year, month and day as digits, 99 and 9999 for unknown so that they sort last.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Date(u32);

/// When and where an edition came out. The least of several is the one MusicBrainz shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Event {
    pub date: Date,
    /// The place of the country in the alphabet.
    country_rank: u16,
    country: Option<[u8; 2]>,
}

impl Date {
    pub const UNKNOWN: Self = Self(99_999_999);

    fn read(row: &Row, [year, month, day]: [usize; 3]) -> Result<Self> {
        let part = |column, unknown| {
            let known = row.maybe_int(column)?;
            Ok::<_, BuildError>(known.unwrap_or(unknown))
        };
        Ok(Self(
            part(year, 9999)? * 10_000 + part(month, 99)? * 100 + part(day, 99)?,
        ))
    }

    pub fn year(self) -> u32 {
        self.0 / 10_000
    }

    /// As the snapshot has it.
    pub fn encode(self) -> Option<i64> {
        let known = |part, unknown| Some(part).filter(|part| *part != unknown);
        encode_date(
            known(self.year(), 9999),
            known(self.0 / 100 % 100, 99),
            known(self.0 % 100, 99),
        )
    }
}

impl Event {
    const NONE: Self = Self {
        date: Date::UNKNOWN,
        country_rank: u16::MAX,
        country: None,
    };

    pub fn country(&self) -> Option<&str> {
        std::str::from_utf8(self.country.as_ref()?).ok()
    }
}

impl Aliases {
    fn read(folder: &Path, table: &Table, owner: &str, ids: &Ids) -> Result<Self> {
        let mut aliases = Self::default();
        let columns = ["id", owner, "name", "primary_for_locale"];
        table.read(folder, columns, |row, [id, owner, name, is_primary]| {
            let owner = known(row, ids, row.int(owner)?)?;
            let text = aliases.texts.push(&row.text(name)?)?;
            let row = (owner, !row.is_true(is_primary)?, row.int(id)?, text);
            aliases.rows.push(row);
            Ok(())
        })?;
        aliases.rows.sort_unstable();
        Ok(aliases)
    }

    pub fn of(&self, owner: usize) -> impl Iterator<Item = &str> {
        let owner = owner as u32;
        let start = self.rows.partition_point(|row| row.0 < owner);
        (self.rows[start..].iter())
            .take_while(move |row| row.0 == owner)
            .map(|row| self.texts.get(row.3 as usize))
    }
}

impl Credits {
    pub fn len(&self) -> usize {
        self.starts.len() - 1
    }

    pub fn of(&self, credit: usize) -> &[Credited] {
        &self.names[self.starts[credit] as usize..self.starts[credit + 1] as usize]
    }

    /// Rows of the artists it names.
    pub fn artists_of(&self, credit: u32) -> impl Iterator<Item = u32> + '_ {
        let names = self.of(credit as usize).iter().map(|one| one.artist);
        names.filter(|artist| *artist != NONE)
    }

    /// As credited.
    pub fn name(&self, credited: &Credited) -> &str {
        self.texts.get(credited.name as usize)
    }

    pub fn join_phrase(&self, credited: &Credited) -> &str {
        &self.join_phrases[credited.join_phrase as usize]
    }

    /// The whole credit as it is shown.
    pub fn text(&self, credit: usize) -> String {
        let names = self.of(credit).iter();
        names.fold(String::new(), |text, one| {
            text + self.name(one) + self.join_phrase(one)
        })
    }
}

impl Recordings {
    pub fn isrcs_of(&self, recording: usize) -> impl Iterator<Item = &str> {
        let recording = recording as u32;
        let start = self.isrcs.partition_point(|isrc| isrc.0 < recording);
        (self.isrcs[start..].iter())
            .take_while(move |isrc| isrc.0 == recording)
            .filter_map(|isrc| std::str::from_utf8(&isrc.1).ok())
    }
}

/// The row of what `row` refers to.
fn known(row: &Row, ids: &Ids, id: u32) -> Result<u32> {
    (ids.get(id)).ok_or_else(|| row.wrong(format!("it refers to {id}, which is not there")))
}

fn small<T: TryFrom<u32>>(row: &Row, value: u32) -> Result<T> {
    T::try_from(value).map_err(|_| row.wrong(format!("{value} is too large")))
}

fn names(folder: &Path, table: &Table) -> Result<Names> {
    let mut names = Names::new();
    table.read(folder, ["id", "name"], |row, [id, name]| {
        names.push((row.int(id)?, row.text(name)?.into_owned()));
        Ok(())
    })?;
    names.sort();
    Ok(names)
}

fn redirects(folder: &Path, table: &Table, ids: &Ids) -> Result<Vec<(Mbid, u32)>> {
    let mut redirects = Vec::new();
    table.read(folder, ["gid", "new_id"], |row, [mbid, id]| {
        redirects.push((row.mbid(mbid)?, known(row, ids, row.int(id)?)?));
        Ok(())
    })?;
    redirects.sort_unstable();
    Ok(redirects)
}

/// How many links each row has, and the ones of them to Deezer.
struct Links {
    counts: Vec<u16>,
    deezer: Vec<DeezerLink>,
}

/// The Deezer pages among the URLs: id of the URL, what is there, its number.
type DeezerUrls = Vec<(u32, Kind, i64)>;

fn deezer_urls(folder: &Path) -> Result<DeezerUrls> {
    let mut urls = DeezerUrls::new();
    tables::URL.read(folder, ["id", "url"], |row, [id, url]| {
        if let Some((kind, number)) = crate::deezer::parse_url(&row.text(url)?) {
            urls.push((row.int(id)?, kind, number));
        }
        Ok(())
    })?;
    urls.sort_unstable_by_key(|url| url.0);
    Ok(urls)
}

fn links(
    folder: &Path,
    table: &Table,
    kind: Kind,
    ids: &Ids,
    rows: usize,
    urls: &DeezerUrls,
) -> Result<Links> {
    let (mut counts, mut deezer) = (vec![0_u16; rows], Vec::new());
    table.read(folder, ["entity0", "entity1"], |row, [linked, url]| {
        let linked = known(row, ids, row.int(linked)?)?;
        let count = &mut counts[linked as usize];
        *count = count.saturating_add(1);
        let url = row.int(url)?;
        if let Ok(at) = urls.binary_search_by_key(&url, |url| url.0) {
            let (_, of, number) = urls[at];
            if of == kind {
                deezer.push(DeezerLink {
                    kind,
                    number,
                    row: linked,
                });
            }
        }
        Ok(())
    })?;
    Ok(Links { counts, deezer })
}

fn is_latin(name: &str) -> bool {
    let folded = fold_latin_ascii(name);
    folded.chars().all(|c| c.is_ascii() || !c.is_alphabetic())
}

fn artists(folder: &Path, urls: &DeezerUrls) -> Result<(Artists, Vec<DeezerLink>)> {
    let mut artists = Artists::default();
    let columns = ["id", "gid", "name", "sort_name", "type", "comment"];
    tables::ARTIST.read(
        folder,
        columns,
        |row, [id, mbid, name, sort, kind, note]| {
            let at = artists.mbids.len();
            artists.ids.put(row.int(id)?, at);
            artists.mbids.push(row.mbid(mbid)?);
            let name = row.text(name)?;
            artists.names.push(&name)?;
            if !is_latin(&name) {
                artists.latin_names.push(at, &row.text(sort)?)?;
            }
            artists.notes.push(&row.text(note)?)?;
            let kind = row.maybe_int(kind)?.unwrap_or(0);
            artists.kinds.push(small(row, kind)?);
            Ok(())
        },
    )?;
    artists.aliases = Aliases::read(folder, &tables::ARTIST_ALIAS, "artist", &artists.ids)?;
    artists.redirects = redirects(folder, &tables::ARTIST_GID_REDIRECT, &artists.ids)?;
    let (table, rows) = (&tables::L_ARTIST_URL, artists.mbids.len());
    let links = links(folder, table, Kind::Artist, &artists.ids, rows, urls)?;
    artists.links = links.counts;
    Ok((artists, links.deezer))
}

fn credits(folder: &Path, artists: &Artists) -> Result<Credits> {
    let mut credits = Credits::default();
    let mut phrases = HashMap::from([(String::new(), 0)]);
    credits.join_phrases.push(String::new());
    let mut has_names = Vec::new();
    let mut names = Vec::new();
    let columns = ["artist_credit", "position", "artist", "name", "join_phrase"];
    let table = tables::ARTIST_CREDIT_NAME;
    table.read(folder, columns, |row, [credit, at, artist, name, join]| {
        let credit = row.int(credit)?;
        if has_names.len() <= credit as usize {
            has_names.resize(credit as usize + 1, false);
        }
        has_names[credit as usize] = true;
        let join = row.text(join)?;
        let join_phrase = match phrases.get(join.as_ref()) {
            Some(known) => *known,
            None => {
                let new = credits.join_phrases.len() as u32;
                credits.join_phrases.push(join.to_string());
                phrases.insert(join.into_owned(), new);
                new
            }
        };
        names.push(Credited {
            credit,
            at: small(row, row.int(at)?)?,
            artist: known(row, &artists.ids, row.int(artist)?)?,
            name: credits.texts.push(&row.text(name)?)?,
            join_phrase,
        });
        Ok(())
    })?;
    let mut rows = 0;
    tables::ARTIST_CREDIT.read(folder, ["id", "name"], |row, [id, name]| {
        let credit = row.int(id)?;
        credits.ids.put(credit, rows);
        rows += 1;
        if !has_names.get(credit as usize).is_some_and(|has| *has) {
            names.push(Credited {
                credit,
                at: 0,
                artist: NONE,
                name: credits.texts.push(&row.text(name)?)?,
                join_phrase: 0,
            });
        }
        Ok(())
    })?;
    for name in &mut names {
        let row = credits.ids.get(name.credit);
        name.credit = row.ok_or_else(|| {
            BuildError::Export(format!("artist credit {} has names alone", name.credit))
        })?;
    }
    names.sort_unstable_by_key(|name| (name.credit, name.at));
    credits.starts = (0..=rows as u32)
        .map(|credit| names.partition_point(|name| name.credit < credit) as u32)
        .collect();
    credits.names = names;
    Ok(credits)
}

fn albums(folder: &Path, credits: &Credits, urls: &DeezerUrls) -> Result<Albums> {
    let mut albums = Albums::default();
    let columns = ["id", "gid", "name", "artist_credit", "type"];
    tables::RELEASE_GROUP.read(folder, columns, |row, [id, mbid, title, credit, kind]| {
        let number = row.int(id)?;
        albums.ids.put(number, albums.mbids.len());
        albums.numbers.push(number);
        albums.mbids.push(row.mbid(mbid)?);
        albums.titles.push(&row.text(title)?)?;
        let credit = known(row, &credits.ids, row.int(credit)?)?;
        albums.credits.push(credit);
        let kind = row.maybe_int(kind)?.unwrap_or(0);
        albums.kinds.push(small(row, kind)?);
        Ok(())
    })?;
    albums.secondary_kinds = vec![0; albums.mbids.len()];
    albums.first_dates = vec![Date::UNKNOWN; albums.mbids.len()];
    let table = tables::RELEASE_GROUP_SECONDARY_TYPE_JOIN;
    table.read(
        folder,
        ["release_group", "secondary_type"],
        |row, [album, kind]| {
            let album = known(row, &albums.ids, row.int(album)?)?;
            let bit = row.int(kind)?.checked_sub(1).filter(|bit| *bit < 32);
            let bit = bit.ok_or_else(|| row.wrong("the type has no bit"))?;
            albums.secondary_kinds[album as usize] |= 1 << bit;
            Ok(())
        },
    )?;
    let table = &tables::RELEASE_GROUP_ALIAS;
    albums.aliases = Aliases::read(folder, table, "release_group", &albums.ids)?;
    albums.redirects = redirects(folder, &tables::RELEASE_GROUP_GID_REDIRECT, &albums.ids)?;
    let (table, rows) = (&tables::L_RELEASE_GROUP_URL, albums.mbids.len());
    albums.links = links(folder, table, Kind::Album, &albums.ids, rows, urls)?.counts;
    Ok(albums)
}

/// The code of each country with its place in the alphabet, by area.
fn countries(folder: &Path) -> Result<HashMap<u32, (u16, [u8; 2])>> {
    let mut codes = HashMap::new();
    tables::ISO_3166_1.read(folder, ["area", "code"], |row, [area, code]| {
        let code = row.text(code)?;
        let code = <[u8; 2]>::try_from(code.as_bytes());
        let code = code.map_err(|_| row.wrong("a country has two letters"))?;
        let first = codes.entry(row.int(area)?).or_insert(code);
        *first = code.min(*first);
        Ok(())
    })?;
    let mut named = Vec::new();
    tables::AREA.read(folder, ["id", "name"], |row, [id, name]| {
        let id = row.int(id)?;
        if codes.contains_key(&id) {
            named.push((fold_search_text(&row.text(name)?), id));
        }
        Ok(())
    })?;
    named.sort();
    let ranked = named.into_iter().enumerate();
    Ok(ranked
        .map(|(rank, (_, id))| (id, (rank as u16, codes[&id])))
        .collect())
}

fn editions(
    folder: &Path,
    credits: &Credits,
    albums: &mut Albums,
    urls: &DeezerUrls,
) -> Result<(Editions, Vec<DeezerLink>)> {
    let mut editions = Editions::default();
    let columns = [
        "id",
        "gid",
        "name",
        "artist_credit",
        "release_group",
        "status",
        "barcode",
        "comment",
    ];
    tables::RELEASE.read(
        folder,
        columns,
        |row, [id, mbid, title, credit, album, status, barcode, note]| {
            let at = editions.mbids.len();
            editions.ids.put(row.int(id)?, at);
            editions.mbids.push(row.mbid(mbid)?);
            let album = known(row, &albums.ids, row.int(album)?)?;
            editions.albums.push(album);
            let title = row.text(title)?;
            if title != albums.titles.get(album as usize) {
                editions.titles.push(at, &title)?;
            }
            let credit = known(row, &credits.ids, row.int(credit)?)?;
            editions.credits.push(credit);
            let status = row.maybe_int(status)?.unwrap_or(0);
            editions.statuses.push(small(row, status)?);
            editions.barcodes.push(&row.text(barcode)?)?;
            editions.notes.push(&row.text(note)?)?;
            Ok(())
        },
    )?;

    editions.events = vec![Event::NONE; editions.mbids.len()];
    let countries = countries(folder)?;
    let columns = ["release", "date_year", "date_month", "date_day", "country"];
    tables::RELEASE_COUNTRY.read(folder, columns, |row, [edition, y, m, d, country]| {
        let edition = known(row, &editions.ids, row.int(edition)?)?;
        let country = countries.get(&row.int(country)?);
        let event = Event {
            date: Date::read(row, [y, m, d])?,
            country_rank: country.map_or(u16::MAX, |country| country.0),
            country: country.map(|country| country.1),
        };
        let first = &mut editions.events[edition as usize];
        *first = event.min(*first);
        Ok(())
    })?;
    let table = tables::RELEASE_UNKNOWN_COUNTRY;
    table.read(
        folder,
        ["release", "date_year", "date_month", "date_day"],
        |row, [edition, y, m, d]| {
            let edition = known(row, &editions.ids, row.int(edition)?)?;
            let first = &mut editions.events[edition as usize];
            *first = (*first).min(Event {
                date: Date::read(row, [y, m, d])?,
                ..Event::NONE
            });
            Ok(())
        },
    )?;
    for (edition, event) in editions.events.iter().enumerate() {
        if editions.statuses[edition] != CANCELLED && event.date.encode().is_some() {
            let first = &mut albums.first_dates[editions.albums[edition] as usize];
            *first = event.date.min(*first);
        }
    }

    editions.redirects = redirects(folder, &tables::RELEASE_GID_REDIRECT, &editions.ids)?;
    let (table, rows) = (&tables::L_RELEASE_URL, editions.mbids.len());
    let links = links(folder, table, Kind::Edition, &editions.ids, rows, urls)?;
    editions.links = links.counts;
    Ok((editions, links.deezer))
}

fn media(folder: &Path, editions: &Editions, formats: &Names) -> Result<Media> {
    let mut media = Media::default();
    let video: Vec<u32> = (formats.iter())
        .filter(|(_, name)| is_non_audio_medium_format(Some(name)))
        .map(|(id, _)| *id)
        .collect();
    let columns = ["id", "release", "position", "format", "name"];
    tables::MEDIUM.read(
        folder,
        columns,
        |row, [id, edition, disc, format, title]| {
            let at = media.editions.len();
            media.ids.put(row.int(id)?, at);
            let edition = known(row, &editions.ids, row.int(edition)?)?;
            media.editions.push(edition);
            media.discs.push(row.int(disc)?);
            let format = row.maybe_int(format)?.unwrap_or(0);
            media.formats.push(format);
            media.is_audio.push(!video.contains(&format));
            let title = row.text(title)?;
            if !title.is_empty() {
                media.titles.push(at, &title)?;
            }
            Ok(())
        },
    )?;
    Ok(media)
}

fn recordings(folder: &Path, urls: &DeezerUrls) -> Result<(Recordings, Vec<DeezerLink>)> {
    let mut recordings = Recordings::default();
    let columns = [
        "id",
        "gid",
        "name",
        "artist_credit",
        "length",
        "comment",
        "video",
    ];
    let table = tables::RECORDING;
    table.read(
        folder,
        columns,
        |row, [id, mbid, title, credit, length, note, video]| {
            recordings.ids.put(row.int(id)?, recordings.mbids.len());
            recordings.mbids.push(row.mbid(mbid)?);
            recordings.titles.push(&row.text(title)?)?;
            recordings.credits.push(row.int(credit)?);
            recordings.lengths.push(row.maybe_int(length)?.unwrap_or(0));
            recordings.notes.push(&row.text(note)?)?;
            recordings.is_video.push(row.is_true(video)?);
            Ok(())
        },
    )?;
    let table = &tables::RECORDING_ALIAS;
    recordings.aliases = Aliases::read(folder, table, "recording", &recordings.ids)?;
    recordings.redirects = redirects(folder, &tables::RECORDING_GID_REDIRECT, &recordings.ids)?;
    tables::ISRC.read(folder, ["recording", "isrc"], |row, [recording, code]| {
        let recording = known(row, &recordings.ids, row.int(recording)?)?;
        let code = <[u8; 12]>::try_from(row.text(code)?.as_bytes());
        let code = code.map_err(|_| row.wrong("an ISRC has twelve letters"))?;
        recordings.isrcs.push((recording, code));
        Ok(())
    })?;
    recordings.isrcs.sort_unstable();
    let (table, rows) = (&tables::L_RECORDING_URL, recordings.mbids.len());
    let links = links(folder, table, Kind::Recording, &recordings.ids, rows, urls)?;
    recordings.links = links.counts;
    Ok((recordings, links.deezer))
}

fn tracks(
    folder: &Path,
    credits: &Credits,
    media: &Media,
    recordings: &Recordings,
) -> Result<Tracks> {
    let mut tracks = Tracks::default();
    let mut ids = Ids::default();
    let columns = [
        "id",
        "gid",
        "recording",
        "medium",
        "position",
        "name",
        "artist_credit",
        "length",
    ];
    tables::TRACK.read(
        folder,
        columns,
        |row, [id, mbid, recording, medium, position, title, credit, length]| {
            let at = tracks.mbids.len();
            ids.put(row.int(id)?, at);
            tracks.mbids.push(row.mbid(mbid)?);
            let recording = known(row, &recordings.ids, row.int(recording)?)?;
            tracks.recordings.push(recording);
            tracks.media.push(known(row, &media.ids, row.int(medium)?)?);
            tracks.positions.push(small(row, row.int(position)?)?);
            let recording = recording as usize;
            let title = row.text(title)?;
            if title != recordings.titles.get(recording) {
                tracks.titles.push(at, &title)?;
            }
            let credit = known(row, &credits.ids, row.int(credit)?)?;
            let is_same = credit == recordings.credits[recording];
            tracks.credits.push(if is_same { NONE } else { credit });
            let length = row.maybe_int(length)?.unwrap_or(0);
            let is_same = length == recordings.lengths[recording];
            tracks.lengths.push(if is_same { 0 } else { length });
            Ok(())
        },
    )?;
    tracks.redirects = redirects(folder, &tables::TRACK_GID_REDIRECT, &ids)?;
    Ok(tracks)
}

fn line(path: &Path) -> Result<String> {
    let text = fs::read_to_string(path).map_err(BuildError::file(path))?;
    Ok(text.trim().to_string())
}

impl Export {
    /// Reads the folder that `mbdump.tar.bz2` unpacks to.
    pub fn read(export: &Path) -> Result<Self> {
        let sequence = line(&export.join("SCHEMA_SEQUENCE"))?;
        if sequence != tables::SCHEMA_SEQUENCE {
            let known = tables::SCHEMA_SEQUENCE;
            let problem = format!("its schema is {sequence}, this builder knows {known}");
            return Err(BuildError::Export(problem));
        }
        let mut source_date = line(&export.join("TIMESTAMP"))?;
        source_date.truncate(source_date.find(' ').unwrap_or(source_date.len()));

        let folder = &export.join("mbdump");
        let formats = names(folder, &tables::MEDIUM_FORMAT)?;
        let urls = &deezer_urls(folder)?;
        let (named, recorded) = std::thread::scope(|scope| {
            let recorded = scope.spawn(|| recordings(folder, urls));
            let named = scope.spawn(|| {
                let (artists, mut deezer) = artists(folder, urls)?;
                let credits = credits(folder, &artists)?;
                let mut albums = albums(folder, &credits, urls)?;
                let (editions, more) = editions(folder, &credits, &mut albums, urls)?;
                deezer.extend(more);
                let media = media(folder, &editions, &formats)?;
                Ok::<_, BuildError>((artists, credits, albums, editions, media, deezer))
            });
            (joined(named), joined(recorded))
        });
        let (artists, credits, albums, editions, media, mut deezer) = named?;
        let (mut recordings, more) = recorded?;
        deezer.extend(more);
        // They were read side by side, so the credits are still ids.
        for credit in &mut recordings.credits {
            let missing = || BuildError::Export(format!("a recording is credited to {credit}"));
            *credit = credits.ids.get(*credit).ok_or_else(missing)?;
        }
        let tracks = tracks(folder, &credits, &media, &recordings)?;
        Ok(Self {
            source_date,
            artist_kinds: names(folder, &tables::ARTIST_TYPE)?,
            album_kinds: names(folder, &tables::RELEASE_GROUP_PRIMARY_TYPE)?,
            secondary_kinds: names(folder, &tables::RELEASE_GROUP_SECONDARY_TYPE)?,
            statuses: names(folder, &tables::RELEASE_STATUS)?,
            formats,
            artists,
            credits,
            albums,
            editions,
            media,
            recordings,
            tracks,
            deezer,
        })
    }
}

fn joined<T>(thread: std::thread::ScopedJoinHandle<'_, T>) -> T {
    (thread.join()).unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}
