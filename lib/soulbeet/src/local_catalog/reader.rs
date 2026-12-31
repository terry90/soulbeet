//! Answers from a snapshot on disk as a `CatalogReader`.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use futures::TryFutureExt;
use shared::catalog_key::CatalogKey;
use shared::failure::Service;
use shared::metadata::{
    AlbumEdition, ArtistCatalog, CatalogAlbum, CatalogAlbumDetail, CatalogArtist, CatalogProvider,
    CatalogTrack, Track,
};
use shared::search_norm::{
    canonical_album_key, canonical_artist_key, fold_search_text, search_text,
};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::{FromRow, SqliteConnection, SqlitePool};
use thiserror::Error;
use tracing::warn;

use super::asked::Asked;
use super::files::{without_twins, Files, Id, NamesOfFiles, Place};
use super::rank::top_songs;
use super::rows::{self, duration, json_list, mbid_text, AlbumOfArtist, Codes, Credits};
use super::schema::{
    decode_date, encode_mbid, reads, CodeOf, Kind, OtherLayout, RecordingFlags, BASE, KIND,
    KIND_ADDITIONS, SCHEMA_VERSION, STATUS_OFFICIAL,
};
use super::search::{Found, Search, Shared};
use super::spelling::Words;
use crate::catalog_track::{
    ArtistRef, DeezerId, Disc, EditionsOf, LinkedToDeezer, TrackFound, TrackOccurrence,
    WholeRelease, MAX_OCCURRENCES,
};
use crate::musicbrainz::{edition_artist_matches, edition_title_matches};
use crate::release_rules::{list_editions, SECONDARY_TYPES};
use crate::traits::CatalogReader;
use crate::MetadataError;

const CONNECTIONS: u32 = 4;
/// A lookup that is still running after this long is stopped.
const TIME_LIMIT: Duration = Duration::from_secs(8);
/// How long it waits before that for others to finish.
const TURN_LIMIT: Duration = Duration::from_secs(4);
/// Steps of SQLite between two looks at whether to stop, well under a millisecond of them.
const STEPS: i32 = 1000;
const SQLITE_INTERRUPT: &str = "9";

const TOP_TRACKS: usize = 25;
/// The best known recordings of an artist among which his top tracks are.
const TOP_TRACK_CANDIDATES: usize = 100;
/// Albums of one artist that are looked at, the best known.
const ALBUMS_READ: usize = 5000;
const EDITIONS_READ: i64 = 1000;

#[derive(Debug, Error)]
pub enum OpenError {
    #[error("this is not a music catalog: {0}")]
    NotACatalog(String),
    #[error("this catalog has schema {found}, and this Soulbeet reads up to {SCHEMA_VERSION}")]
    TooNew { found: u32 },
    #[error(
        "this catalog has schema {found}, too old for a Soulbeet that writes {SCHEMA_VERSION}"
    )]
    TooOld { found: u32 },
    #[error("these are only the additions to a catalog")]
    OnlyAdditions,
    #[error("this is a full catalog in place of additions")]
    NoAdditions,
    #[error("these are the additions to catalog {base}, and not to {found}")]
    OtherBase { base: String, found: String },
}

/// A snapshot that was opened, perhaps with its additions. Nobody may change a file while it is:
/// it is taken for immutable. It may be renamed or deleted.
pub struct LocalCatalog {
    /// The full catalog, then its additions if there are any.
    files: Vec<File>,
    /// See `Files`.
    merged: Arc<HashSet<Id>>,
    codes: Codes,
    words: Words,
    time_limit: Duration,
    unread_additions: OnceLock<String>,
}

struct File {
    pool: SqlitePool,
    generation: String,
}

/// A connection to each file for one lookup, which stops what it runs when it is dropped or takes
/// too long.
pub(super) struct Lookup {
    pub(super) files: Files,
    is_over: Arc<AtomicBool>,
    started: Instant,
}

impl Drop for Lookup {
    fn drop(&mut self) {
        self.is_over.store(true, Ordering::Relaxed);
    }
}

/// Whether a lookup ended because it or its wait took too long.
fn is_stopped(error: &sqlx::Error) -> bool {
    let code = error.as_database_error().and_then(|e| e.code());
    code.as_deref() == Some(SQLITE_INTERRUPT) || matches!(error, sqlx::Error::PoolTimedOut)
}

fn unavailable(error: sqlx::Error) -> MetadataError {
    MetadataError::Unavailable {
        service: Service::Musicbrainz,
        status: None,
        raw: format!("the local catalog could not be read: {error}"),
    }
}

fn not_found(raw: impl Into<String>) -> MetadataError {
    MetadataError::NotFound {
        service: Service::Musicbrainz,
        status: None,
        raw: raw.into(),
    }
}

fn unreadable(error: sqlx::Error) -> OpenError {
    OpenError::NotACatalog(error.to_string())
}

