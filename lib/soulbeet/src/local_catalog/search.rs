//! Finds the rows for typed words: the best known that hold them all, then a rerank of those.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use itertools::Itertools;
use shared::metadata::{CatalogAlbum, CatalogArtist, CatalogTrack};
use shared::search_norm::{is_karaoke_or_tribute_artist, search_text};
use sqlx::{FromRow, SqliteConnection};

use super::asked::{
    all_of, any_of, is_short, is_version_word, quoted, start_of, Asked, Left, Typed,
};
use super::rank::{best_first, select_albums, select_songs, Album, Pick, Title, Version};
use super::rows::{self, Codes, TypedNames};
use super::schema::{decode_date, INDEXED_START};
use super::spelling;

/// Rows that are read and ranked, the best known of those that match.
const CANDIDATES: usize = 400;
/// Matches among which a little known row is looked for whose title was typed out.
const DEEP: usize = 20_000;
const DEEP_CANDIDATES: usize = 200;
/// Letters that a title may have beyond the typed ones, for signs and "(Remastered 2009)".
const TITLE_SLACK: usize = 20;
/// Songs that have words with one start, from which on it takes long to go through them all.
const MANY_COMPLETIONS: i64 = 20_000;
/// Words that are looked for instead, the most common ones with that start.
const COMPLETIONS: usize = 200;
/// Other spellings that are compared for one search.
const SPELLINGS: usize = 12;
/// What each mistake counts that was made if a row is what was meant.
const MISTAKE: f64 = -4.0;
/// What it counts that a row has the words as they were typed.
const AS_TYPED: f64 = 4.0;
/// The score of a row from which on nobody meant another.
const WELL_KNOWN: f64 = 0.0;
/// Up to so many words, rows with all but one of them are looked for.
const LEFT_OUT_OF: usize = 8;
/// No further way to find rows is tried after this long.
const PATIENCE: Duration = Duration::from_millis(700);
/// Releases of a song among which the one is looked for that was typed.
const PLACES: i64 = 40;
const EDITIONS: i64 = 300;
/// Songs that speak for their artists and albums when no name holds the words.
const SPEAKING_SONGS: usize = 5;
/// Songs among which those are chosen.
const HEARD_SONGS: usize = 20;

/// One kind of rows for a search.
#[derive(Debug, Clone, PartialEq)]
pub struct Found<T> {
    pub rows: Vec<T>,
    /// Other words that were looked for as well, when nothing holds the typed ones or only little
    /// known rows do. Rows with the typed ones are there too and may come first.
    pub respelled: Option<String>,
    /// No row has the version or the edition that was asked for, like "live" or "deluxe".
    pub lacks_version: bool,
    /// Each row misses one of the words.
    pub is_partial: bool,
}

impl<T> Found<T> {
    pub(super) fn nothing() -> Self {
        Self {
            rows: Vec::new(),
            respelled: None,
            lacks_version: false,
            is_partial: false,
        }
    }

    /// Another catalog may well have what was meant.
    pub fn is_weak(&self) -> bool {
        self.rows.is_empty() || self.respelled.is_some() || self.lacks_version || self.is_partial
    }

    fn with<U>(self, rows: Vec<U>) -> Found<U> {
        Found {
            rows,
            respelled: self.respelled,
            lacks_version: self.lacks_version,
            is_partial: self.is_partial,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Table {
    Artists,
    Albums,
    Songs,
}

impl Table {
    fn name(self) -> &'static str {
        match self {
            Self::Artists => "artist",
            Self::Albums => "album",
            Self::Songs => "recording",
        }
    }
}

/// How far a search goes when no row holds every word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Effort {
    Strict,
    Full,
}

struct Candidates {
    ids: Vec<i64>,
    /// More rows hold the words.
    has_more: bool,
}

/// A row with the words that it holds, which are other ones after a correction.
struct Row {
    asked: Arc<Asked>,
    pick: Pick,
}

/// A song on the track it is shown with.
type Place = (i64, Option<i64>);

pub struct Search<'a> {
    pub db: &'a mut SqliteConnection,
    pub codes: &'a Codes,
    pub started: Instant,
}

