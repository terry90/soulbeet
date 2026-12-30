//! Finds the rows for typed words: the best known that hold them all, then a rerank of those.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use itertools::Itertools;
use shared::metadata::{CatalogAlbum, CatalogArtist, CatalogTrack};
use shared::search_norm::{is_karaoke_or_tribute_artist, search_text};
use sqlx::{FromRow, SqliteConnection};

use super::asked::{all_of, is_version_word, Asked, Left, Typed};
use super::rank::{select_albums, select_songs, Album, Pick, Title, Version};
use super::rows::{self, json_list, Codes, TypedNames};
use super::schema::decode_date;
use super::spelling;

/// Rows that are read and ranked, the best known of those that match.
const CANDIDATES: usize = 400;
/// Matches among which a little known row is looked for whose title was typed out.
const DEEP: usize = 20_000;
const DEEP_CANDIDATES: usize = 200;
/// Letters that a title may have beyond the typed ones, for signs and "(Remastered 2009)".
const TITLE_SLACK: usize = 20;
/// Spellings that are tried for one search.
const SPELLINGS: usize = 12;
/// Words that can be misspelled at the same time.
const MISSPELLED: usize = 3;
/// Up to so many words, rows with all but one of them are looked for.
const LEFT_OUT_OF: usize = 8;
/// No further way to find rows is tried after this long.
const PATIENCE: Duration = Duration::from_millis(700);
/// Releases of a song among which the one is looked for that was typed.
const PLACES: i64 = 40;
const EDITIONS: i64 = 300;
/// Songs that speak for their artists and albums when no name holds the words.
const SPEAKING_SONGS: usize = 5;

/// One kind of rows for a search.
#[derive(Debug, Clone, PartialEq)]
pub struct Found<T> {
    pub rows: Vec<T>,
    /// The words that were looked for instead, when nothing holds the typed ones.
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
    /// The words the rows hold, which are other ones after a correction.
    asked: Asked,
    ids: Vec<i64>,
    /// More rows hold the words.
    has_more: bool,
    is_respelled: bool,
    is_partial: bool,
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

    /// Rows with every word, the last one perhaps unfinished, and rows without the words for a
    /// version when that leaves fewer than `wanted`.
    async fn strict(
        &mut self,
        table: Table,
        asked: &Asked,
        wanted: usize,
    ) -> sqlx::Result<(Vec<i64>, bool)> {
        let mut ids = self.matches(table, &all_of(asked.sought())).await?;
        let has_more = ids.len() == CANDIDATES;
        // "Live Forever" is no artist named "Forever".
        let core = asked.without_version().filter(|_| table != Table::Artists);
        // "come as you a" is in the words of few songs, and of others than are meant.
        if ids.len() < wanted || asked.words.len() > 1 {
            if let Some(expression) = asked.unfinished() {
                ids.extend(self.matches(table, &expression).await?);
            }
        }
        if let Some(core) = core.filter(|_| ids.len() < wanted) {
            ids.extend(self.matches(table, &all_of(core)).await?);
        }
        Ok((ids.into_iter().unique().collect(), has_more))
    }

    async fn candidates(
        &mut self,
        table: Table,
        asked: &Asked,
        wanted: usize,
        effort: Effort,
    ) -> sqlx::Result<Candidates> {
        let (ids, has_more) = self.strict(table, asked, wanted).await?;
        let mut found = Candidates {
            asked: asked.clone(),
            ids,
            has_more,
            is_respelled: false,
            is_partial: false,
        };
        if !found.ids.is_empty() || effort == Effort::Strict {
            return Ok(found);
        }
        if let Some((asked, ids)) = self.respelled(table, asked).await? {
            return Ok(Candidates {
                asked,
                ids,
                is_respelled: true,
                ..found
            });
        }
        let core = asked.without_version().unwrap_or_else(|| asked.sought());
        if (3..=LEFT_OUT_OF).contains(&core.len()) && self.has_time() {
            let without = |left_out| {
                let kept = core
                    .iter()
                    .enumerate()
                    .filter(move |(at, _)| *at != left_out);
                format!("({})", all_of(kept.map(|(_, word)| *word)))
            };
            let expression = (0..core.len()).map(without).join(" OR ");
            found.ids = self.matches(table, &expression).await?;
            found.is_partial = !found.ids.is_empty();
        }
        Ok(found)
    }

