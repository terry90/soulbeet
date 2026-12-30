//! Tests a snapshot against itself and against what the export promised.

use rusqlite::{Connection, Row};
use soulbeet::local_catalog::schema::{Kind, SEARCHES};

use crate::error::{BuildError, Result};

/// What the export says of a disc that the snapshot has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Disc {
    pub first_position: u16,
    pub tracks: u32,
}

pub struct Expected {
    pub rows: Vec<(&'static str, usize)>,
    /// In the order of the snapshot.
    pub discs: Vec<Disc>,
    /// Artists, albums and recordings have the ids that they have among all of the export.
    pub has_holes: bool,
}

fn wrong<T>(problem: String) -> Result<T> {
    Err(BuildError::Snapshot(problem))
}

fn number(db: &Connection, sql: &str) -> Result<i64> {
    Ok(db.query_row(sql, [], |row| row.get(0))?)
}

fn each(db: &Connection, sql: &str, mut take: impl FnMut(&Row) -> Result<()>) -> Result<()> {
    let mut statement = db.prepare(sql)?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        take(row)?;
    }
    Ok(())
}

/// Needs a connection that may write, as the check of a search index is an INSERT.
pub fn check(db: &Connection, expected: &Expected) -> Result<()> {
    for (table, rows) in &expected.rows {
        let found = number(db, &format!("SELECT count(*) FROM {table}"))?;
        if found != *rows as i64 {
            return wrong(format!("{table} has {found} rows in place of {rows}"));
        }
    }
    let dense: &[&str] = match expected.has_holes {
        true => &["track"],
        false => &["artist", "album", "recording", "track"],
    };
    dense_ids(db, dense)?;
    references(db, dense)?;
    discs_and_tracks(db, expected)?;
    appearances(db)?;
    for table in SEARCHES {
        db.execute(
            &format!("INSERT INTO {table}({table}) VALUES ('integrity-check')"),
            [],
        )?;
    }
    let verdict: String = db.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
    if verdict != "ok" {
        return wrong(format!("SQLite finds {verdict}"));
    }
    Ok(())
}

fn dense_ids(db: &Connection, tables: &[&str]) -> Result<()> {
    for table in tables {
        let sql =
            format!("SELECT count(*) - ifnull(max(id), 0) + ifnull(min(id), 1) - 1 FROM {table}");
        if number(db, &sql)? != 0 {
            return wrong(format!("the ids of {table} have a gap"));
        }
    }
    Ok(())
}

/// One that is there lies between the first and the last in the tables that are `dense`.
fn references(db: &Connection, dense: &[&str]) -> Result<()> {
    for (table, column, to) in [
        ("artist_name", "artist", "artist"),
        ("credit", "artist", "artist"),
        ("artist_album", "artist", "artist"),
        ("artist_album", "album", "album"),
        ("artist_recording", "artist", "artist"),
        ("artist_recording", "recording", "recording"),
        ("edition", "album", "album"),
        ("track", "recording", "recording"),
        ("recording", "home", "track"),
        ("appearance", "recording", "recording"),
        ("appearance", "track", "track"),
        ("isrc", "recording", "recording"),
    ] {
        let is_missing = if dense.contains(&to) {
            format!("{column} NOT BETWEEN 1 AND (SELECT ifnull(max(id), 0) FROM {to})")
        } else {
            format!(
                "{column} IS NOT NULL
                   AND NOT EXISTS (SELECT 1 FROM {to} WHERE {to}.id = {table}.{column})"
            )
        };
        let sql = format!("SELECT count(*) FROM {table} WHERE {is_missing}");
        none(db, &sql, || {
            format!("{table}.{column} names a {to} that is not there")
        })?;
    }
    for table in ["album", "edition", "track", "recording"] {
        let sql = format!(
            "SELECT count(*) FROM {table} WHERE credit IS NOT NULL
               AND NOT EXISTS (SELECT 1 FROM credit WHERE credit.id = {table}.credit)"
        );
        none(db, &sql, || {
            format!("{table}.credit names a credit that is not there")
        })?;
    }
    for (table, kind, to) in [
        ("deezer", Kind::Artist, "artist"),
        ("deezer", Kind::Edition, "edition"),
        ("deezer", Kind::Recording, "recording"),
        ("redirect", Kind::Artist, "artist"),
        ("redirect", Kind::Album, "album"),
        ("redirect", Kind::Edition, "edition"),
        ("redirect", Kind::Recording, "recording"),
        ("redirect", Kind::Track, "track"),
    ] {
        let sql = format!(
            "SELECT count(*) FROM {table} WHERE kind = {}
               AND NOT EXISTS (SELECT 1 FROM {to} WHERE {to}.id = {table}.id)",
            kind as i64
        );
        none(db, &sql, || {
            format!("{table} names a {to} that is not there")
        })?;
    }
    Ok(())
}

