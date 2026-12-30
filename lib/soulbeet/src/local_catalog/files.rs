//! Asks a full catalog and its additions side by side and puts the answers together, as if both
//! were one file.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::Arc;

use futures::future::try_join_all;
use itertools::Itertools;
use shared::metadata::{CatalogAlbum, CatalogArtist, CatalogTrack};
use sqlx::pool::PoolConnection;
use sqlx::{Sqlite, SqliteConnection};

use super::rank::{Album, Song};
use super::rows::{self, AlbumOfArtist, Codes, TypedNames};
use super::schema::{Kind, Mbid};

/// A row of one of the files. The ids of both count places among everything, so the better known
/// of two rows is the lesser one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Id {
    pub row: i64,
    /// 0 is the full catalog.
    pub file: usize,
}

/// The name or alias by which an artist was typed, for the ids of each file.
pub type NamesOfFiles = Vec<TypedNames>;

/// A song on the track it is shown with, which is in the same file.
pub type Place = (Id, Option<i64>);

pub struct Files {
    /// A connection to the full catalog, then one to its additions if there are any.
    pub dbs: Vec<PoolConnection<Sqlite>>,
    /// Albums of the full catalog that were merged into one of the additions.
    pub merged: Arc<HashSet<Id>>,
}

fn of_file(ids: &[Id], file: usize) -> Vec<i64> {
    let own = ids.iter().filter(|id| id.file == file);
    own.map(|id| id.row).collect()
}

/// `parts` has for each file the answers to its rows, and `files` where each row is from.
fn in_order<T>(files: impl Iterator<Item = usize>, parts: Vec<Vec<T>>) -> Vec<T> {
    let mut parts: Vec<_> = parts.into_iter().map(Vec::into_iter).collect();
    files.filter_map(|file| parts[file].next()).collect()
}

/// An older song that is on a new album too stays with its older home, if it has one. How well
/// known it is by now, the additions say.
pub fn without_twins(songs: &mut Vec<Song>) {
    let mut kept: HashMap<Mbid, (bool, Id)> = HashMap::new();
    let mut latest: HashMap<Mbid, (usize, i64)> = HashMap::new();
    for song in &*songs {
        let standing = (song.home.is_none(), song.id);
        let first = kept.entry(song.mbid).or_insert(standing);
        if (standing.0, standing.1.file) < (first.0, first.1.file) {
            *first = standing;
        }
        let place = (song.id.file, song.place);
        let last = latest.entry(song.mbid).or_insert(place);
        *last = place.max(*last);
    }
    songs.retain(|song| kept[&song.mbid].1 == song.id);
    for song in songs {
        song.place = latest[&song.mbid].1;
    }
}

impl Files {
    pub fn of(&mut self, file: usize) -> &mut SqliteConnection {
        &mut self.dbs[file]
    }

    /// What each file says to its own one of `questions`.
    async fn each<'a, Q, T, F>(
        &'a mut self,
        questions: Vec<Q>,
        ask: impl Fn(&'a mut SqliteConnection, usize, Q) -> F,
    ) -> sqlx::Result<Vec<T>>
    where
        F: Future<Output = sqlx::Result<T>> + Send + 'a,
        T: Send + 'a,
    {
        let files = self.dbs.iter_mut().enumerate().zip(questions);
        let asked = files.map(|((file, db), question)| ask(db, file, question));
        try_join_all(asked.collect::<Vec<_>>()).await
    }

    /// What the files say of their rows among `ids`. One without any is not asked.
    async fn of_rows<'a, T, F>(
        &'a mut self,
        ids: &[Id],
        ask: impl Fn(&'a mut SqliteConnection, usize, Vec<i64>) -> F,
    ) -> sqlx::Result<Vec<Vec<T>>>
    where
        F: Future<Output = sqlx::Result<Vec<T>>> + Send + 'a,
        T: Send + 'a,
    {
        let files = self.dbs.len();
        let mut parts: Vec<Vec<T>> = (0..files).map(|_| Vec::new()).collect();
        let connections = self.dbs.iter_mut().enumerate();
        let asked = connections.filter_map(|(file, db)| {
            let own = of_file(ids, file);
            let answer = (!own.is_empty()).then(|| ask(db, file, own))?;
            Some(async move { Ok::<_, sqlx::Error>((file, answer.await?)) })
        });
        for (file, answer) in try_join_all(asked.collect::<Vec<_>>()).await? {
            parts[file] = answer;
        }
        Ok(parts)
    }