    /// The likeliest other spelling that finds something.
    async fn respelled(
        &mut self,
        table: Table,
        asked: &Asked,
    ) -> sqlx::Result<Option<(Asked, Vec<i64>)>> {
        let core = asked.without_version().unwrap_or_else(|| asked.sought());
        let checked = core
            .into_iter()
            .filter(|word| spelling::can_be_checked(word));
        let checked: Vec<&str> = checked.collect();
        let weights = spelling::weights(self.db, &checked).await?;
        let unknown = checked.iter().filter(|word| !weights.contains_key(**word));
        let unknown: Vec<&str> = unknown.copied().collect();
        if unknown.len() > MISSPELLED {
            return Ok(None);
        }

        let mut meant = HashMap::new();
        let suspects = if unknown.is_empty() {
            &checked
        } else {
            &unknown
        };
        for word in suspects {
            meant.insert(*word, spelling::meant(self.db, word).await?);
        }
        // Words that nothing holds must all be other ones. Of known ones the odd one out is
        // where a common word is only a mistake away.
        let mut tries: Vec<(f64, Vec<(&str, String)>)> = Vec::new();
        if unknown.is_empty() {
            for (word, others) in &meant {
                let own = (weights[*word] as f64).ln();
                let gains = others
                    .iter()
                    .map(|(other, likely)| (likely - own, vec![(*word, other.clone())]));
                tries.extend(gains);
            }
        } else {
            tries.push((0.0, Vec::new()));
            for word in &unknown {
                let mut options = meant.remove(word).unwrap_or_default();
                if asked.is_open && asked.words.last().is_some_and(|last| last == word) {
                    // It may just be unfinished.
                    options.push((word.to_string(), 0.0));
                }
                let longer = tries.iter().flat_map(|(sum, so_far)| {
                    options.iter().map(move |(other, likely)| {
                        let mut words = so_far.clone();
                        words.push((*word, other.clone()));
                        (sum + likely, words)
                    })
                });
                tries = longer.collect();
            }
        }
        tries.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));

        for (_, changes) in tries.into_iter().take(SPELLINGS) {
            if !self.has_time() {
                break;
            }
            let mut other = asked.clone();
            for (word, meant) in &changes {
                let same = other.words.iter_mut().filter(|own| own == word);
                same.for_each(|own| *own = meant.clone());
            }
            if other == *asked {
                continue;
            }
            // `wanted` of one: a spelling counts as soon as it finds anything.
            let (ids, _) = self.strict(table, &other, 1).await?;
            if !ids.is_empty() {
                return Ok(Some((other, ids)));
            }
        }
        Ok(None)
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

    async fn ranked_songs(&mut self, found: &Candidates, limit: usize) -> sqlx::Result<Vec<Pick>> {
        let names = rows::typed_names(self.db, &found.asked.possible_names()).await?;
        let mut songs = rows::songs(self.db, &names, &found.ids).await?;
        let picks = select_songs(&found.asked, &songs, limit);
        if self.is_settled(found, &picks) {
            return Ok(picks);
        }
        let deep = self.deep(Table::Songs, &found.asked).await?;
        songs.extend(rows::songs(self.db, &names, &deep).await?);
        Ok(select_songs(&found.asked, &songs, limit))
    }

    async fn ranked_albums(&mut self, found: &Candidates, limit: usize) -> sqlx::Result<Vec<Pick>> {
        let names = rows::typed_names(self.db, &found.asked.possible_names()).await?;
        let mut albums = rows::albums(self.db, self.codes, &names, &found.ids).await?;
        let picks = select_albums(&found.asked, &albums, limit);
        if self.is_settled(found, &picks) {
            return Ok(picks);
        }
        let deep = self.deep(Table::Albums, &found.asked).await?;
        albums.extend(rows::albums(self.db, self.codes, &names, &deep).await?);
        Ok(select_albums(&found.asked, &albums, limit))
    }

    fn is_settled(&self, found: &Candidates, picks: &[Pick]) -> bool {
        !found.has_more || picks.iter().any(|pick| pick.fit.is_exact) || !self.has_time()
    }

    /// Songs with where to show them, best first.
    async fn songs(
        &mut self,
        asked: &Asked,
        limit: usize,
        effort: Effort,
    ) -> sqlx::Result<Found<Place>> {
        let found = self.candidates(Table::Songs, asked, limit, effort).await?;
        let picks = self.ranked_songs(&found, limit).await?;
        let mut places = Vec::with_capacity(picks.len());
        let mut lacks_version = !picks.is_empty();
        for pick in picks {
            let (track, lacks) = self.place(&found.asked, &pick).await?;
            lacks_version &= lacks;
            places.push((pick.id, track));
        }
        Ok(Found {
            rows: places,
            respelled: found.is_respelled.then(|| found.asked.text()),
            lacks_version,
            is_partial: found.is_partial,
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
        let found = self.songs(asked, limit, Effort::Full).await?;
        let rows = rows::tracks(self.db, &found.rows).await?;
        Ok(found.with(rows))
    }

    pub async fn albums(
        &mut self,
        asked: &Asked,
        limit: usize,
    ) -> sqlx::Result<Found<CatalogAlbum>> {
        for effort in [Effort::Strict, Effort::Full] {
            let found = self.candidates(Table::Albums, asked, limit, effort).await?;
            if !found.is_partial && !found.ids.is_empty() {
                let picks = self.ranked_albums(&found, limit).await?;
                let mut editions = Vec::with_capacity(picks.len());
                let mut lacks_version = !picks.is_empty();
                for pick in picks {
                    let (edition, lacks) = self.edition(&found.asked, &pick).await?;
                    lacks_version &= lacks;
                    editions.push(edition);
                }
                return Ok(Found {
                    rows: rows::editions(self.db, self.codes, &editions).await?,
                    respelled: found.is_respelled.then(|| found.asked.text()),
                    lacks_version,
                    is_partial: false,
                });
            }
            let songs = self.songs(asked, SPEAKING_SONGS, effort).await?;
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
            let mut found = self
                .candidates(Table::Artists, asked, limit, effort)
                .await?;
            let named = rows::artists_named(self.db, &found.asked.text()).await?;
            if !found.is_partial && !(found.ids.is_empty() && named.is_empty()) {
                found.ids.extend(named.iter().map(|(id, _)| id));
                let ids = self.ranked_artists(&found, &named, limit).await?;
                return Ok(Found {
                    rows: rows::artists(self.db, &ids).await?,
                    respelled: found.is_respelled.then(|| found.asked.text()),
                    lacks_version: false,
                    is_partial: false,
                });
            }
            let songs = self.songs(asked, SPEAKING_SONGS, effort).await?;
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

    /// Those with exactly the typed name first. `named` says of each whether it is their own.
    async fn ranked_artists(
        &mut self,
        found: &Candidates,
        named: &[(i64, bool)],
        limit: usize,
    ) -> sqlx::Result<Vec<i64>> {
        const OWN_NAME: f64 = 8.0;
        const OTHER_NAME: f64 = 6.0;
        const WHOLE_NAME: f64 = 2.0;
        let sql = "SELECT a.id, a.name FROM json_each(?) j CROSS JOIN artist a ON a.id = j.value";
        let ids: Vec<i64> = found.ids.iter().copied().unique().collect();
        let rows = sqlx::query_as::<_, (i64, String)>(sql).bind(json_list(&ids));
        let rows = rows.fetch_all(&mut *self.db).await?;
        let named: HashMap<i64, bool> = named.iter().copied().collect();
        let scored = rows.into_iter().filter_map(|(id, name)| {
            let mut left = found.asked.left();
            let typed = left.take(&search_text(&name));
            let is_typed_out = named.contains_key(&id) || left.count() == 0;
            if is_karaoke_or_tribute_artist(&name) && !is_typed_out {
                return None;
            }
            let points = match (named.get(&id), typed) {
                (Some(true), _) => OWN_NAME,
                (Some(false), _) => OTHER_NAME,
                (None, Typed::Whole) => WHOLE_NAME,
                _ => 0.0,
            };
            Some((points - (id as f64).ln(), id))
        });
        let best = scored.sorted_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        Ok(best.take(limit).map(|(_, id)| id).collect())
    }

    /// The best known album for which `misses` is lowest. None of it is for another album.
    pub async fn album_named(
        &mut self,
        asked: &Asked,
        misses: impl Fn(&Album) -> Option<u32>,
    ) -> sqlx::Result<Option<i64>> {
        let found = self
            .candidates(Table::Albums, asked, 1, Effort::Strict)
            .await?;
        let albums = rows::albums(self.db, self.codes, &TypedNames::new(), &found.ids).await?;
        let named = albums
            .iter()
            .filter_map(|album| Some((misses(album)?, album.id)));
        Ok(named.min().map(|(_, id)| id))
    }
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