fn asked_of(artist: Option<&str>, query: &str) -> Option<Asked> {
    match artist {
        Some(artist) => Asked::of(artist, query),
        None => Asked::new(query),
    }
}

impl File {
    /// And the generation of the full catalog that it belongs to if it has additions.
    async fn open(path: &Path) -> Result<(Self, Option<String>), OpenError> {
        let options = SqliteConnectOptions::new()
            .filename(path)
            .read_only(true)
            .immutable(true)
            .pragma("query_only", "ON")
            .pragma("temp_store", "MEMORY")
            // A disk that disappears under a mapping kills the process, a failed read does not.
            .pragma("mmap_size", "0");
        let pool = SqlitePoolOptions::new()
            .max_connections(CONNECTIONS)
            .idle_timeout(None)
            .max_lifetime(None)
            .test_before_acquire(false)
            .connect_lazy_with(options);
        let mut db = pool.acquire().await.map_err(unreadable)?;

        let schema = sqlx::query_scalar("SELECT value FROM meta WHERE key = 'schema'");
        let found: u32 = schema.fetch_one(&mut *db).await.map_err(unreadable)?;
        reads(found).map_err(|other| match other {
            OtherLayout::TooNew => OpenError::TooNew { found },
            OtherLayout::TooOld => OpenError::TooOld { found },
        })?;
        let generation = sqlx::query_scalar("SELECT value FROM meta WHERE key = 'generation'");
        let generation = generation.fetch_one(&mut *db).await.map_err(unreadable)?;
        let base =
            "SELECT b.value FROM meta k JOIN meta b ON b.key = ? WHERE k.key = ? AND k.value = ?";
        let base = sqlx::query_scalar(base)
            .bind(BASE)
            .bind(KIND)
            .bind(KIND_ADDITIONS);
        let base = base.fetch_optional(&mut *db).await.map_err(unreadable)?;
        drop(db);
        Ok((Self { pool, generation }, base))
    }

    /// What is kept in memory.
    async fn lists(&self) -> sqlx::Result<(Codes, Words)> {
        let mut db = self.pool.acquire().await?;
        Ok((Codes::load(&mut db).await?, Words::load(&mut db).await?))
    }

    /// The albums of `full` that were merged into one of these additions since.
    async fn merged_in(&self, full: &Self) -> sqlx::Result<HashSet<Id>> {
        let mut db = self.pool.acquire().await?;
        let merged = rows::merged_albums(&mut db).await?;
        let mut full = full.pool.acquire().await?;
        let mut found = HashSet::new();
        for mbid in merged {
            let row = rows::id_of(&mut full, Kind::Album, &mbid).await?;
            found.extend(row.map(|row| Id { row, file: 0 }));
        }
        Ok(found)
    }
}

impl LocalCatalog {
    /// Without additions, which is a whole catalog too.
    pub async fn open(path: &Path) -> Result<Self, OpenError> {
        Self::open_files(path, None).await
    }

    /// Answers from a full catalog and its additions as if they were one file. Refuses additions
    /// that belong to another catalog.
    pub async fn open_with(base: &Path, additions: &Path) -> Result<Self, OpenError> {
        Self::open_files(base, Some(additions)).await
    }

    async fn open_files(base: &Path, additions: Option<&Path>) -> Result<Self, OpenError> {
        let (full, belongs_to) = File::open(base).await?;
        if belongs_to.is_some() {
            return Err(OpenError::OnlyAdditions);
        }
        let (codes, words) = full.lists().await.map_err(unreadable)?;
        let mut catalog = Self {
            files: vec![full],
            merged: Arc::default(),
            codes,
            words,
            time_limit: TIME_LIMIT,
            unread_additions: OnceLock::new(),
        };
        if let Some(additions) = additions {
            catalog.add(additions).await?;
        }
        Ok(catalog)
    }

    async fn add(&mut self, additions: &Path) -> Result<(), OpenError> {
        let (additions, belongs_to) = File::open(additions).await?;
        let full = &self.files[0];
        let base = belongs_to.ok_or(OpenError::NoAdditions)?;
        if base != full.generation {
            let found = full.generation.clone();
            return Err(OpenError::OtherBase { base, found });
        }
        let (codes, words) = additions.lists().await.map_err(unreadable)?;
        self.codes.extend(codes);
        self.words = self.words.with(&words);
        self.merged = Arc::new(additions.merged_in(full).await.map_err(unreadable)?);
        self.files.push(additions);
        Ok(())
    }

    /// Lets a lookup run for `limit` in place of the time that a listener waits.
    pub fn with_time_limit(mut self, limit: Duration) -> Self {
        self.time_limit = limit;
        self
    }

    /// The generation of the additions, None without them.
    pub fn additions(&self) -> Option<&str> {
        Some(self.files.get(1)?.generation.as_str())
    }

    /// Why the full catalog had to answer without its additions, the first time.
    pub fn unread_additions(&self) -> Option<&str> {
        self.unread_additions.get().map(String::as_str)
    }