    /// The `most` best known rows of `table` for an FTS5 expression. `after` has for each file the
    /// id to go on from.
    pub async fn matches(
        &mut self,
        table: &'static str,
        expression: &str,
        after: &[i64],
        most: usize,
    ) -> sqlx::Result<Vec<Id>> {
        let parts = self.each(after.to_vec(), |db, _, after| {
            rows::matches(db, table, expression, after, most)
        });
        Ok(merged(parts.await?, most))
    }

    /// The ids and titles of those rows of `table` whose title has at most `longest` letters.
    pub async fn titles(
        &mut self,
        table: &'static str,
        ids: &[Id],
        longest: usize,
    ) -> sqlx::Result<Vec<(Id, String)>> {
        let parts = self.of_rows(ids, |db, file, own| async move {
            let titles = rows::titles(db, table, &own, longest).await?;
            let titles = titles
                .into_iter()
                .map(|(row, title)| (Id { row, file }, title));
            Ok(titles.collect())
        });
        Ok(parts.await?.concat())
    }

    /// See `rows::typed_names`.
    pub async fn typed_names(&mut self, names: &[String]) -> sqlx::Result<NamesOfFiles> {
        let files = vec![(); self.dbs.len()];
        self.each(files, |db, _, ()| rows::typed_names(db, names))
            .await
    }

    /// See `rows::artists_named`.
    pub async fn artists_named(&mut self, key: &str) -> sqlx::Result<Vec<(Id, bool)>> {
        let files = vec![(); self.dbs.len()];
        let parts = self.each(files, |db, file, ()| async move {
            let named = rows::artists_named(db, key).await?.into_iter();
            let named = named.map(|(row, is_own)| (Id { row, file }, is_own));
            Ok(named.collect::<Vec<_>>())
        });
        let named = parts.await?.into_iter().flatten();
        Ok(named.sorted_by_key(|(id, is_own)| (!is_own, *id)).collect())
    }

    /// The recordings `ids` as they are ranked, their albums still unread. No names are typed
    /// ones when `typed` is empty.
    pub async fn songs(&mut self, typed: &NamesOfFiles, ids: &[Id]) -> sqlx::Result<Vec<Song>> {
        let none = TypedNames::new();
        let parts = self.of_rows(ids, |db, file, own| {
            let typed = typed.get(file).unwrap_or(&none);
            async move { rows::songs(db, file, typed, &own).await }
        });
        Ok(parts.await?.concat())
    }

    /// Looks up the albums of those of `songs` that are in `ids`.
    pub async fn read_albums(&mut self, songs: &mut [Song], ids: &[Id]) -> sqlx::Result<()> {
        let ids: HashSet<Id> = ids.iter().copied().collect();
        let home = |song: &Song| {
            let file = song.id.file;
            song.home.map(|row| Id { row, file })
        };
        let unread = songs.iter().filter(|song| ids.contains(&song.id));
        let homes: Vec<Id> = unread.filter_map(home).collect();
        let parts = self.of_rows(&homes, |db, _, homes| async move {
            rows::titles_of_tracks(db, &homes).await
        });
        let titles = parts.await?.into_iter().enumerate();
        let titles = titles.flat_map(|(file, titles)| {
            let of_track = move |(row, album, edition)| (Id { row, file }, (album, edition));
            titles.into_iter().map(of_track)
        });
        let titles: HashMap<Id, (String, Option<String>)> = titles.collect();
        for song in songs.iter_mut().filter(|song| ids.contains(&song.id)) {
            // A home that is on no album is none.
            let titles = home(song).and_then(|home| titles.get(&home)).cloned();
            song.home = song.home.filter(|_| titles.is_some());
            if let Some((album, edition)) = titles {
                (song.album, song.edition) = (Some(album), edition);
            }
        }
        Ok(())
    }