fn none(db: &Connection, sql: &str, problem: impl FnOnce() -> String) -> Result<()> {
    match number(db, sql)? {
        0 => Ok(()),
        rows => wrong(format!("{} ({rows} rows)", problem())),
    }
}

/// Albums, editions, discs and tracks follow one another without a gap, and each disc has the
/// positions of the export.
fn discs_and_tracks(db: &Connection, expected: &Expected) -> Result<()> {
    let mut tracks = db.prepare("SELECT position FROM track ORDER BY id")?;
    let mut tracks = tracks.query([])?;
    let mut media = db.prepare("SELECT id, disc, tracks FROM medium ORDER BY id")?;
    let mut media = media.query([])?;
    let mut albums = db.prepare("SELECT id, main_edition, last_edition FROM album ORDER BY id")?;
    let mut albums = albums.query([])?;
    let mut discs = expected.discs.iter();
    let mut next_track = 1_i64;
    let (mut album, mut last_edition, mut edition_before) = (0_i64, 0_i64, 0_i64);

    let sql = "SELECT id, album, discs, tracks FROM edition ORDER BY id";
    each(db, sql, |edition| {
        let id: i64 = edition.get(0)?;
        if id > last_edition {
            if edition_before != last_edition {
                return wrong(format!("album {album} misses its last edition"));
            }
            let Some(row) = albums.next()? else {
                return wrong(format!("edition {id} comes after the last album"));
            };
            album = row.get(0)?;
            last_edition = row.get(2)?;
            if row.get::<_, i64>(1)? != id {
                return wrong(format!("album {album} does not start at edition {id}"));
            }
        }
        if edition.get::<_, i64>(1)? != album {
            return wrong(format!("edition {id} is not with its album"));
        }
        edition_before = id;
        let (mut last_disc, mut tracks_here) = (-1_i64, 0);
        for _ in 0..edition.get::<_, i64>(2)? {
            let Some(medium) = media.next()? else {
                return wrong(format!("edition {id} misses a disc"));
            };
            let start: i64 = medium.get(0)?;
            let disc: i64 = medium.get(1)?;
            let count: i64 = medium.get(2)?;
            if start != next_track || count < 1 || tracks_here == 0 && start != id {
                return wrong(format!("disc {start} does not follow the track before it"));
            }
            if disc <= last_disc {
                return wrong(format!("the discs of edition {id} are not in order"));
            }
            last_disc = disc;
            let (mut first, mut last) = (None, -1_i64);
            for _ in 0..count {
                let Some(track) = tracks.next()? else {
                    return wrong(format!("disc {start} misses a track"));
                };
                let position: i64 = track.get(0)?;
                if position <= last {
                    return wrong(format!("the positions of disc {start} are not in order"));
                }
                first.get_or_insert(position);
                last = position;
            }
            let found = (first, count);
            let wanted = (discs.next()).map(|d| (Some(d.first_position.into()), d.tracks.into()));
            if wanted != Some(found) {
                return wrong(format!("disc {start} is not as in the export"));
            }
            next_track += count;
            tracks_here += count;
        }
        if tracks_here != edition.get::<_, i64>(3)? {
            return wrong(format!("edition {id} counts its tracks wrongly"));
        }
        Ok(())
    })?;
    if edition_before != last_edition || albums.next()?.is_some() {
        return wrong("the last album misses its editions".to_string());
    }
    if media.next()?.is_some() || tracks.next()?.is_some() || discs.next().is_some() {
        return wrong("a disc or a track belongs to no edition".to_string());
    }
    Ok(())
}

/// Every track is the home of its recording or one of its appearances, once.
fn appearances(db: &Connection) -> Result<()> {
    let mut recording_of = Vec::new();
    each(db, "SELECT recording FROM track ORDER BY id", |row| {
        recording_of.push(row.get::<_, u32>(0)?);
        Ok(())
    })?;
    let mut listed = 0;
    let mut is_of = |recording: u32, track: usize| {
        listed += 1;
        if recording_of[track - 1] != recording {
            return wrong(format!("track {track} is not of recording {recording}"));
        }
        Ok(())
    };
    each(db, "SELECT recording, track FROM appearance", |row| {
        is_of(row.get(0)?, row.get(1)?)
    })?;
    each(
        db,
        "SELECT id, home FROM recording WHERE home IS NOT NULL",
        |row| is_of(row.get(0)?, row.get(1)?),
    )?;
    if listed != recording_of.len() {
        return wrong(format!(
            "{listed} of {} tracks are listed",
            recording_of.len()
        ));
    }
    let homeless = "SELECT count(*) FROM appearance a JOIN recording r ON r.id = a.recording
                    WHERE r.home IS NULL OR r.home = a.track";
    none(db, homeless, || "an appearance is its own home".to_string())
}