    /// Waits for what still runs and lets go of the file.
    pub async fn close(&self) {
        for file in &self.files {
            file.pool.close().await;
        }
    }

    /// What `ask` finds. In the full catalog alone when its additions cannot be read.
    pub(super) async fn read<T, F>(&self, ask: impl Fn(Lookup) -> F) -> Result<T, MetadataError>
    where
        F: Future<Output = sqlx::Result<T>>,
    {
        let error = match self.lookup().and_then(&ask).await {
            Err(e) if self.additions().is_some() && !is_stopped(&e) => e,
            found => return found.map_err(unavailable),
        };
        let full = self.lookup_in(&self.files[..1], Arc::default());
        let found = full.and_then(&ask).await.map_err(unavailable)?;
        if self.unread_additions.set(error.to_string()).is_ok() {
            warn!("The full music catalog answers without its additions: {error}");
        }
        Ok(found)
    }

    pub(super) async fn lookup(&self) -> sqlx::Result<Lookup> {
        self.lookup_in(&self.files, self.merged.clone()).await
    }

    async fn lookup_in(&self, of: &[File], merged: Arc<HashSet<Id>>) -> sqlx::Result<Lookup> {
        let is_over = Arc::new(AtomicBool::new(false));
        let mut files = Vec::with_capacity(of.len());
        let turn = async {
            // One after the other, so that no two lookups wait for each other.
            for file in of {
                files.push(file.pool.acquire().await?);
            }
            Ok(())
        };
        let in_time = tokio::time::timeout(TURN_LIMIT, turn).await;
        in_time.unwrap_or(Err(sqlx::Error::PoolTimedOut))?;
        let (started, limit) = (Instant::now(), self.time_limit);
        for db in &mut files {
            let is_over = is_over.clone();
            let goes_on = move || !is_over.load(Ordering::Relaxed) && started.elapsed() < limit;
            db.lock_handle().await?.set_progress_handler(STEPS, goes_on);
        }
        Ok(Lookup {
            files: Files { dbs: files, merged },
            is_over,
            started,
        })
    }

    /// Songs, albums and artists for the same words, for less than the three searches cost one by
    /// one.
    pub async fn search_all(
        &self,
        query: &str,
        limit: usize,
    ) -> (
        Result<Found<CatalogTrack>, MetadataError>,
        Result<Found<CatalogAlbum>, MetadataError>,
        Result<Found<CatalogArtist>, MetadataError>,
    ) {
        let shared = Shared::default();
        tokio::join!(
            self.tracks_for(Asked::new(query), limit, &shared),
            self.albums_for(Asked::new(query), limit, &shared),
            self.artists_for(query, limit, &shared),
        )
    }