    /// The albums `ids` as they are ranked, without whether they are official. Those that were
    /// merged into another since are left out.
    pub async fn albums(
        &mut self,
        codes: &Codes,
        typed: &NamesOfFiles,
        ids: &[Id],
    ) -> sqlx::Result<Vec<Album>> {
        let none = TypedNames::new();
        let is_own = |id: &&Id| !self.merged.contains(id);
        let ids: Vec<Id> = ids.iter().filter(is_own).copied().collect();
        let parts = self.of_rows(&ids, |db, file, own| {
            let typed = typed.get(file).unwrap_or(&none);
            async move { rows::albums(db, file, codes, typed, &own).await }
        });
        Ok(parts.await?.concat())
    }

    /// Looks up whether those of `albums` that are in `ids` are official.
    pub async fn read_statuses(&mut self, albums: &mut [Album], ids: &[Id]) -> sqlx::Result<()> {
        let editions = albums.iter().filter(|album| ids.contains(&album.id));
        let editions: Vec<Id> = editions.map(|album| album.main_edition).collect();
        let parts = self.of_rows(&editions, |db, file, own| async move {
            let official = rows::official(db, &own).await?.into_iter();
            Ok(official.map(|row| Id { row, file }).collect())
        });
        let official = parts.await?.concat();
        for album in albums.iter_mut().filter(|album| ids.contains(&album.id)) {
            album.is_official = Some(official.contains(&album.main_edition));
        }
        Ok(())
    }

    /// The own names of the artists `ids`.
    pub async fn artist_names(&mut self, ids: &[Id]) -> sqlx::Result<Vec<(Id, Mbid, String)>> {
        let parts = self.of_rows(ids, |db, file, own| async move {
            let names = rows::artist_names(db, &own).await?.into_iter();
            let names = names.map(|(row, mbid, name)| (Id { row, file }, mbid, name));
            Ok(names.collect())
        });
        Ok(parts.await?.concat())
    }

    /// The artists `ids` in that order, each once.
    pub async fn artists(&mut self, ids: &[Id]) -> sqlx::Result<Vec<CatalogArtist>> {
        let parts = self.of_rows(
            ids,
            |db, _, own| async move { rows::artists(db, &own).await },
        );
        let artists = in_order(ids.iter().map(|id| id.file), parts.await?).into_iter();
        Ok(artists.unique_by(|artist| artist.id.clone()).collect())
    }

    /// The artists in the credits of the recordings `ids`, in their order.
    pub async fn artists_of_songs(&mut self, ids: &[Id]) -> sqlx::Result<Vec<Id>> {
        let mut found = Vec::new();
        for (file, own) in neighbours(ids) {
            let artists = rows::artists_of_songs(self.of(file), &own).await?;
            found.extend(artists.into_iter().map(|row| Id { row, file }));
        }
        Ok(found)
    }

    /// The main editions of the albums that `tracks` are on, each once.
    pub async fn main_editions(&mut self, tracks: &[Id]) -> sqlx::Result<Vec<Id>> {
        let mut found = Vec::new();
        for (file, own) in neighbours(tracks) {
            let editions = rows::main_editions(self.of(file), &own).await?;
            found.extend(editions.into_iter().map(|row| Id { row, file }));
        }
        Ok(found.into_iter().unique().collect())
    }

    /// The rows of recordings, each on the track it is shown with, in the order of `places`.
    pub async fn tracks(&mut self, places: &[Place]) -> sqlx::Result<Vec<CatalogTrack>> {
        let of_file = |file| {
            let own = places.iter().filter(move |(song, _)| song.file == file);
            own.map(|(song, track)| (song.row, *track)).collect_vec()
        };
        let questions = (0..self.dbs.len()).map(of_file).collect();
        let parts = self.each(
            questions,
            |db, _, own: Vec<(i64, Option<i64>)>| async move {
                match own.is_empty() {
                    true => Ok(Vec::new()),
                    false => rows::tracks(db, &own).await,
                }
            },
        );
        Ok(in_order(
            places.iter().map(|(song, _)| song.file),
            parts.await?,
        ))
    }

