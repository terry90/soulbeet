//! Finds the rows for typed words: the best known that hold them all, then a rerank of those.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use itertools::Itertools;
use shared::metadata::{CatalogAlbum, CatalogArtist, CatalogTrack};
use shared::search_norm::{is_karaoke_or_tribute_artist, search_text};
use sqlx::FromRow;
use tokio::sync::OnceCell;

use super::asked::{
    any_of, each_of, is_short, is_version_word, quoted, start_of, Asked, Left, Respelled, Typed,
};
use super::files::{without_twins, Files, Id, NamesOfFiles, Place};
use super::rank::{
    best_first, select_albums, select_songs, unread_songs, Album, Pick, Reading, Title, Version,
};
use super::rows::Codes;
use super::schema::{decode_date, Mbid, INDEXED_START};
use super::spelling::{can_be_checked, Near, Words};

/// Rows that are read and ranked, the best known of those that match.
const CANDIDATES: usize = 400;
/// So many of them are read first, and the others unless those are enough.
const BEST_KNOWN: usize = 200;
/// Matches among which a little known row is looked for whose title was typed out, some at a time.
const DEEP: usize = 20_000;
const DEEP_STEP: usize = 2_000;
const DEEP_CANDIDATES: usize = 200;
/// Letters that a title may have beyond the typed ones, for signs and "(Remastered 2009)".
const TITLE_SLACK: usize = 20;
/// Songs that have words with one start, from which on it takes long to go through them all.
const MANY_COMPLETIONS: i64 = 20_000;
/// Words that are looked for instead, the most common ones with that start.
const COMPLETIONS: usize = 50;
/// The words of a letter or two that are on the most songs.
const COMMONEST: [&str; 11] = [
    "a", "de", "i", "in", "la", "me", "my", "no", "of", "on", "to",
];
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
/// Songs that speak for their artists and albums.
const SPEAKING_SONGS: usize = 5;
/// So many songs and albums together do where artists are found by their names.
const BESIDE_NAMES: usize = 3;
/// The best known songs are so many times as many as the albums that are as well known.
const SONGS_PER_ALBUM: i64 = 9;
/// Songs among which those are chosen.
const HEARD_SONGS: usize = 20;
/// So many times further up the list of the best known songs, one is far better known.
const FAR: i64 = 50;
/// Up to so many times further down, one is about as well known.
const NEAR: i64 = 5;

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
    ids: Vec<Id>,
    /// More rows hold the words.
    has_more: bool,
}

/// What may have been meant by the typed words.
struct Meant {
    asked: Asked,
    /// What the mistakes count.
    handicap: f64,
    is_slip: bool,
}

/// A row with the words that it holds, which are other ones after a correction.
struct Row {
    asked: Arc<Asked>,
    pick: Pick,
}

/// A song with where to show it.
struct Heard {
    row: Row,
    track: Option<i64>,
    /// It is not in the version or the edition that was asked for.
    lacks_version: bool,
}

/// A song or an album that speaks for its artists.
struct Known {
    table: Table,
    id: Id,
    /// Its place among all songs.
    place: i64,
    is_completed: bool,
}

pub struct Songs {
    /// Best first.
    heard: Vec<Heard>,
    /// See `Found`.
    is_partial: bool,
}

/// What searches for different kinds of rows with the same words share. First for the full catalog
/// alone, then for both files.
pub type Shared = [SharedRows; 2];

#[derive(Default)]
pub struct SharedRows {
    songs: OnceCell<Songs>,
    albums: OnceCell<Vec<Row>>,
}

impl Row {
    fn has_typed_title(&self) -> bool {
        let is_title = [Reading::Title, Reading::TitleAndArtist];
        is_title.contains(&self.pick.fit.reading)
    }
}

impl Known {
    fn new(table: Table, row: &Row) -> Self {
        let id = row.pick.id;
        let place = match table {
            Table::Albums => id.row * SONGS_PER_ALBUM,
            _ => id.row,
        };
        Self {
            table,
            id,
            place,
            is_completed: row.pick.fit.is_completed,
        }
    }