    /// Like `find_tracks`, with how sure the rows are.
    pub async fn search_tracks(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Found<CatalogTrack>, MetadataError> {
        self.search_tracks_of(None, query, limit).await
    }

    /// The same for the songs of `artist` alone when given.
    pub async fn search_tracks_of(
        &self,
        artist: Option<&str>,
        query: &str,
        limit: usize,
    ) -> Result<Found<CatalogTrack>, MetadataError> {
        let asked = asked_of(artist, query);
        self.tracks_for(asked, limit, &Shared::default()).await
    }

    /// Like `find_albums`, with how sure the rows are.
    pub async fn search_albums(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Found<CatalogAlbum>, MetadataError> {
        self.search_albums_of(None, query, limit).await
    }

    /// The same for the albums of `artist` alone when given.
    pub async fn search_albums_of(
        &self,
        artist: Option<&str>,
        query: &str,
        limit: usize,
    ) -> Result<Found<CatalogAlbum>, MetadataError> {
        let asked = asked_of(artist, query);
        self.albums_for(asked, limit, &Shared::default()).await
    }

    /// Like `find_artists`, with how sure the rows are.
    pub async fn search_artists(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Found<CatalogArtist>, MetadataError> {
        self.artists_for(query, limit, &Shared::default()).await
    }

    async fn tracks_for(
        &self,
        asked: Option<Asked>,
        limit: usize,
        shared: &Shared,
    ) -> Result<Found<CatalogTrack>, MetadataError> {
        let Some(asked) = asked.filter(|_| limit > 0) else {
            return Ok(Found::nothing());
        };
        self.read(|mut lookup| {
            let asked = &asked;
            async move { self.search(&mut lookup).tracks(asked, limit, shared).await }
        })
        .await
    }

    async fn albums_for(
        &self,
        asked: Option<Asked>,
        limit: usize,
        shared: &Shared,
    ) -> Result<Found<CatalogAlbum>, MetadataError> {
        let Some(asked) = asked.filter(|_| limit > 0) else {
            return Ok(Found::nothing());
        };
        self.read(|mut lookup| {
            let asked = &asked;
            async move { self.search(&mut lookup).albums(asked, limit, shared).await }
        })
        .await
    }

    async fn artists_for(
        &self,
        query: &str,
        limit: usize,
        shared: &Shared,
    ) -> Result<Found<CatalogArtist>, MetadataError> {
        let Some(asked) = Asked::new(query).filter(|_| limit > 0) else {
            return Ok(Found::nothing());
        };
        self.read(|mut lookup| {
            let asked = &asked;
            async move { self.search(&mut lookup).artists(asked, limit, shared).await }
        })
        .await
    }

    fn search<'a>(&'a self, lookup: &'a mut Lookup) -> Search<'a> {
        Search {
            started: lookup.started,
            files: &mut lookup.files,
            codes: &self.codes,
            words: &self.words,
        }
    }

    /// None when there is no such release.
    async fn read_album(
        &self,
        mut lookup: Lookup,
        release: &str,
    ) -> sqlx::Result<Option<CatalogAlbumDetail>> {
        for db in &mut lookup.files.dbs {
            let found = self.album_in(db, release).await?;
            if found.is_some() {
                return Ok(found);
            }
        }
        Ok(None)
    }

    async fn album_in(
        &self,
        db: &mut SqliteConnection,
        release: &str,
    ) -> sqlx::Result<Option<CatalogAlbumDetail>> {
        let Some(edition) = rows::id_of(db, Kind::Edition, release).await? else {
            return Ok(None);
        };
        let album = rows::editions(db, &self.codes, &[edition]).await?;
        let album = album.into_iter().next().ok_or(sqlx::Error::RowNotFound)?;

        #[derive(FromRow)]
        struct Row {
            mbid: Vec<u8>,
            position: i64,
            disc: i64,
            title: String,
            credit: i64,
            length: Option<i64>,
            recording: Vec<u8>,
        }
        let sql = "SELECT t.mbid, t.position, m.disc, ifnull(t.title, r.title) AS title,
                          ifnull(t.credit, r.credit) AS credit, ifnull(t.length, r.length) AS length,
                          r.mbid AS recording
                     FROM edition e JOIN medium m ON m.id BETWEEN e.id AND e.id + e.tracks - 1
                     JOIN track t ON t.id BETWEEN m.id AND m.id + m.tracks - 1
                     JOIN recording r ON r.id = t.recording WHERE e.id = ? ORDER BY t.id";
        let rows = sqlx::query_as::<_, Row>(sql).bind(edition);
        let rows = rows.fetch_all(&mut *db).await?;
        let credits = Credits::load(db, rows.iter().map(|row| row.credit)).await?;
        let tracks = rows.into_iter().map(|row| {
            let recording = mbid_text(&row.recording);
            let key = CatalogKey::track(&album.id, &mbid_text(&row.mbid));
            let track = Track {
                id: recording.clone(),
                title: row.title,
                artist: credits.text(row.credit),
                album_id: Some(album.id.clone()),
                album_title: Some(album.title.clone()),
                release_date: album.release_date.clone(),
                duration: duration(row.length),
                mbid: Some(recording),
                release_mbid: Some(album.id.clone()),
                key: key.map(|key| key.to_string()),
                disc: Some(row.disc as u32),
                position: Some(row.position as u32),
            };
            CatalogTrack {
                artist_id: credits.first_artist(row.credit),
                release_group_mbid: album.release_group_mbid.clone(),
                ..CatalogTrack::from_mb_track(track, None)
            }
        });
        let tracks = tracks.collect();
        Ok(Some(CatalogAlbumDetail { album, tracks }))
    }

    /// None when there is no such artist.
    async fn read_artist(
        &self,
        mut lookup: Lookup,
        artist: ArtistRef<'_>,
        limit: usize,
    ) -> sqlx::Result<Option<ArtistCatalog>> {
        let files = &mut lookup.files;
        let mbid = match artist {
            ArtistRef::Name(name) => {
                let named = files.artists_named(&search_text(name)).await?;
                let first: Vec<Id> = named.iter().map(|(id, _)| *id).take(1).collect();
                let first = files.artists(&first).await?.into_iter().next();
                let Some(first) = first else {
                    return Ok(None);
                };
                first.id
            }
            ArtistRef::Mbid(mbid) => mbid.to_string(),
        };
        let own = files.ids_of(Kind::Artist, &mbid).await?;
        // The later file knows his later name.
        let latest: Vec<Id> = own.iter().rev().copied().collect();
        let Some(artist) = files.artists(&latest).await?.pop() else {
            return Ok(None);
        };
        let named = files.artists_named(&search_text(&artist.name)).await?;
        // An alias is no name of his own.
        let others = named
            .iter()
            .filter(|(other, is_own)| *is_own && !own.contains(other));
        let others: Vec<Id> = others.map(|(other, _)| *other).collect();

        let best_known = files.recordings_of(&own, TOP_TRACK_CANDIDATES).await?;
        let mut songs = files.songs(&NamesOfFiles::new(), &best_known).await?;
        without_twins(&mut songs);
        files.read_albums(&mut songs, &best_known).await?;
        songs.sort_by_key(|song| song.place);
        let homes: HashMap<Id, Option<i64>> =
            songs.iter().map(|song| (song.id, song.home)).collect();
        let top = top_songs(&songs, TOP_TRACKS).into_iter();
        let top: Vec<Place> = top.map(|song| (song, homes[&song])).collect();

        let discography = self.discography(files, &own, limit).await?;
        Ok(Some(ArtistCatalog {
            artist,
            provider: CatalogProvider::Musicbrainz,
            others: files.artists(&others).await?,
            top_tracks: files.tracks(&top).await?,
            albums: files.editions(&self.codes, &discography.editions).await?,
            albums_complete: discography.has_all_albums,
            singles_complete: discography.has_all_singles,
            stage: 0,
            pending: Vec::new(),
        }))
    }

    async fn discography(
        &self,
        files: &mut Files,
        artist: &[Id],
        limit: usize,
    ) -> sqlx::Result<Discography> {
        let rows = files.albums_of(artist, ALBUMS_READ + 1).await?;
        let is_whole = rows.len() <= ALBUMS_READ;

        type Row = AlbumOfArtist;
        let is_shown =
            |row: &Row| row.is_official && self.codes.primary(row.kind) != Some("Broadcast");
        let is_single = |row: &Row| self.codes.primary(row.kind) == Some("Single");
        let (mut singles, mut albums): (Vec<Row>, Vec<Row>) =
            rows.into_iter().filter(is_shown).partition(is_single);
        let has_all_albums = is_whole && albums.len() <= limit;
        albums.truncate(limit);
        let room = limit - albums.len();
        let has_all_singles = is_whole && singles.len() <= room;
        singles.truncate(room);

        albums.sort_by_cached_key(|row| {
            let place = |kind: &String| SECONDARY_TYPES.iter().position(|known| known == kind);
            let secondary = self.codes.secondary(row.kinds);
            let mut secondary: Vec<_> = secondary
                .iter()
                .map(|kind| place(kind).unwrap_or(SECONDARY_TYPES.len()))
                .collect();
            secondary.sort_unstable();
            let is_album = self.codes.primary(row.kind) == Some("Album");
            (
                !secondary.is_empty(),
                !is_album,
                secondary,
                by_date(row.date, &row.title),
                row.id,
            )
        });
        singles.sort_by_cached_key(|row| (by_date(row.date, &row.title), row.id));
        albums.append(&mut singles);
        Ok(Discography {
            editions: albums.iter().map(|row| row.main_edition).collect(),
            has_all_albums,
            has_all_singles,
        })
    }

    /// None when there is no such release or release group.
    async fn read_editions(
        &self,
        mut lookup: Lookup,
        of: EditionsOf<'_>,
    ) -> sqlx::Result<Option<Vec<AlbumEdition>>> {
        let album = match of {
            EditionsOf::Mbid(mbid) => lookup.files.album_with(mbid).await?,
            EditionsOf::Named { artist, title } => {
                let artist = canonical_artist_key(artist);
                let title = canonical_album_key(title);
                let asked = Asked::new(&format!("{artist} {title} ")).filter(|_| !title.is_empty());
                let Some(asked) = asked else {
                    return Ok(Some(Vec::new()));
                };
                let mut search = self.search(&mut lookup);
                let album = search.album_named(&asked, |album| {
                    let own_title = canonical_album_key(&album.title);
                    let own_artist = canonical_artist_key(&album.credit);
                    let is_it = edition_title_matches(&own_title, &title)
                        && edition_artist_matches(&own_artist, &artist);
                    let misses = [own_title != title, own_artist != artist];
                    is_it.then(|| misses.into_iter().filter(|miss| *miss).count() as u32)
                });
                match album.await? {
                    Some(album) => Some(album),
                    None => return Ok(Some(Vec::new())),
                }
            }
        };
        let Some(album) = album else {
            return Ok(None);
        };

        #[derive(FromRow)]
        struct Row {
            id: i64,
            mbid: Vec<u8>,
            title: String,
            date: Option<i64>,
            country: Option<String>,
            barcode: Option<String>,
            status: Option<i64>,
            note: Option<String>,
            tracks: i64,
            release_group: Vec<u8>,
        }
        let sql = "SELECT e.id, e.mbid, ifnull(e.title, a.title) AS title, e.date, e.country,
                          e.barcode, e.status, e.note, e.tracks, a.mbid AS release_group
                     FROM album a JOIN edition e
                       ON e.id BETWEEN a.main_edition AND a.last_edition
                    WHERE a.id = ? ORDER BY e.id LIMIT ?";
        let db = lookup.files.of(album.file);
        let rows = sqlx::query_as::<_, Row>(sql)
            .bind(album.row)
            .bind(EDITIONS_READ);
        let mut rows = rows.fetch_all(&mut *db).await?;
        // The official ones come first, then the ones that nobody gave a status.
        let shown = rows.first().and_then(|main| main.status);
        rows.retain(|row| row.status == shown && shown.is_none_or(|s| s == STATUS_OFFICIAL));
        let ids: Vec<i64> = rows.iter().map(|row| row.id).collect();
        let mut formats = rows::formats(db, &self.codes, &ids).await?;
        let editions = rows.into_iter().map(|row| {
            let date = row.date.map(decode_date);
            AlbumEdition {
                id: mbid_text(&row.mbid),
                title: row.title,
                year: date.as_ref().map(|date| date[..4].to_string()),
                country: row.country,
                disambiguation: row.note,
                track_count: row.tracks as u32,
                format: formats.remove(&row.id),
                release_group_id: Some(mbid_text(&row.release_group)),
                date,
                barcode: row.barcode,
            }
        });
        Ok(Some(list_editions(editions.collect())))
    }

    async fn read_key(&self, mut lookup: Lookup, key: &CatalogKey) -> sqlx::Result<TrackFound> {
        for db in &mut lookup.files.dbs {
            let found = self.key_in(db, key).await?;
            if found != TrackFound::Gone {
                return Ok(found);
            }
        }
        Ok(TrackFound::Gone)
    }

    async fn key_in(
        &self,
        db: &mut SqliteConnection,
        key: &CatalogKey,
    ) -> sqlx::Result<TrackFound> {
        let Some(edition) = rows::id_of(db, Kind::Edition, key.release()).await? else {
            return Ok(TrackFound::Gone);
        };
        let ids = match key {
            CatalogKey::Track { track, .. } => {
                let merged = rows::id_of(db, Kind::Track, track).await?;
                let sql = "SELECT t.id FROM edition e
                             JOIN track t ON t.id BETWEEN e.id AND e.id + e.tracks - 1
                            WHERE e.id = ? AND (t.mbid = ? OR t.id = ?)";
                let ids = sqlx::query_scalar(sql).bind(edition);
                let mbid = encode_mbid(track).unwrap_or_default();
                let ids = ids.bind(mbid.to_vec()).bind(merged);
                ids.fetch_all(&mut *db).await?
            }
            CatalogKey::Recording { recording, .. } => {
                let merged = rows::id_of(db, Kind::Recording, recording).await?;
                let sql = "SELECT r.id FROM edition e
                             JOIN track t ON t.id BETWEEN e.id AND e.id + e.tracks - 1
                             JOIN recording r ON r.id = t.recording
                            WHERE e.id = ? AND (r.mbid = ? OR r.id = ?) LIMIT 1";
                let id = sqlx::query_scalar(sql).bind(edition);
                let mbid = encode_mbid(recording).unwrap_or_default();
                let id = id.bind(mbid.to_vec()).bind(merged);
                let id: Option<i64> = id.fetch_optional(&mut *db).await?;
                // The release that was shown, then the home, then those of the best known albums.
                let sql = "SELECT track FROM (SELECT home AS track FROM recording WHERE id = ?1
                                              UNION SELECT track FROM appearance WHERE recording = ?1)
                            WHERE track NOT NULL
                            ORDER BY track NOT BETWEEN ?2 AND ?2 + (SELECT tracks FROM edition WHERE id = ?2) - 1,
                                     track != (SELECT home FROM recording WHERE id = ?1), track
                            LIMIT ?3";
                let tracks = sqlx::query_scalar(sql).bind(id.or(merged)).bind(edition);
                let tracks = tracks.bind(MAX_OCCURRENCES as i64);
                tracks.fetch_all(&mut *db).await?
            }
        };
        let mut found = self.occurrences(db, &ids).await?;
        Ok(match found.len() {
            0 => TrackFound::Gone,
            1 => TrackFound::One(Box::new(found.remove(0))),
            _ => TrackFound::Several(found),
        })
    }

    /// Everything known of the tracks `ids`, in that order.
    async fn occurrences(
        &self,
        db: &mut SqliteConnection,
        ids: &[i64],
    ) -> sqlx::Result<Vec<TrackOccurrence>> {
        #[derive(FromRow)]
        struct Row {
            mbid: Vec<u8>,
            position: i64,
            title: Option<String>,
            credit: i64,
            length: Option<i64>,
            recording_id: i64,
            recording: Vec<u8>,
            recording_title: String,
            recording_note: Option<String>,
            flags: i64,
            disc: i64,
            on_disc: i64,
            edition_id: i64,
            release: Vec<u8>,
            release_title: String,
            release_credit: i64,
            date: Option<i64>,
            country: Option<String>,
            barcode: Option<String>,
            note: Option<String>,
            discs: i64,
            release_group: Vec<u8>,
            kind: Option<i64>,
            kinds: i64,
        }
        let sql = "SELECT t.mbid, t.position, t.title, ifnull(t.credit, r.credit) AS credit,
                          ifnull(t.length, r.length) AS length, r.id AS recording_id,
                          r.mbid AS recording, r.title AS recording_title,
                          r.note AS recording_note, r.flags, m.disc, m.tracks AS on_disc,
                          e.id AS edition_id, e.mbid AS release,
                          ifnull(e.title, a.title) AS release_title,
                          ifnull(e.credit, a.credit) AS release_credit, e.date, e.country,
                          e.barcode, e.note, e.discs, a.mbid AS release_group, a.kind, a.kinds
                     FROM json_each(?) j CROSS JOIN track t ON t.id = j.value
                     JOIN recording r ON r.id = t.recording
                     JOIN medium m ON m.id = (SELECT max(id) FROM medium WHERE id <= t.id)
                     JOIN edition e ON e.id = (SELECT max(id) FROM edition WHERE id <= t.id)
                     JOIN album a ON a.id = e.album ORDER BY j.key";
        let rows = sqlx::query_as::<_, Row>(sql).bind(json_list(ids));
        let rows = rows.fetch_all(&mut *db).await?;
        let of_rows = rows.iter().flat_map(|row| [row.credit, row.release_credit]);
        let credits = Credits::load(db, of_rows).await?;
        let editions: Vec<i64> = rows.iter().map(|row| row.edition_id).collect();
        let formats = rows::formats(db, &self.codes, &editions).await?;

        let mut found = Vec::with_capacity(rows.len());
        for row in rows {
            let codes =
                sqlx::query_scalar("SELECT code FROM isrc WHERE recording = ? ORDER BY code");
            let isrcs = codes.bind(row.recording_id).fetch_all(&mut *db).await?;
            let release_mbid = mbid_text(&row.release);
            let release_track_mbid = mbid_text(&row.mbid);
            let key = CatalogKey::track(&release_mbid, &release_track_mbid);
            let notes = [&row.recording_note, &row.note];
            let is_explicit = notes
                .into_iter()
                .flatten()
                .find_map(|note| is_explicit(note));
            found.push(TrackOccurrence {
                key: key.ok_or(sqlx::Error::RowNotFound)?,
                recording_mbid: mbid_text(&row.recording),
                release_mbid,
                release_track_mbid,
                release_group_mbid: Some(mbid_text(&row.release_group)),
                title: row.title.unwrap_or_else(|| row.recording_title.clone()),
                recording_title: row.recording_title,
                recording_note: row.recording_note,
                credits: credits.artists(row.credit),
                release_title: row.release_title,
                release_credits: credits.artists(row.release_credit),
                release_types: self.codes.release_types(row.kind, row.kinds),
                is_explicit,
                edition: row.note,
                date: row.date.map(decode_date),
                country: row.country,
                format: formats.get(&row.edition_id).cloned(),
                barcode: row.barcode,
                disc: row.disc as u32,
                disc_count: row.discs as u32,
                position: row.position as u32,
                track_count: row.on_disc as u32,
                duration_ms: row.length.and_then(|ms| u32::try_from(ms).ok()),
                isrcs,
                variant: RecordingFlags::decode(row.flags).variant,
            });
        }
        Ok(found)
    }

    /// The release with this MBID and everything known of its tracks. None when there is none.
    pub async fn whole_release(&self, mbid: &str) -> Result<Option<WholeRelease>, MetadataError> {
        self.read(|lookup| self.read_whole_release(lookup, mbid)).await
    }

    async fn read_whole_release(
        &self,
        mut lookup: Lookup,
        mbid: &str,
    ) -> sqlx::Result<Option<WholeRelease>> {
        for db in &mut lookup.files.dbs {
            if let Some(edition) = rows::id_of(db, Kind::Edition, mbid).await? {
                return Ok(Some(self.whole_release_in(db, edition).await?));
            }
        }
        Ok(None)
    }

    async fn whole_release_in(
        &self,
        db: &mut SqliteConnection,
        edition: i64,
    ) -> sqlx::Result<WholeRelease> {
        let sql = "SELECT c.name, a.date FROM edition e JOIN album a ON a.id = e.album
                     LEFT JOIN code c ON c.of = ? AND c.id = e.status WHERE e.id = ?";
        let row = sqlx::query_as(sql).bind(CodeOf::EditionStatus as i64);
        let row: (Option<String>, Option<i64>) = row.bind(edition).fetch_one(&mut *db).await?;
        let (status, first_date) = row;

        let sql = "SELECT m.disc, m.format, m.title FROM edition e
                     JOIN medium m ON m.id BETWEEN e.id AND e.id + e.tracks - 1
                    WHERE e.id = ? ORDER BY m.id";
        let discs = sqlx::query_as::<_, (i64, Option<i64>, Option<String>)>(sql).bind(edition);
        let discs = discs.fetch_all(&mut *db).await?.into_iter();
        let discs = discs.map(|(number, format, title)| Disc {
            number: number as u32,
            format: format.and_then(|format| self.codes.format(format).map(str::to_string)),
            title,
        });

        let sql = "SELECT t.id FROM edition e JOIN track t
                       ON t.id BETWEEN e.id AND e.id + e.tracks - 1 WHERE e.id = ? ORDER BY t.id";
        let tracks: Vec<i64> = sqlx::query_scalar(sql)
            .bind(edition)
            .fetch_all(&mut *db)
            .await?;
        Ok(WholeRelease {
            status,
            first_date: first_date.map(decode_date),
            discs: discs.collect(),
            tracks: self.occurrences(db, &tracks).await?,
        })
    }

    /// None when nothing is linked to it.
    async fn read_linked(
        &self,
        mut lookup: Lookup,
        id: DeezerId,
    ) -> sqlx::Result<Option<LinkedToDeezer>> {
        for db in &mut lookup.files.dbs {
            let found = self.linked_in(db, id).await?;
            if found.is_some() {
                return Ok(found);
            }
        }
        Ok(None)
    }

    async fn linked_in(
        &self,
        db: &mut SqliteConnection,
        id: DeezerId,
    ) -> sqlx::Result<Option<LinkedToDeezer>> {
        let (kind, number) = match id {
            DeezerId::Album(number) => (Kind::Edition, number),
            DeezerId::Artist(number) => (Kind::Artist, number),
            DeezerId::Track(number) => (Kind::Recording, number),
        };
        let ids = sqlx::query_scalar("SELECT id FROM deezer WHERE kind = ? AND number = ?");
        let ids = ids.bind(kind as i64).bind(i64::try_from(number).ok());
        let ids: Vec<i64> = ids.fetch_all(&mut *db).await?;
        if ids.is_empty() {
            return Ok(None);
        }
        Ok(Some(match id {
            DeezerId::Album(_) => {
                LinkedToDeezer::Albums(rows::editions(db, &self.codes, &ids).await?)
            }
            DeezerId::Artist(_) => LinkedToDeezer::Artists(rows::artists(db, &ids).await?),
            DeezerId::Track(_) => {
                let homes = rows::homes(db, &ids).await?;
                LinkedToDeezer::Tracks(rows::tracks(db, &homes).await?)
            }
        }))
    }
}

struct Discography {
    /// The main editions, first of the albums and EPs, then of the singles.
    editions: Vec<Id>,
    has_all_albums: bool,
    has_all_singles: bool,
}

/// Oldest first, the undated last.
fn by_date(date: Option<i64>, title: &str) -> (bool, Option<i64>, String) {
    (date.is_none(), date, fold_search_text(title))
}

/// None when the note says neither.
fn is_explicit(note: &str) -> Option<bool> {
    let note = fold_search_text(note);
    note.split(' ').find_map(|word| match word {
        "explicit" => Some(true),
        "clean" | "censored" => Some(false),
        _ => None,
    })
}

#[async_trait]
impl CatalogReader for LocalCatalog {
    fn generation(&self) -> Option<&str> {
        Some(&self.files[0].generation)
    }

    async fn find_tracks(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<CatalogTrack>, MetadataError> {
        Ok(self.search_tracks(query, limit).await?.rows)
    }

    async fn find_albums(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<CatalogAlbum>, MetadataError> {
        Ok(self.search_albums(query, limit).await?.rows)
    }

    async fn find_artists(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<CatalogArtist>, MetadataError> {
        Ok(self.search_artists(query, limit).await?.rows)
    }

    async fn album_detail(&self, release_mbid: &str) -> Result<CatalogAlbumDetail, MetadataError> {
        let found = self
            .read(|lookup| self.read_album(lookup, release_mbid))
            .await?;
        found.ok_or_else(|| not_found(format!("no release {release_mbid}")))
    }

    async fn artist_catalog(
        &self,
        artist: ArtistRef<'_>,
        limit: usize,
    ) -> Result<ArtistCatalog, MetadataError> {
        let found = self
            .read(|lookup| self.read_artist(lookup, artist, limit))
            .await?;
        found.ok_or_else(|| not_found(format!("no artist for {artist:?}")))
    }

    async fn editions(&self, of: EditionsOf<'_>) -> Result<Vec<AlbumEdition>, MetadataError> {
        let found = self.read(|lookup| self.read_editions(lookup, of)).await?;
        found.ok_or_else(|| not_found(format!("no album for {of:?}")))
    }

    async fn find_by_key(&self, key: &CatalogKey) -> Result<TrackFound, MetadataError> {
        self.read(|lookup| self.read_key(lookup, key)).await
    }

    async fn linked_to_deezer(&self, id: DeezerId) -> Result<LinkedToDeezer, MetadataError> {
        let found = self.read(|lookup| self.read_linked(lookup, id)).await?;
        found.ok_or_else(|| not_found(format!("nothing is linked to {id:?}")))
    }
}
