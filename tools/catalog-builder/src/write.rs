//! Writes the snapshot, every table in the order of its key.

use std::collections::BTreeSet;
use std::path::Path;

use rusqlite::{params, Connection};
use shared::search_norm::search_text;
use soulbeet::local_catalog::schema::{
    create_search, CodeOf, Kind, INDEXES, RECORDINGS_PER_ARTIST, SEARCHES, TABLES,
};

use crate::compact::{map, NONE};
use crate::copy::Mbid;
use crate::error::Result;
use crate::export::Export;
use crate::plan::{EditionPlan, Order, Plan};
use crate::words::{names_of_artist, of_artist, Prepared};
use crate::Meta;

/// Rows whose texts are prepared side by side before they are written.
const BATCH: usize = 1 << 18;
/// Bytes of the search index that are gathered before a part of it is written.
const SEARCH_MEMORY: i64 = 512 << 20;
/// What FTS5 comes with.
const SEARCH_MEMORY_DEFAULT: i64 = 1 << 20;

fn given(text: &str) -> Option<&str> {
    Some(text).filter(|text| !text.is_empty())
}

fn above_zero(value: u32) -> Option<u32> {
    Some(value).filter(|value| *value > 0)
}

struct Writer<'a> {
    db: &'a Connection,
    export: &'a Export,
    plan: &'a Plan,
}

/// The snapshot with its tables in the order they were made in, its indexes last.
pub fn write(path: &Path, export: &Export, plan: &Plan, meta: &Meta) -> Result<()> {
    let db = Connection::open(path)?;
    // Nobody needs the file of a build that stopped half way.
    db.execute_batch(
        "PRAGMA journal_mode = OFF; PRAGMA synchronous = OFF; PRAGMA cache_size = -524288;
         PRAGMA locking_mode = EXCLUSIVE; PRAGMA foreign_keys = OFF;",
    )?;
    db.execute_batch("BEGIN")?;
    db.execute_batch(TABLES)?;
    let writer = Writer {
        db: &db,
        export,
        plan,
    };
    writer.codes()?;
    writer.artists()?;
    writer.credits()?;
    writer.albums()?;
    writer.editions()?;
    writer.recordings()?;
    writer.recordings_of_artists()?;
    writer.links()?;
    tracing::info!("indexing");
    db.execute_batch(INDEXES)?;
    writer.searches()?;
    writer.words()?;
    for (key, value) in meta {
        db.execute("INSERT INTO meta VALUES (?1, ?2)", params![key, value])?;
    }
    writer.count_the_rest()?;
    db.execute_batch("COMMIT")?;
    Ok(())
}