    /// The editions `ids` as album rows, in that order. One that was moved to a new album since
    /// is in both files.
    pub async fn editions(&mut self, codes: &Codes, ids: &[Id]) -> sqlx::Result<Vec<CatalogAlbum>> {
        let parts = self.of_rows(ids, |db, _, own| async move {
            rows::editions(db, codes, &own).await
        });
        let albums = in_order(ids.iter().map(|id| id.file), parts.await?).into_iter();
        Ok(albums.unique_by(|album| album.id.clone()).collect())
    }

    /// The rows with this MBID or the one it was merged into, at most one of each file.
    pub async fn ids_of(&mut self, kind: Kind, mbid: &str) -> sqlx::Result<Vec<Id>> {
        let files = vec![(); self.dbs.len()];
        let ids = self
            .each(files, |db, _, ()| rows::id_of(db, kind, mbid))
            .await?;
        let ids = ids.into_iter().enumerate();
        Ok(ids
            .filter_map(|(file, row)| Some(Id { row: row?, file }))
            .collect())
    }

    /// The best known recordings of an artist, who has one id in each file that knows him.
    pub async fn recordings_of(&mut self, artist: &[Id], most: usize) -> sqlx::Result<Vec<Id>> {
        let parts = self.of_rows(artist, |db, _, own| async move {
            rows::recordings_of(db, own[0], most).await
        });
        Ok(merged(parts.await?, most))
    }

    /// The place of the best known song of each of `artists` who has one, in whatever file it is.
    pub async fn best_known_songs(&mut self, artists: &[Mbid]) -> sqlx::Result<HashMap<Mbid, i64>> {
        let files = vec![(); self.dbs.len()];
        let parts = self.each(files, |db, _, ()| rows::best_known_songs(db, artists));
        let songs = parts.await?.into_iter().flatten();
        Ok(songs.into_grouping_map().min())
    }

    /// The best known albums of such an artist.
    pub async fn albums_of(
        &mut self,
        artist: &[Id],
        most: usize,
    ) -> sqlx::Result<Vec<AlbumOfArtist>> {
        let parts = self.of_rows(artist, |db, file, own| async move {
            rows::albums_of(db, file, own[0], most).await
        });
        let albums = parts.await?.into_iter().kmerge_by(|a, b| a.id < b.id);
        let albums = albums.filter(|album| !self.merged.contains(&album.id));
        Ok(albums.take(most).collect())
    }

    /// The album with this MBID, or the one of the release that has it.
    pub async fn album_with(&mut self, mbid: &str) -> sqlx::Result<Option<Id>> {
        for (file, db) in self.dbs.iter_mut().enumerate() {
            let row = match rows::id_of(db, Kind::Edition, mbid).await? {
                Some(edition) => {
                    let album = sqlx::query_scalar("SELECT album FROM edition WHERE id = ?");
                    Some(album.bind(edition).fetch_one(&mut **db).await?)
                }
                None => rows::id_of(db, Kind::Album, mbid).await?,
            };
            if let Some(row) = row {
                return Ok(Some(Id { row, file }));
            }
        }
        Ok(None)
    }
}

/// Those next to each other that are of one file, with the file.
fn neighbours(ids: &[Id]) -> Vec<(usize, Vec<i64>)> {
    let of_one_file = ids.chunk_by(|a, b| a.file == b.file);
    let rows = |ids: &[Id]| (ids[0].file, ids.iter().map(|id| id.row).collect());
    of_one_file.map(rows).collect()
}

/// `parts` has for each file its rows in order.
fn merged(parts: Vec<Vec<i64>>, most: usize) -> Vec<Id> {
    let parts = parts.into_iter().enumerate();
    let parts = parts.map(|(file, rows)| rows.into_iter().map(move |row| Id { row, file }));
    parts.kmerge().take(most).collect()
}