    /// How many of `named` come before its artist, none of them when it is far better known than
    /// their songs. No answer when it is less known than those of one who is called exactly that.
    fn after(&self, named: &[Row], best: &HashMap<Mbid, i64>) -> Option<usize> {
        let mut after = 0;
        for (nth, artist) in named.iter().enumerate() {
            let best = best.get(&artist.pick.mbid).copied().unwrap_or(i64::MAX);
            let is_far_better = self.place < best / FAR;
            let is_exact = artist.pick.fit.is_exact();
            let is_meant = if self.is_completed {
                is_far_better
            } else if is_exact {
                self.place < best
            } else {
                self.place / NEAR < best
            };
            if !is_meant {
                return None;
            }
            if is_exact && !is_far_better {
                after = nth + 1;
            }
        }
        Some(after)
    }
}

impl Songs {
    /// The best of them, as many as speak for their artists and albums.
    fn speaking(&self) -> &[Heard] {
        &self.heard[..self.heard.len().min(SPEAKING_SONGS)]
    }

    /// Whether some have the words as they were typed.
    fn has_typed(&self, asked: &Asked) -> bool {
        !self.is_partial && self.heard.iter().any(|song| *song.row.asked == *asked)
    }

    /// `rows` are what was made of the songs `of`.
    fn found<T>(&self, asked: &Asked, of: &[Heard], rows: Vec<T>) -> Found<T> {
        Found {
            rows,
            respelled: respelled(asked, of.iter().map(|song| &song.row)),
            lacks_version: !of.is_empty() && of.iter().all(|song| song.lacks_version),
            is_partial: self.is_partial,
        }
    }
}

pub struct Search<'a> {
    pub files: &'a mut Files,
    pub codes: &'a Codes,
    pub words: &'a Words,
    pub started: Instant,
}