impl Writer<'_> {
    fn codes(&self) -> Result<()> {
        let mut insert = self.db.prepare("INSERT INTO code VALUES (?1, ?2, ?3)")?;
        for (of, names) in [
            (CodeOf::ArtistKind, &self.export.artist_kinds),
            (CodeOf::AlbumKind, &self.export.album_kinds),
            (CodeOf::SecondaryAlbumKind, &self.export.secondary_kinds),
            (CodeOf::EditionStatus, &self.export.statuses),
            (CodeOf::MediumFormat, &self.export.formats),
        ] {
            for (id, name) in names {
                insert.execute(params![of as i64, id, name])?;
            }
        }
        Ok(())
    }

    fn artists(&self) -> Result<()> {
        tracing::info!("writing artists");
        let artists = &self.export.artists;
        let mut insert = self
            .db
            .prepare("INSERT INTO artist VALUES (?1, ?2, ?3, ?4, ?5)")?;
        for (at, row) in self.plan.artists.rows.iter().enumerate() {
            let row = *row as usize;
            insert.execute(params![
                self.plan.artists.id_at(at),
                artists.mbids[row],
                artists.names.get(row),
                given(artists.notes.get(row)),
                above_zero(artists.kinds[row].into()),
            ])?;
        }
        let keys = map(0..self.plan.artists.rows.len(), |at| {
            let row = self.plan.artists.rows[at] as usize;
            let id = self.plan.artists.id_at(at);
            let keys = names_of_artist(self.export, row).map(search_text);
            let keys: BTreeSet<String> = keys.filter(|key| !key.is_empty()).collect();
            keys.into_iter().map(|key| (key, id)).collect::<Vec<_>>()
        });
        let mut keys: Vec<(String, u32)> = keys.into_iter().flatten().collect();
        keys.sort_unstable();
        let mut insert = self.db.prepare("INSERT INTO artist_name VALUES (?1, ?2)")?;
        for (key, artist) in keys {
            insert.execute(params![key, artist])?;
        }
        Ok(())
    }

    fn credits(&self) -> Result<()> {
        let credits = &self.export.credits;
        let mut insert = self
            .db
            .prepare("INSERT INTO credit VALUES (?1, ?2, ?3, ?4, ?5)")?;
        for (at, row) in self.plan.credits.rows.iter().enumerate() {
            for (place, one) in credits.of(*row as usize).iter().enumerate() {
                let is_known = one.artist != NONE;
                let artist = is_known.then(|| self.plan.artists.id(one.artist)).flatten();
                let name = credits.name(one);
                let is_own = is_known && name == self.export.artists.names.get(one.artist as usize);
                insert.execute(params![
                    at + 1,
                    place,
                    artist,
                    (!is_own).then_some(name),
                    given(credits.join_phrase(one)),
                ])?;
            }
        }
        Ok(())
    }

    fn albums(&self) -> Result<()> {
        tracing::info!("writing albums");
        let albums = &self.export.albums;
        let mut insert = self
            .db
            .prepare("INSERT INTO album VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)")?;
        let mut of_artists = Vec::new();
        for (at, row) in self.plan.albums.rows.iter().enumerate() {
            let id = self.plan.albums.id_at(at);
            let own = self.plan.editions_of_album(at);
            let id_of = |edition: &EditionPlan| self.id(Kind::Edition, edition.row);
            let credit = albums.credits[*row as usize];
            for artist in self.export.credits.artists_of(credit) {
                of_artists.push((self.plan.artists.id(artist), id));
            }
            let row = *row as usize;
            insert.execute(params![
                id,
                albums.mbids[row],
                albums.titles.get(row),
                self.plan.credits.id(credit),
                above_zero(albums.kinds[row].into()),
                albums.secondary_kinds[row],
                albums.first_dates[row].encode(),
                own.first().and_then(id_of),
                own.last().and_then(id_of),
            ])?;
        }
        of_artists.sort_unstable();
        of_artists.dedup();
        let mut insert = self
            .db
            .prepare("INSERT INTO artist_album VALUES (?1, ?2)")?;
        for (artist, album) in of_artists {
            insert.execute(params![artist, album])?;
        }
        Ok(())
    }

    fn editions(&self) -> Result<()> {
        tracing::info!("writing editions and tracks");
        let Export {
            albums,
            editions,
            media,
            tracks,
            ..
        } = self.export;
        let mut edition_row = self.db.prepare(
            "INSERT INTO edition VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        )?;
        let mut medium_row = self
            .db
            .prepare("INSERT INTO medium VALUES (?1, ?2, ?3, ?4, ?5)")?;
        let mut track_row = self
            .db
            .prepare("INSERT INTO track VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)")?;
        for edition in &self.plan.editions {
            let row = edition.row as usize;
            let album = editions.albums[row];
            let credit = editions.credits[row];
            let is_albums = credit == albums.credits[album as usize];
            let event = editions.events[row];
            edition_row.execute(params![
                self.plan.first_track_of_edition[row],
                editions.mbids[row],
                self.plan.albums.id(album),
                editions.titles.get(row),
                (!is_albums).then(|| self.plan.credits.id(credit)).flatten(),
                event.date.encode(),
                event.country(),
                given(editions.barcodes.get(row)),
                above_zero(editions.statuses[row].into()),
                given(editions.notes.get(row)),
                edition.discs.len(),
                edition.tracks(),
            ])?;
            for (medium, places) in &edition.discs {
                let medium = *medium as usize;
                medium_row.execute(params![
                    places.start + 1,
                    media.discs[medium],
                    above_zero(media.formats[medium]),
                    media.titles.get(medium),
                    places.len(),
                ])?;
                for place in places.clone() {
                    let track = self.plan.tracks.rows[place] as usize;
                    let credit = Some(tracks.credits[track]).filter(|credit| *credit != NONE);
                    track_row.execute(params![
                        place + 1,
                        tracks.mbids[track],
                        self.plan.recordings.id(tracks.recordings[track]),
                        tracks.positions[track],
                        tracks.titles.get(track),
                        credit.and_then(|credit| self.plan.credits.id(credit)),
                        above_zero(tracks.lengths[track]),
                    ])?;
                }
            }
        }
        Ok(())
    }

    fn recordings(&self) -> Result<()> {
        tracing::info!("writing recordings");
        let recordings = &self.export.recordings;
        let mut recording_row = self
            .db
            .prepare("INSERT INTO recording VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)")?;
        let mut appearance = self.db.prepare("INSERT INTO appearance VALUES (?1, ?2)")?;
        let mut isrc = self.db.prepare("INSERT INTO isrc VALUES (?1, ?2)")?;
        for (at, row) in self.plan.recordings.rows.iter().enumerate() {
            let (id, row) = (self.plan.recordings.id_at(at), *row as usize);
            let home = above_zero(self.plan.homes[row]);
            recording_row.execute(params![
                id,
                recordings.mbids[row],
                recordings.titles.get(row),
                self.plan.credits.id(recordings.credits[row]),
                above_zero(recordings.lengths[row]),
                given(recordings.notes.get(row)),
                self.plan.flags[row].encode(),
                home,
            ])?;
            let tracks = self.plan.tracks_of_recording.of(row).iter();
            let mut others: Vec<u32> = tracks
                .filter_map(|track| self.plan.tracks.id(*track))
                .filter(|track| Some(*track) != home)
                .collect();
            others.sort_unstable();
            for track in others {
                appearance.execute(params![id, track])?;
            }
            for code in recordings.isrcs_of(row) {
                isrc.execute(params![id, code])?;
            }
        }
        Ok(())
    }

    fn recordings_of_artists(&self) -> Result<()> {
        let mut counts = vec![0; self.export.artists.mbids.len()];
        let mut kept = Vec::new();
        for (at, row) in self.plan.recordings.rows.iter().enumerate() {
            let id = self.plan.recordings.id_at(at);
            let credit = self.export.recordings.credits[*row as usize];
            let of_this = kept.len();
            for artist in self.export.credits.artists_of(credit) {
                let count = &mut counts[artist as usize];
                let entry = (self.plan.artists.id(artist), id);
                if *count < RECORDINGS_PER_ARTIST && !kept[of_this..].contains(&entry) {
                    *count += 1;
                    kept.push(entry);
                }
            }
        }
        kept.sort_unstable();
        let mut insert = self
            .db
            .prepare("INSERT INTO artist_recording VALUES (?1, ?2)")?;
        for (artist, recording) in kept {
            insert.execute(params![artist, recording])?;
        }
        Ok(())
    }

    /// The id of a row of the export, None for one that is left out.
    fn id(&self, kind: Kind, row: u32) -> Option<u32> {
        match kind {
            Kind::Artist => self.plan.artists.id(row),
            Kind::Album => self.plan.albums.id(row),
            Kind::Edition => above_zero(self.plan.first_track_of_edition[row as usize]),
            Kind::Recording => self.plan.recordings.id(row),
            Kind::Track => self.plan.tracks.id(row),
        }
    }

    fn links(&self) -> Result<()> {
        let links = self.export.deezer.iter();
        let mut links: Vec<_> = links
            .filter_map(|link| Some((link.kind as i64, link.number, self.id(link.kind, link.row)?)))
            .collect();
        links.sort_unstable();
        links.dedup();
        let mut insert = self.db.prepare("INSERT INTO deezer VALUES (?1, ?2, ?3)")?;
        for (kind, number, id) in links {
            insert.execute(params![kind, number, id])?;
        }

        let Export {
            artists,
            albums,
            editions,
            recordings,
            tracks,
            ..
        } = self.export;
        let merged: [(Kind, &[(Mbid, u32)]); 5] = [
            (Kind::Artist, &artists.redirects),
            (Kind::Album, &albums.redirects),
            (Kind::Edition, &editions.redirects),
            (Kind::Recording, &recordings.redirects),
            (Kind::Track, &tracks.redirects),
        ];
        let mut insert = self
            .db
            .prepare("INSERT INTO redirect VALUES (?1, ?2, ?3)")?;
        for (kind, redirects) in merged {
            for (mbid, row) in redirects {
                if let Some(id) = self.id(kind, *row) {
                    insert.execute(params![kind as i64, mbid, id])?;
                }
            }
        }
        Ok(())
    }

    fn searches(&self) -> Result<()> {
        let prepared = Prepared::new(self.export, self.plan)?;
        for table in SEARCHES {
            self.db.execute_batch(&create_search(table))?;
        }
        let [artists, albums, recordings] = SEARCHES;
        self.fill(artists, &self.plan.artists, |at| {
            of_artist(self.export, self.plan.artists.rows[at] as usize)
        })?;

        self.fill(albums, &self.plan.albums, |at| {
            let editions = self.plan.editions_of_album(at).iter();
            let editions: Vec<u32> = editions.map(|edition| edition.row).collect();
            prepared.of_album(self.plan.albums.rows[at] as usize, &editions)
        })?;
        self.fill(recordings, &self.plan.recordings, |at| {
            prepared.of_recording(self.plan.recordings.rows[at] as usize)
        })
    }

    fn fill(
        &self,
        table: &str,
        order: &Order,
        text: impl Fn(usize) -> String + Sync,
    ) -> Result<()> {
        let rows = order.rows.len();
        tracing::info!("indexing the words of {rows} rows in {table}");
        let set = format!("INSERT INTO {table}({table}, rank) VALUES (?1, ?2)");
        self.db.execute(&set, params!["hashsize", SEARCH_MEMORY])?;
        let insert = format!("INSERT INTO {table}(rowid, text) VALUES (?1, ?2)");
        let mut insert = self.db.prepare(&insert)?;
        for start in (0..rows).step_by(BATCH) {
            let texts = map(start..rows.min(start + BATCH), &text);
            for (at, text) in texts.iter().enumerate() {
                insert.execute(params![order.id_at(start + at), text])?;
            }
        }
        self.db
            .execute(&set, params!["hashsize", SEARCH_MEMORY_DEFAULT])?;
        let optimize = format!("INSERT INTO {table}({table}) VALUES ('optimize')");
        self.db.execute(&optimize, [])?;
        Ok(())
    }

    /// The words that are common enough to be what someone meant to type.
    fn words(&self) -> Result<()> {
        // Of all songs, so that additions leave out the words that a full catalog does.
        let few = 1 + self.export.recordings.mbids.len() / 10_000_000;
        let [_, _, recordings] = SEARCHES;
        self.db.execute_batch(&format!(
            "CREATE VIRTUAL TABLE temp.vocabulary USING fts5vocab(main, {recordings}, row)"
        ))?;
        let mut read = self
            .db
            .prepare("SELECT term, doc FROM temp.vocabulary WHERE doc >= ?1 ORDER BY term")?;
        let mut insert = self.db.prepare("INSERT INTO word VALUES (?1, ?2)")?;
        let mut rows = read.query([few])?;
        while let Some(row) = rows.next()? {
            let (term, weight): (String, i64) = (row.get(0)?, row.get(1)?);
            // Only the scripts that are spelled letter by letter have a lower case.
            if term.chars().count() > 2 && term.chars().all(char::is_lowercase) {
                insert.execute(params![term, weight])?;
            }
        }
        drop(rows);
        drop(read);
        self.db.execute_batch("DROP TABLE temp.vocabulary")?;
        Ok(())
    }

    /// The rows of the tables that no tally speaks of.
    fn count_the_rest(&self) -> Result<()> {
        for table in ["credit", "isrc", "deezer", "redirect", "word"] {
            let count = format!("INSERT INTO meta SELECT 'rows.{table}', count(*) FROM {table}");
            self.db.execute(&count, [])?;
        }
        Ok(())
    }
}