impl Search<'_> {
    fn has_time(&self) -> bool {
        self.started.elapsed() < PATIENCE
    }

    /// The best known rows for an FTS5 expression.
    async fn matches(&mut self, table: Table, expression: &str) -> sqlx::Result<Vec<i64>> {
        let name = table.name();
        let sql =
            format!("SELECT rowid FROM {name}_fts WHERE {name}_fts MATCH ? ORDER BY rowid LIMIT ?");
        let ids = sqlx::query_scalar(&sql).bind(expression);
        ids.bind(CANDIDATES as i64).fetch_all(&mut *self.db).await
    }

    /// The expression for any word that starts with `start`.
    async fn completed(&mut self, table: Table, start: &str) -> sqlx::Result<String> {
        if table == Table::Songs && start.chars().count() > INDEXED_START {
            let words = spelling::starting_with(self.db, start).await?;
            if words.iter().map(|(_, weight)| weight).sum::<i64>() > MANY_COMPLETIONS {
                let words = words.iter().take(COMPLETIONS);
                return Ok(any_of(words.map(|(word, _)| word.as_str())));
            }
        }
        Ok(start_of(start))
    }

    /// Rows with every word, the last one perhaps unfinished, and rows without the words for a
    /// version when that leaves fewer than `wanted`.
    async fn strict(
        &mut self,
        table: Table,
        asked: &Asked,
        wanted: usize,
    ) -> sqlx::Result<Candidates> {
        let mut ids = self.matches(table, &all_of(asked.sought())).await?;
        let has_more = ids.len() == CANDIDATES;
        // "Live Forever" is no artist named "Forever".
        let core = asked.without_version().filter(|_| table != Table::Artists);
        // "come as you a" is in the words of few songs, and of others than are meant.
        if ids.len() < wanted || asked.words.len() > 1 {
            if let Some((finished, start)) = asked.unfinished() {
                let mut parts: Vec<String> = finished.into_iter().map(quoted).collect();
                if let Some(start) = start {
                    parts.push(self.completed(table, start).await?);
                }
                ids.extend(self.matches(table, &parts.join(" AND ")).await?);
            }
        }
        if let Some(core) = core.filter(|_| ids.len() < wanted) {
            ids.extend(self.matches(table, &all_of(core)).await?);
        }
        if table == Table::Artists {
            let named = rows::artists_named(self.db, &asked.text()).await?;
            ids.extend(named.iter().map(|(id, _)| id));
        }
        let ids = ids.into_iter().unique().collect();
        Ok(Candidates { ids, has_more })
    }

    /// The best rows for the typed words. When those are little known, and few or no title or name
    /// that was typed out, also the ones for what may have been meant, if that is all of a title
    /// or a name and better known by far.
    async fn best(
        &mut self,
        table: Table,
        asked: &Asked,
        limit: usize,
        effort: Effort,
    ) -> sqlx::Result<Vec<Row>> {
        let found = self.strict(table, asked, limit).await?;
        let typed = self.ranked(table, asked, &found, limit).await?;
        let best = typed.first().map(|pick| pick.fit.score);
        // Words that are strewn over many rows may still be mistyped.
        let is_title = typed.first().is_some_and(|pick| pick.fit.is_exact);
        let mut rows = rows_of(asked, typed);
        let is_enough = match best {
            None => effort == Effort::Strict,
            Some(best) => best > WELL_KNOWN || (is_title && found.ids.len() > limit / 2),
        };
        if is_enough || !self.has_time() {
            return Ok(rows);
        }
        let Some((meant, handicap)) = self.meant(table, asked).await? else {
            return Ok(rows);
        };
        let found = self.strict(table, &meant, limit).await?;
        let mut others = self.ranked(table, &meant, &found, limit).await?;
        others.retain(|other| rows.iter().all(|row| row.pick.id != other.id));
        others.truncate(limit - rows.len());
        for other in &mut others {
            other.fit.score += handicap;
        }
        let is_meant = |other: &Pick| match best {
            None => true,
            Some(best) => other.fit.is_exact && other.fit.score > best,
        };
        if others.first().is_some_and(is_meant) {
            for row in &mut rows {
                row.pick.fit.score += AS_TYPED;
            }
            rows.extend(rows_of(&meant, others));
            rows.sort_by(|a, b| b.pick.fit.score.total_cmp(&a.pick.fit.score));
        }
        Ok(rows)
    }

    /// The words with the likeliest mistakes put right, and what those count. Each word may stand
    /// for a more common one near it, and the row that is then the best says for which.
    async fn meant(&mut self, table: Table, asked: &Asked) -> sqlx::Result<Option<(Asked, f64)>> {
        let core = asked.without_version().unwrap_or_else(|| asked.sought());
        let mut near = HashMap::new();
        for word in core.iter().filter(|word| spelling::can_be_checked(word)) {
            let words = spelling::near(self.db, word).await?;
            near.extend((!words.is_empty()).then_some((*word, words)));
        }
        if near.is_empty() {
            return Ok(None);
        }
        let last = asked.words.last().filter(|_| asked.is_open);
        let mut parts = Vec::new();
        for word in core {
            let others = near.get(word).into_iter().flatten();
            let others = others.map(|(other, _)| other.as_str());
            let mut part = any_of(std::iter::once(word).chain(others));
            if last.is_some_and(|last| last == word) && !is_short(word) {
                part = format!("({part} OR {})", self.completed(table, word).await?);
            }
            parts.push(part);
        }
        let ids = self.matches(table, &parts.join(" AND ")).await?;

        let mut spellings: Vec<(Asked, usize, Candidates)> = Vec::new();
        for (id, text) in self.texts(table, &ids).await? {
            let (other, mistakes) = asked.respelled(&text, &near);
            if mistakes == 0 {
                continue;
            }
            let known = spellings.iter().position(|(known, ..)| *known == other);
            if let Some(known) = known {
                spellings[known].2.ids.push(id);
            } else if spellings.len() < SPELLINGS {
                let (ids, has_more) = (vec![id], false);
                spellings.push((other, mistakes, Candidates { ids, has_more }));
            }
        }
        let mut best: Option<(f64, Asked, f64)> = None;
        for (other, mistakes, found) in spellings {
            let handicap = MISTAKE * mistakes as f64;
            let picks = self.ranked(table, &other, &found, 1).await?;
            let Some(score) = picks.first().map(|pick| pick.fit.score + handicap) else {
                continue;
            };
            if best.as_ref().is_none_or(|(best, ..)| score > *best) {
                best = Some((score, other, handicap));
            }
        }
        Ok(best.map(|(_, other, handicap)| (other, handicap)))
    }

    /// The words of the names and titles of each row.
    async fn texts(&mut self, table: Table, ids: &[i64]) -> sqlx::Result<Vec<(i64, String)>> {
        let names = TypedNames::new();
        Ok(match table {
            Table::Artists => {
                let names = rows::artist_names(self.db, ids).await?;
                let text = |(id, name): (i64, String)| (id, search_text(&name));
                names.into_iter().map(text).collect()
            }
            Table::Albums => {
                let albums = rows::albums(self.db, self.codes, &names, ids).await?;
                albums
                    .iter()
                    .map(|album| (album.id, album.text()))
                    .collect()
            }
            Table::Songs => {
                let songs = rows::songs(self.db, &names, ids).await?;
                songs.iter().map(|song| (song.id, song.text())).collect()
            }
        })
    }

    /// Songs that have all but one of the words.
    async fn partly(&mut self, asked: &Asked, limit: usize) -> sqlx::Result<Vec<Row>> {
        let core = asked.without_version().unwrap_or_else(|| asked.sought());
        if !(3..=LEFT_OUT_OF).contains(&core.len()) || !self.has_time() {
            return Ok(Vec::new());
        }
        let without = |left_out| {
            let kept = core
                .iter()
                .enumerate()
                .filter(move |(at, _)| *at != left_out);
            format!("({})", all_of(kept.map(|(_, word)| *word)))
        };
        let expression = (0..core.len()).map(without).join(" OR ");
        let ids = self.matches(Table::Songs, &expression).await?;
        let has_more = ids.len() == CANDIDATES;
        let found = Candidates { ids, has_more };
        let picks = self.ranked(Table::Songs, asked, &found, limit).await?;
        Ok(rows_of(asked, picks))
    }

    /// Rows further down whose title was typed out, which common words bury.
    async fn deep(&mut self, table: Table, asked: &Asked) -> sqlx::Result<Vec<i64>> {
        let name = table.name();
        let sql = format!(
            "SELECT r.id, r.title FROM
               (SELECT rowid AS id FROM {name}_fts WHERE {name}_fts MATCH ? ORDER BY rowid LIMIT ?) f
               CROSS JOIN {name} r ON r.id = f.id WHERE length(r.title) <= ?"
        );
        let longest = asked.text().chars().count() + TITLE_SLACK;
        let rows = sqlx::query_as::<_, (i64, String)>(&sql)
            .bind(all_of(asked.sought()))
            .bind(DEEP as i64)
            .bind(longest as i64);
        let rows = rows.fetch_all(&mut *self.db).await?;
        let typed_out = rows.into_iter().filter_map(|(id, title)| {
            let mut left = asked.left();
            let title = Title::of_song(&title).take(&mut left);
            (title == Typed::Whole).then_some((left.count(), id))
        });
        let best = typed_out.sorted_unstable().take(DEEP_CANDIDATES);
        Ok(best.map(|(_, id)| id).collect())
    }

    async fn ranked(
        &mut self,
        table: Table,
        asked: &Asked,
        found: &Candidates,
        limit: usize,
    ) -> sqlx::Result<Vec<Pick>> {
        if table == Table::Artists {
            return self.ranked_artists(asked, &found.ids, limit).await;
        }
        let names = rows::typed_names(self.db, &asked.possible_names()).await?;
        let picks = self
            .selected(table, asked, &names, &found.ids, limit)
            .await?;
        let is_settled = !found.has_more || picks.iter().any(|pick| pick.fit.is_exact);
        if is_settled || !self.has_time() {
            return Ok(picks);
        }
        let deep = self.deep(table, asked).await?;
        let ids: Vec<i64> = found.ids.iter().copied().chain(deep).collect();
        self.selected(table, asked, &names, &ids, limit).await
    }

    async fn selected(
        &mut self,
        table: Table,
        asked: &Asked,
        names: &TypedNames,
        ids: &[i64],
        limit: usize,
    ) -> sqlx::Result<Vec<Pick>> {
        if table == Table::Albums {
            let albums = rows::albums(self.db, self.codes, names, ids).await?;
            return Ok(select_albums(asked, &albums, limit));
        }
        let mut songs = rows::songs(self.db, names, ids).await?;
        let picks = select_songs(asked, &songs, limit);
        // The plain recording of the first song may be too little known to be among them.
        let first = picks.first().filter(|_| ids.len() >= CANDIDATES);
        let first = first.filter(|pick| pick.fit.version != Version::Found);
        let first = first.and_then(|pick| songs.iter().find(|song| song.id == pick.id));
        let Some(first) = first.filter(|song| !song.is_plain()) else {
            return Ok(picks);
        };
        let text = first.plain_text();
        let mut more = self.matches(table, &all_of(text.split(' '))).await?;
        more.retain(|id| !ids.contains(id));
        songs.extend(rows::songs(self.db, names, &more).await?);
        Ok(select_songs(asked, &songs, limit))
    }

    /// Songs with where to show them, best first.
    async fn songs(
        &mut self,
        asked: &Asked,
        among: usize,
        limit: usize,
        effort: Effort,
    ) -> sqlx::Result<Found<Place>> {
        let mut rows = self.best(Table::Songs, asked, among, effort).await?;
        let mut is_partial = false;
        // None has the typed words, and those that were tried instead are no title and no name.
        let is_guess = |row: &Row| *row.asked != *asked && !row.pick.fit.is_exact;
        if effort == Effort::Full && rows.first().is_none_or(is_guess) {
            let partly = self.partly(asked, among).await?;
            let score = |rows: &[Row]| rows.first().map(|row| row.pick.fit.score);
            is_partial = score(&partly) > score(&rows);
            if is_partial {
                rows = partly;
            }
        }
        rows.truncate(limit);
        let mut places = Vec::with_capacity(rows.len());
        let mut lacks_version = !rows.is_empty();
        for Row { asked, pick } in &rows {
            let (track, lacks) = self.place(asked, pick).await?;
            lacks_version &= lacks;
            places.push((pick.id, track));
        }
        Ok(Found {
            is_partial,
            respelled: respelled(asked, &rows),
            rows: places,
            lacks_version,
        })
    }

    /// The track to show a song with: its home, or one on the album or edition that was typed.
    /// And whether it still lacks a version or an edition that was asked for.
    async fn place(&mut self, asked: &Asked, pick: &Pick) -> sqlx::Result<(Option<i64>, bool)> {
        #[derive(FromRow)]
        struct Row {
            track: i64,
            title: Option<String>,
            album: String,
            edition: Option<String>,
            note: Option<String>,
            date: Option<i64>,
        }
        let sql = "SELECT t.id AS track, t.title, a.title AS album, e.title AS edition, e.note,
                          e.date
                     FROM (SELECT home AS id, 0 AS at FROM recording WHERE id = ?1 AND home NOT NULL
                           UNION ALL
                           SELECT * FROM (SELECT track, 1 FROM appearance WHERE recording = ?1
                                           ORDER BY track LIMIT ?2)) p
                     JOIN track t ON t.id = p.id
                     JOIN edition e ON e.id = (SELECT max(id) FROM edition WHERE id <= t.id)
                     JOIN album a ON a.id = e.album ORDER BY p.at, t.id";
        let lacks = |left: &Left| {
            pick.fit.version == Version::Missing
                || left.words.iter().any(|word| is_version_word(word))
        };
        // What the album takes was typed as well, and another album may take more.
        let left = asked.left_of(&pick.fit.left);
        if left.count() == 0 {
            let home = sqlx::query_scalar("SELECT home FROM recording WHERE id = ?");
            let home = home.bind(pick.id).fetch_one(&mut *self.db).await?;
            return Ok((home, lacks(&left)));
        }
        let rows = sqlx::query_as::<_, Row>(sql).bind(pick.id).bind(PLACES);
        let places = rows.fetch_all(&mut *self.db).await?.into_iter().map(|row| {
            let mut left = left.clone();
            take_edition(
                &mut left,
                &row.album,
                [&row.edition, &row.note, &row.title],
                row.date,
            );
            (row.track, left)
        });
        let best = places.min_by_key(|(_, left)| left.count());
        Ok(match best {
            Some((track, left)) => (Some(track), lacks(&left)),
            None => (None, lacks(&left)),
        })
    }

    /// The edition of an album that was asked for, else its main one, and whether an edition
    /// or a version was asked for that it is not.
    async fn edition(&mut self, asked: &Asked, pick: &Pick) -> sqlx::Result<(i64, bool)> {
        #[derive(FromRow)]
        struct Row {
            id: i64,
            title: Option<String>,
            note: Option<String>,
            date: Option<i64>,
        }
        let sql = "SELECT e.id, e.title, e.note, e.date FROM album a JOIN edition e
                       ON e.id BETWEEN a.main_edition AND a.last_edition
                    WHERE a.id = ? ORDER BY e.id LIMIT ?";
        let limit = if pick.fit.left.is_empty() {
            1
        } else {
            EDITIONS
        };
        let rows = sqlx::query_as::<_, Row>(sql).bind(pick.id).bind(limit);
        let rows = rows.fetch_all(&mut *self.db).await?;
        let editions = rows.into_iter().map(|row| {
            let mut left = asked.left_of(&pick.fit.left);
            take_edition(&mut left, "", [&row.title, &row.note, &None], row.date);
            (row.id, left)
        });
        let best = editions.min_by_key(|(_, left)| left.count());
        let (id, left) = best.ok_or(sqlx::Error::RowNotFound)?;
        Ok((id, left.words.iter().any(|word| is_version_word(word))))
    }

    pub async fn tracks(
        &mut self,
        asked: &Asked,
        limit: usize,
    ) -> sqlx::Result<Found<CatalogTrack>> {
        let found = self.songs(asked, limit, limit, Effort::Full).await?;
        let rows = rows::tracks(self.db, &found.rows).await?;
        Ok(found.with(rows))
    }

    pub async fn albums(
        &mut self,
        asked: &Asked,
        limit: usize,
    ) -> sqlx::Result<Found<CatalogAlbum>> {
        for effort in [Effort::Strict, Effort::Full] {
            let found = self.best(Table::Albums, asked, limit, effort).await?;
            if !found.is_empty() {
                let mut editions = Vec::with_capacity(found.len());
                let mut lacks_version = true;
                for Row { asked, pick } in &found {
                    let (edition, lacks) = self.edition(asked, pick).await?;
                    lacks_version &= lacks;
                    editions.push(edition);
                }
                return Ok(Found {
                    rows: rows::editions(self.db, self.codes, &editions).await?,
                    respelled: respelled(asked, &found),
                    lacks_version,
                    is_partial: false,
                });
            }
            let songs = self
                .songs(asked, HEARD_SONGS, SPEAKING_SONGS, effort)
                .await?;
            if !songs.rows.is_empty() {
                let tracks: Vec<i64> = songs.rows.iter().filter_map(|(_, track)| *track).collect();
                let mut editions = rows::main_editions(self.db, &tracks).await?;
                editions.truncate(limit);
                let rows = rows::editions(self.db, self.codes, &editions).await?;
                return Ok(songs.with(rows));
            }
        }
        Ok(Found::nothing())
    }

    pub async fn artists(
        &mut self,
        asked: &Asked,
        limit: usize,
    ) -> sqlx::Result<Found<CatalogArtist>> {
        for effort in [Effort::Strict, Effort::Full] {
            let found = self.best(Table::Artists, asked, limit, effort).await?;
            if !found.is_empty() {
                let ids: Vec<i64> = found.iter().map(|row| row.pick.id).collect();
                return Ok(Found {
                    rows: rows::artists(self.db, &ids).await?,
                    respelled: respelled(asked, &found),
                    lacks_version: false,
                    is_partial: false,
                });
            }
            let songs = self
                .songs(asked, HEARD_SONGS, SPEAKING_SONGS, effort)
                .await?;
            if !songs.rows.is_empty() {
                let ids: Vec<i64> = songs.rows.iter().map(|(song, _)| *song).collect();
                let mut artists = rows::artists_of_songs(self.db, &ids).await?;
                artists.truncate(limit.min(SPEAKING_SONGS));
                let rows = rows::artists(self.db, &artists).await?;
                return Ok(Found {
                    lacks_version: false,
                    ..songs.with(rows)
                });
            }
        }
        Ok(Found::nothing())
    }

    /// Those with exactly the typed name first.
    async fn ranked_artists(
        &mut self,
        asked: &Asked,
        ids: &[i64],
        limit: usize,
    ) -> sqlx::Result<Vec<Pick>> {
        const OWN_NAME: f64 = 8.0;
        const OTHER_NAME: f64 = 6.0;
        const WHOLE_NAME: f64 = 2.0;
        let named = rows::artists_named(self.db, &asked.text()).await?;
        // Whether it is their own name.
        let named: HashMap<i64, bool> = named.into_iter().collect();
        let rows = rows::artist_names(self.db, ids).await?;
        let picks = rows.into_iter().filter_map(|(id, name)| {
            let mut left = asked.left();
            let typed = left.take(&search_text(&name));
            let is_exact = named.contains_key(&id) || left.count() == 0;
            if is_karaoke_or_tribute_artist(&name) && !is_exact {
                return None;
            }
            let points = match (named.get(&id), typed) {
                (Some(true), _) => OWN_NAME,
                (Some(false), _) => OTHER_NAME,
                (None, Typed::Whole) => WHOLE_NAME,
                _ => 0.0,
            };
            Some(Pick::of_artist(id, points, is_exact))
        });
        let mut picks: Vec<Pick> = picks.collect();
        best_first(&mut picks);
        picks.truncate(limit);
        Ok(picks)
    }

    /// The best known album for which `misses` is lowest. None of it is for another album.
    pub async fn album_named(
        &mut self,
        asked: &Asked,
        misses: impl Fn(&Album) -> Option<u32>,
    ) -> sqlx::Result<Option<i64>> {
        let found = self.strict(Table::Albums, asked, 1).await?;
        let albums = rows::albums(self.db, self.codes, &TypedNames::new(), &found.ids).await?;
        let named = albums
            .iter()
            .filter_map(|album| Some((misses(album)?, album.id)));
        Ok(named.min().map(|(_, id)| id))
    }
}

fn rows_of(asked: &Asked, picks: Vec<Pick>) -> Vec<Row> {
    let asked = Arc::new(asked.clone());
    let row = |pick| Row {
        asked: asked.clone(),
        pick,
    };
    picks.into_iter().map(row).collect()
}

/// The other words that some of `rows` hold.
fn respelled(asked: &Asked, rows: &[Row]) -> Option<String> {
    let other = rows.iter().find(|row| *row.asked != *asked)?;
    Some(other.asked.text())
}

/// Accounts for the words that an edition has: in its titles, its note and its year.
fn take_edition(left: &mut Left, album: &str, texts: [&Option<String>; 3], date: Option<i64>) {
    left.take(&search_text(album));
    for text in texts.into_iter().flatten() {
        left.take(&search_text(text));
    }
    if let Some(date) = date.map(decode_date) {
        left.take(&date[..4]);
    }
}