impl Search<'_> {
    fn has_time(&self) -> bool {
        self.started.elapsed() < PATIENCE
    }

    /// The `most` best known rows for an FTS5 expression.
    async fn matches(
        &mut self,
        table: Table,
        expression: &str,
        most: usize,
    ) -> sqlx::Result<Vec<Id>> {
        let start = vec![0; self.files.dbs.len()];
        let table = table.name();
        self.files.matches(table, expression, &start, most).await
    }

    /// How common a word is, and the expression for it. One of a letter or two is in no list, so
    /// that is a guess.
    fn weighed(&self, word: &str) -> (i64, String) {
        let songs = match word {
            _ if !is_short(word) => self.words.songs_with(word),
            _ if COMMONEST.contains(&word) => 2_000_000,
            _ => 300_000,
        };
        (songs, quoted(word))
    }

    fn each(&self, words: Vec<&str>) -> String {
        each_of(words.into_iter().map(|word| self.weighed(word)))
    }

    /// The same for any word that starts with `start`.
    fn completed(&self, table: Table, start: &str) -> (i64, String) {
        let words = self.words.starting_with(start);
        let words: Vec<_> = words.sorted_by_key(|(_, songs)| -songs).collect();
        let songs = words.iter().map(|(_, songs)| songs).sum();
        let is_indexed = table != Table::Songs || start.chars().count() <= INDEXED_START;
        if is_indexed || songs <= MANY_COMPLETIONS {
            return (songs, start_of(start));
        }
        let words = words.iter().take(COMPLETIONS).map(|(word, _)| *word);
        (songs, any_of(words))
    }

    /// Whether most words that start with `word` are this one.
    fn is_whole(&self, word: &str) -> bool {
        let all: i64 = self.words.starting_with(word).map(|(_, songs)| songs).sum();
        self.words.songs_with(word) > all / 2
    }

    /// Rows with every word, the last one perhaps unfinished, and rows without the words for a
    /// version when that leaves fewer than `wanted`.
    async fn strict(
        &mut self,
        table: Table,
        asked: &Asked,
        wanted: usize,
    ) -> sqlx::Result<Candidates> {
        let every = self.each(asked.sought());
        let most = match table {
            // One that has exactly this name is looked up besides.
            Table::Artists => BEST_KNOWN,
            _ => CANDIDATES,
        };
        let mut ids = self.matches(table, &every, most).await?;
        let has_more = ids.len() == most;
        // "Live Forever" is no artist named "Forever".
        let core = asked.without_version().filter(|_| table != Table::Artists);
        // "come as you a" is in the words of few songs, and of others than are meant.
        if ids.len() < wanted || asked.words.len() > 1 {
            let is_done = |start: Option<&str>| {
                table == Table::Songs
                    && !ids.is_empty()
                    && start.is_some_and(|start| self.is_whole(start))
            };
            let unfinished = asked.unfinished().filter(|(_, start)| !is_done(*start));
            if let Some((finished, start)) = unfinished {
                let finished = finished.into_iter().map(|word| self.weighed(word));
                let start = start.map(|start| self.completed(table, start));
                let expression = each_of(finished.chain(start));
                ids.extend(self.matches(table, &expression, most).await?);
            }
        }
        if let Some(core) = core.filter(|_| ids.len() < wanted) {
            let core = self.each(core);
            ids.extend(self.matches(table, &core, most).await?);
        }
        if table == Table::Artists {
            let named = self.files.artists_named(&asked.text()).await?;
            ids.extend(named.iter().map(|(id, _)| id));
        }
        let ids = ids.into_iter().unique().collect();
        Ok(Candidates { ids, has_more })
    }

    /// The best rows for the typed words. When those are little known, and few or no title or name
    /// that was typed out, also the ones for what may have been meant, if that is all of a title
    /// or a name and better known by far.
    ///
    /// What was typed and is the name of an artist or a title stays before those, unless the title
    /// has a word so much rarer than the right one that it is a slip.
    async fn best(
        &mut self,
        table: Table,
        asked: &Asked,
        limit: usize,
        effort: Effort,
    ) -> sqlx::Result<Vec<Row>> {
        let mut found = self.strict(table, asked, limit).await?;
        let mut typed = self.ranked(table, asked, &found.ids, limit).await?;
        let is_exact = |typed: &[Pick]| typed.iter().any(|pick| pick.fit.is_exact());
        if found.has_more && table != Table::Artists && !is_exact(&typed) {
            let deep = self.deep(table, asked).await?;
            found.ids = found.ids.into_iter().chain(deep).unique().collect();
            typed = self.ranked(table, asked, &found.ids, limit).await?;
        }
        let is = |reading: Reading| typed.iter().any(|pick| pick.fit.reading == reading);
        let (is_title, is_artist) = (is(Reading::Title), is(Reading::Artist));
        let is_both = is(Reading::TitleAndArtist);
        let best = typed.first();
        let is_first_exact = best.is_some_and(|pick| pick.fit.is_exact());
        let best = best.map(|pick| pick.fit.score);
        let mut rows = rows_of(asked, typed);
        let is_enough = match best {
            None => effort == Effort::Strict,
            Some(best) => {
                is_both || best > WELL_KNOWN || is_first_exact && found.ids.len() > limit / 2
            }
        };
        if is_enough || !self.has_time() {
            return Ok(rows);
        }
        let Some(meant) = self.meant(table, asked).await? else {
            return Ok(rows);
        };
        let found = self.strict(table, &meant.asked, limit).await?;
        let mut others = self.ranked(table, &meant.asked, &found.ids, limit).await?;
        others.retain(|other| rows.iter().all(|row| row.pick.mbid != other.mbid));
        others.truncate(limit - rows.len());
        for other in &mut others {
            other.fit.score += meant.handicap;
        }
        let is_meant = |other: &Pick| match best {
            None => true,
            Some(best) => other.fit.is_exact() && other.fit.score > best,
        };
        if !others.first().is_some_and(is_meant) {
            return Ok(rows);
        }
        for row in &mut rows {
            row.pick.fit.score += AS_TYPED;
        }
        let last_exact = rows.iter().rposition(|row| row.pick.fit.is_exact());
        let is_kept = is_artist || is_title && !meant.is_slip;
        let kept = last_exact.filter(|_| is_kept).map_or(0, |last| last + 1);
        rows.extend(rows_of(&meant.asked, others));
        rows[kept..].sort_by(|a, b| b.pick.fit.score.total_cmp(&a.pick.fit.score));
        Ok(rows)
    }

    /// The words with the likeliest mistakes put right. Each word may stand for a more common one
    /// near it, and the row that is then the best says for which.
    async fn meant(&mut self, table: Table, asked: &Asked) -> sqlx::Result<Option<Meant>> {
        let core = asked.without_version().unwrap_or_else(|| asked.sought());
        let checked = core.iter().filter(|word| can_be_checked(word));
        let near = checked.map(|word| (*word, self.words.near(word)));
        let near: HashMap<&str, Vec<Near>> = near.filter(|(_, near)| !near.is_empty()).collect();
        if near.is_empty() {
            return Ok(None);
        }
        let last = asked.words.last().filter(|_| asked.is_open);
        let parts = core.into_iter().map(|word| {
            let others = near.get(word).into_iter().flatten();
            let others = others.map(|other| self.weighed(&other.word));
            let mut parts = vec![self.weighed(word)];
            parts.extend(others);
            if last.is_some_and(|last| last == word) && !is_short(word) {
                parts.push(self.completed(table, word));
            }
            let songs: i64 = parts.iter().map(|(songs, _)| songs).sum();
            let parts = parts.into_iter().map(|(_, part)| part);
            (songs, format!("({})", parts.format(" OR ")))
        });
        let expression = each_of(parts);
        let ids = self.matches(table, &expression, BEST_KNOWN).await?;

        let mut spellings: Vec<(Respelled, Vec<Id>)> = Vec::new();
        for (id, text) in self.texts(table, &ids).await? {
            let other = asked.respelled(&text, &near);
            if other.mistakes == 0 {
                continue;
            }
            let known = spellings.iter().position(|(known, _)| *known == other);
            if let Some(known) = known {
                spellings[known].1.push(id);
            } else if spellings.len() < SPELLINGS {
                spellings.push((other, vec![id]));
            }
        }
        let mut best: Option<(f64, Meant)> = None;
        for (other, ids) in spellings {
            let handicap = MISTAKE * other.mistakes as f64;
            let picks = self.ranked(table, &other.asked, &ids, 1).await?;
            let Some(score) = picks.first().map(|pick| pick.fit.score + handicap) else {
                continue;
            };
            if best.as_ref().is_none_or(|(best, _)| score > *best) {
                let meant = Meant {
                    asked: other.asked,
                    handicap,
                    is_slip: other.is_slip,
                };
                best = Some((score, meant));
            }
        }
        Ok(best.map(|(_, meant)| meant))
    }

    /// The words of the names and titles of each row.
    async fn texts(&mut self, table: Table, ids: &[Id]) -> sqlx::Result<Vec<(Id, String)>> {
        let names = NamesOfFiles::new();
        Ok(match table {
            Table::Artists => {
                let names = self.files.artist_names(ids).await?.into_iter();
                names
                    .map(|(id, _, name)| (id, search_text(&name)))
                    .collect()
            }
            Table::Albums => {
                let albums = self.files.albums(self.codes, &names, ids).await?;
                albums
                    .iter()
                    .map(|album| (album.id, album.text()))
                    .collect()
            }
            Table::Songs => {
                let songs = self.files.songs(&names, ids).await?;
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
            let mut kept = core.clone();
            kept.remove(left_out);
            format!("({})", self.each(kept))
        };
        let expression = (0..core.len()).map(without).join(" OR ");
        let ids = self.matches(Table::Songs, &expression, CANDIDATES).await?;
        let picks = self.ranked(Table::Songs, asked, &ids, limit).await?;
        Ok(rows_of(asked, picks))
    }

    /// Rows further down whose title was typed out, which common words bury. The first that has
    /// all the words ends it.
    async fn deep(&mut self, table: Table, asked: &Asked) -> sqlx::Result<Vec<Id>> {
        let every = self.each(asked.sought());
        let longest = asked.text().chars().count() + TITLE_SLACK;
        let mut typed_out: Vec<(usize, Id)> = Vec::new();
        let mut last = vec![0; self.files.dbs.len()];
        for _ in 0..DEEP / DEEP_STEP {
            let is_found = typed_out.iter().any(|(left, _)| *left == 0);
            if is_found || !self.has_time() {
                break;
            }
            let ids = self.files.matches(table.name(), &every, &last, DEEP_STEP);
            let ids = ids.await?;
            if ids.is_empty() {
                break;
            }
            ids.iter().for_each(|id| last[id.file] = id.row);
            let rows = self.files.titles(table.name(), &ids, longest).await?;
            typed_out.extend(rows.into_iter().filter_map(|(id, title)| {
                let mut left = asked.left();
                let title = Title::of_song(&title).take(&mut left);
                (title == Typed::Whole).then_some((left.count(), id))
            }));
        }
        let best = typed_out
            .into_iter()
            .sorted_unstable()
            .take(DEEP_CANDIDATES);
        Ok(best.map(|(_, id)| id).collect())
    }

    async fn ranked(
        &mut self,
        table: Table,
        asked: &Asked,
        ids: &[Id],
        limit: usize,
    ) -> sqlx::Result<Vec<Pick>> {
        if table == Table::Artists {
            return self.ranked_artists(asked, ids, limit).await;
        }
        let names = self.files.typed_names(&asked.possible_names()).await?;
        if table == Table::Albums {
            return self.ranked_albums(asked, &names, ids, limit).await;
        }
        self.ranked_songs(asked, &names, ids, limit).await
    }

    /// Whether an album is a bootleg is only looked up for those that would be among the best.
    async fn ranked_albums(
        &mut self,
        asked: &Asked,
        names: &NamesOfFiles,
        ids: &[Id],
        limit: usize,
    ) -> sqlx::Result<Vec<Pick>> {
        let (known, mut others) = ids.split_at(ids.len().min(BEST_KNOWN));
        let mut albums = self.files.albums(self.codes, names, known).await?;
        loop {
            let picks = select_albums(asked, &albums, limit);
            if !others.is_empty() && !are_enough(&picks, limit) {
                let others = std::mem::take(&mut others);
                albums.extend(self.files.albums(self.codes, names, others).await?);
                continue;
            }
            let unread = albums.iter().filter(|album| {
                album.is_official.is_none() && picks.iter().any(|pick| pick.id == album.id)
            });
            let unread: Vec<Id> = unread.map(|album| album.id).collect();
            if unread.is_empty() {
                return Ok(picks);
            }
            self.files.read_statuses(&mut albums, &unread).await?;
        }
    }

    /// The album of a song is only looked up for those that would be among the best, for more
    /// each time that others take their place.
    async fn ranked_songs(
        &mut self,
        asked: &Asked,
        names: &NamesOfFiles,
        ids: &[Id],
        limit: usize,
    ) -> sqlx::Result<Vec<Pick>> {
        let (known, mut others) = ids.split_at(ids.len().min(BEST_KNOWN));
        let mut songs = self.files.songs(names, known).await?;
        without_twins(&mut songs);
        let mut has_sought_plain = false;
        let mut looked_up = limit;
        loop {
            let mut picks = select_songs(asked, &songs, looked_up);
            let best = &picks[..limit.min(picks.len())];
            if !others.is_empty() && !are_enough(best, limit) {
                let others = std::mem::take(&mut others);
                songs.extend(self.files.songs(names, others).await?);
                without_twins(&mut songs);
                continue;
            }
            if !unread_songs(best, &songs).is_empty() {
                let unread = if looked_up < songs.len() {
                    unread_songs(&picks, &songs)
                } else {
                    // Other recordings of a song that `picks` has may take its place one by one.
                    songs.iter().map(|song| song.id).collect()
                };
                self.files.read_albums(&mut songs, &unread).await?;
                looked_up = looked_up.saturating_mul(4);
                continue;
            }
            // The plain recording of the first song may be too little known to be among them.
            let is_cut = !others.is_empty() || ids.len() >= CANDIDATES;
            let may_lack_plain = is_cut && !std::mem::replace(&mut has_sought_plain, true);
            let first = picks.first().filter(|_| may_lack_plain);
            let first = first.filter(|pick| pick.fit.version != Version::Found);
            let first = first.and_then(|pick| songs.iter().find(|song| song.id == pick.id));
            let Some(first) = first.filter(|song| !song.is_plain()) else {
                picks.truncate(limit);
                return Ok(picks);
            };
            let plain = first.plain_text();
            let plain = self.each(plain.split(' ').collect());
            let mut more = self.matches(Table::Songs, &plain, CANDIDATES).await?;
            more.retain(|id| songs.iter().all(|song| song.id != *id));
            songs.extend(self.files.songs(names, &more).await?);
            without_twins(&mut songs);
        }
    }

    /// The songs that all searches for `asked` share, `limit` of them.
    async fn songs<'s>(
        &mut self,
        asked: &Asked,
        limit: usize,
        shared: &'s Shared,
    ) -> sqlx::Result<&'s Songs> {
        let limit = limit.max(SPEAKING_SONGS);
        let songs = &shared[self.files.dbs.len() - 1].songs;
        songs
            .get_or_try_init(|| self.look_for_songs(asked, limit))
            .await
    }

    /// The same for albums.
    async fn album_rows<'s>(
        &mut self,
        asked: &Asked,
        limit: usize,
        shared: &'s Shared,
    ) -> sqlx::Result<&'s [Row]> {
        let limit = limit.max(SPEAKING_SONGS);
        let albums = &shared[self.files.dbs.len() - 1].albums;
        let albums = albums.get_or_try_init(|| self.look_for_albums(asked, limit, shared));
        Ok(albums.await?)
    }

    async fn look_for_albums(
        &mut self,
        asked: &Asked,
        limit: usize,
        shared: &Shared,
    ) -> sqlx::Result<Vec<Row>> {
        let strict = self.best(Table::Albums, asked, limit, Effort::Strict);
        let found = strict.await?;
        let is_done = !found.is_empty() || asked.artist.is_some();
        if is_done || self.songs(asked, limit, shared).await?.has_typed(asked) {
            return Ok(found);
        }
        self.best(Table::Albums, asked, limit, Effort::Full).await
    }

    async fn look_for_songs(&mut self, asked: &Asked, limit: usize) -> sqlx::Result<Songs> {
        let among = limit.max(HEARD_SONGS);
        let mut rows = self.best(Table::Songs, asked, among, Effort::Full).await?;
        let mut is_partial = false;
        // None has the typed words, and those that were tried instead are no title and no name.
        let is_guess = |row: &Row| *row.asked != *asked && !row.pick.fit.is_exact();
        if rows.first().is_none_or(is_guess) {
            let partly = self.partly(asked, among).await?;
            let score = |rows: &[Row]| rows.first().map(|row| row.pick.fit.score);
            is_partial = score(&partly) > score(&rows);
            if is_partial {
                rows = partly;
            }
        }
        rows.truncate(limit);
        let mut heard = Vec::with_capacity(rows.len());
        for row in rows {
            let (track, lacks_version) = self.place(&row.asked, &row.pick).await?;
            heard.push(Heard {
                row,
                track,
                lacks_version,
            });
        }
        Ok(Songs { heard, is_partial })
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
        let db = self.files.of(pick.id.file);
        if left.count() == 0 {
            let home = sqlx::query_scalar("SELECT home FROM recording WHERE id = ?");
            let home = home.bind(pick.id.row).fetch_one(db).await?;
            return Ok((home, lacks(&left)));
        }
        let rows = sqlx::query_as::<_, Row>(sql).bind(pick.id.row).bind(PLACES);
        let places = rows.fetch_all(db).await?.into_iter().map(|row| {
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
    async fn edition(&mut self, asked: &Asked, pick: &Pick) -> sqlx::Result<(Id, bool)> {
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
        let rows = sqlx::query_as::<_, Row>(sql).bind(pick.id.row).bind(limit);
        let file = pick.id.file;
        let rows = rows.fetch_all(self.files.of(file)).await?;
        let editions = rows.into_iter().map(|row| {
            let mut left = asked.left_of(&pick.fit.left);
            take_edition(&mut left, "", [&row.title, &row.note, &None], row.date);
            (Id { row: row.id, file }, left)
        });
        let best = editions.min_by_key(|(_, left)| left.count());
        let (id, left) = best.ok_or(sqlx::Error::RowNotFound)?;
        Ok((id, left.words.iter().any(|word| is_version_word(word))))
    }

    pub async fn tracks(
        &mut self,
        asked: &Asked,
        limit: usize,
        shared: &Shared,
    ) -> sqlx::Result<Found<CatalogTrack>> {
        let songs = self.songs(asked, limit, shared).await?;
        let shown = &songs.heard[..songs.heard.len().min(limit)];
        let places = shown.iter().map(|song| (song.row.pick.id, song.track));
        let places: Vec<Place> = places.collect();
        let rows = self.files.tracks(&places).await?;
        Ok(songs.found(asked, shown, rows))
    }

    pub async fn albums(
        &mut self,
        asked: &Asked,
        limit: usize,
        shared: &Shared,
    ) -> sqlx::Result<Found<CatalogAlbum>> {
        let found = self.album_rows(asked, limit, shared).await?;
        let found = &found[..found.len().min(limit)];
        if found.is_empty() {
            // The album of a song can be anybody's.
            if asked.artist.is_some() {
                return Ok(Found::nothing());
            }
            let songs = self.songs(asked, limit, shared).await?;
            return self.albums_of(asked, songs, limit).await;
        }
        let mut editions = Vec::with_capacity(found.len());
        let mut lacks_version = true;
        for Row { asked, pick } in found {
            let (edition, lacks) = self.edition(asked, pick).await?;
            lacks_version &= lacks;
            editions.push(edition);
        }
        Ok(Found {
            rows: self.files.editions(self.codes, &editions).await?,
            respelled: respelled(asked, found),
            lacks_version,
            is_partial: false,
        })
    }

    /// The albums that the best of `songs` are shown on.
    async fn albums_of(
        &mut self,
        asked: &Asked,
        songs: &Songs,
        limit: usize,
    ) -> sqlx::Result<Found<CatalogAlbum>> {
        let speaking = songs.speaking();
        let track = |song: &Heard| {
            let file = song.row.pick.id.file;
            song.track.map(|row| Id { row, file })
        };
        let tracks: Vec<Id> = speaking.iter().filter_map(track).collect();
        let mut editions = self.files.main_editions(&tracks).await?;
        editions.truncate(limit);
        let rows = self.files.editions(self.codes, &editions).await?;
        Ok(songs.found(asked, speaking, rows))
    }

    /// Artists by their names, and those of better known songs and albums with the typed title.
    /// Only the latter and those of the best songs when no name holds the words.
    pub async fn artists(
        &mut self,
        asked: &Asked,
        limit: usize,
        shared: &Shared,
    ) -> sqlx::Result<Found<CatalogArtist>> {
        let mut named = self
            .best(Table::Artists, asked, limit, Effort::Strict)
            .await?;
        let songs = self.songs(asked, limit, shared).await?;
        if named.is_empty() && !songs.has_typed(asked) {
            named = self
                .best(Table::Artists, asked, limit, Effort::Full)
                .await?;
        }
        let albums = self.album_rows(asked, limit, shared).await?;
        let known = speaking(asked, songs.speaking(), albums, named.first());
        if named.is_empty() {
            let artists = self.artists_of(known.iter(), SPEAKING_SONGS).await?;
            let mut rows = self.files.artists(&artists.concat()).await?;
            rows.truncate(limit.min(SPEAKING_SONGS));
            return Ok(Found {
                lacks_version: false,
                ..songs.found(asked, songs.speaking(), rows)
            });
        }
        let mbids: Vec<Mbid> = named.iter().map(|artist| artist.pick.mbid).collect();
        let best = match known.is_empty() {
            true => HashMap::new(),
            false => self.files.best_known_songs(&mbids).await?,
        };
        let known = known.iter();
        let known = known.filter_map(|known| Some((known.after(&named, &best)?, known)));
        let (after, known): (Vec<usize>, Vec<&Known>) = known.unzip();
        let artists = self.artists_of(known.into_iter(), BESIDE_NAMES).await?;
        let named_ids = named.iter().map(|row| vec![row.pick.id]).enumerate();
        let artists = after.into_iter().zip(artists).chain(named_ids);
        let artists = artists.sorted_by_key(|(place, _)| *place);
        let artists: Vec<Id> = artists.flat_map(|(_, artists)| artists).collect();
        let mut rows = self.files.artists(&artists).await?;
        rows.truncate(limit);
        Ok(Found {
            rows,
            respelled: respelled(asked, &named),
            lacks_version: false,
            is_partial: false,
        })
    }

    /// The artists of each of `known`, everybody once, until `most` of those have brought any.
    async fn artists_of(
        &mut self,
        known: impl Iterator<Item = &Known>,
        most: usize,
    ) -> sqlx::Result<Vec<Vec<Id>>> {
        let mut seen = HashSet::new();
        let mut found = Vec::new();
        let mut speaking = 0;
        for known in known {
            if speaking == most {
                break;
            }
            let artists = self.files.artists_of(known.table.name(), known.id).await?;
            let new: Vec<Id> = artists.into_iter().filter(|id| seen.insert(*id)).collect();
            speaking += usize::from(!new.is_empty());
            found.push(new);
        }
        Ok(found)
    }

    /// Those with exactly the typed name first.
    async fn ranked_artists(
        &mut self,
        asked: &Asked,
        ids: &[Id],
        limit: usize,
    ) -> sqlx::Result<Vec<Pick>> {
        const OWN_NAME: f64 = 8.0;
        const OTHER_NAME: f64 = 6.0;
        const WHOLE_NAME: f64 = 2.0;
        let named = self.files.artists_named(&asked.text()).await?;
        // Whether it is their own name.
        let named: HashMap<Id, bool> = named.into_iter().collect();
        let rows = self.files.artist_names(ids).await?;
        let picks = rows.into_iter().filter_map(|(id, mbid, name)| {
            let mut left = asked.left();
            let typed = left.take(&search_text(&name));
            let is_named = named.contains_key(&id);
            if is_karaoke_or_tribute_artist(&name) && !is_named && left.count() > 0 {
                return None;
            }
            let points = match (named.get(&id), typed) {
                (Some(true), _) => OWN_NAME,
                (Some(false), _) => OTHER_NAME,
                (None, Typed::Whole) => WHOLE_NAME,
                _ => 0.0,
            };
            let reading = if is_named {
                Reading::Artist
            } else {
                Reading::Part
            };
            Some(Pick::of_artist((id, mbid), points, reading))
        });
        let mut picks: Vec<Pick> = picks.collect();
        best_first(&mut picks);
        let mut seen = HashSet::new();
        picks.retain(|pick| seen.insert(pick.mbid));
        picks.truncate(limit);
        Ok(picks)
    }

    /// The best known album for which `misses` is lowest. None of it is for another album.
    pub async fn album_named(
        &mut self,
        asked: &Asked,
        misses: impl Fn(&Album) -> Option<u32>,
    ) -> sqlx::Result<Option<Id>> {
        let found = self.strict(Table::Albums, asked, 1).await?;
        let albums = self
            .files
            .albums(self.codes, &NamesOfFiles::new(), &found.ids)
            .await?;
        let named = albums
            .iter()
            .filter_map(|album| Some((misses(album)?, album.id)));
        Ok(named.min().map(|(_, id)| id))
    }
}

/// The songs and albums that speak for their artists: those with the typed title, and no little
/// known cover of what everybody knows. Any of `songs` when nobody is `named` like the words.
fn speaking(asked: &Asked, songs: &[Heard], albums: &[Row], named: Option<&Row>) -> Vec<Known> {
    let first = songs.first().map(|song| &song.row);
    let words = named.or(first).map_or(asked, |row| &row.asked);
    let is_title = |row: &&Row| *row.asked == *words && row.has_typed_title();
    let songs = songs.iter().map(|song| &song.row);
    let songs = songs.filter(|song| named.is_none() || is_title(song));
    let songs: Vec<Known> = songs.map(|song| Known::new(Table::Songs, song)).collect();
    let albums = albums.iter().filter(is_title).take(SPEAKING_SONGS);
    let albums: Vec<Known> = albums
        .map(|album| Known::new(Table::Albums, album))
        .collect();
    let best = albums.iter().chain(&songs).map(|known| known.place).min();
    let is_heard = |known: &Known| {
        let is_only_answer = named.is_none() && known.table == Table::Songs;
        is_only_answer || best.is_some_and(|best| known.place / FAR < best)
    };
    let by_fame = albums
        .into_iter()
        .merge_by(songs, |album, song| album.place <= song.place);
    by_fame.filter(is_heard).collect()
}

/// Whether less known rows can be left out: as many as are wanted are all of a title or a name.
fn are_enough(picks: &[Pick], wanted: usize) -> bool {
    let is_right = |pick: &Pick| pick.fit.is_exact() && pick.fit.version != Version::Missing;
    picks.len() >= wanted && picks.iter().all(is_right)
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
fn respelled<'a>(asked: &Asked, rows: impl IntoIterator<Item = &'a Row>) -> Option<String> {
    let other = rows.into_iter().find(|row| *row.asked != *asked)?;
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
