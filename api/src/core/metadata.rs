//! What is known of music outside the library: search, albums, artists and an album query's
//! tracklist.

use std::future::Future;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use shared::catalog_key::{canonical_mbid, CatalogKey};
use shared::catalog_search::CATALOG_PAGE_WAIT_SECS;
use shared::download::DownloadQuery;
use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};
use shared::metadata::{
    AlbumEdition, AlbumWithTracks, ArtistCatalog, ArtistSummary, CatalogAlbum,
    CatalogAlbumDetail, CatalogArtist, CatalogProvider, CatalogTrack, Discography, SearchResult, Track,
    UnifiedCatalogSearch,
};
use soulbeet::catalog_track::{ArtistRef, DeezerId, EditionsOf, LinkedToDeezer, TrackFound};
use soulbeet::known_facts::KnownFacts;
use soulbeet::local_catalog;
use soulbeet::musicbrainz::{
    self, ArtistAlbums, ArtistMatch, MusicBrainzProvider, RecordingReleases,
};
use soulbeet::{MetadataError, MetadataProvider};
use tracing::warn;

use super::catalog_readers::{Readers, KEPT};
use super::late_albums::{self, Late, LateAlbums};
use super::running_searches::{too_slow, Ask, Question, RunningSearches};
use super::{old_ids, staged_search};

/// Which provider search runs: search_albums or search_tracks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchKind {
    Albums,
    Tracks,
}

/// Results the web UI's searches ask for.
pub(crate) const SEARCH_LIMIT: usize = 25;

/// Default result count per section for unified catalog search.
pub const UNIFIED_SEARCH_LIMIT: usize = 20;

/// Maximum number of Unicode scalar values accepted for a metadata search query.
pub const MAX_SEARCH_QUERY_CHARS: usize = 256;

/// Rows the web UI's artist-only search shows.
pub(crate) const DISCOGRAPHY_LIMIT: usize = musicbrainz::DISCOGRAPHY_MAX;

/// Shorter than what the clients wait, so that they hear it from the server.
const PAGE_DEADLINE: Duration = Duration::from_secs(CATALOG_PAGE_WAIT_SECS - 1);

/// How long a plain list of albums waits for those that the catalog on this server lacks.
const LATE_WAIT: Duration = Duration::from_secs(5);

static LATE: LazyLock<LateAlbums> = LazyLock::new(|| LateAlbums::kept_in(KEPT.clone()));

static SEARCHES: LazyLock<RunningSearches> = LazyLock::new(RunningSearches::default);

fn truncate_chars(s: &str, max_chars: usize) -> &str {
    match s.char_indices().nth(max_chars) {
        Some((idx, _)) => &s[..idx],
        None => s,
    }
}

fn bound_query(query: &str) -> &str {
    truncate_chars(query.trim(), MAX_SEARCH_QUERY_CHARS).trim()
}

pub(crate) fn provider_failure(e: &MetadataError) -> Failure {
    e.failure(Stage::Metadata, e.to_string())
}

/// For the pages that a listener waits for.
async fn in_time<T>(answer: impl Future<Output = Result<T, Failure>>) -> Result<T, Failure> {
    let in_time = tokio::time::timeout(PAGE_DEADLINE, answer).await;
    in_time.unwrap_or_else(|_| Err(too_slow(true)))
}

/// Tracks, albums and artists for the words of a search box. `provider` is given to ask
/// MusicBrainz itself. `seen` is the stage that is shown already, to get the next one as soon as
/// it is there; without it the answer comes once, as whole as it is in time.
pub async fn search_unified(
    query: &str,
    provider: Option<CatalogProvider>,
    limit: usize,
    seen: Option<u32>,
) -> Result<UnifiedCatalogSearch, Failure> {
    search_with(&SEARCHES, Readers::now(), (query, provider, limit), seen).await
}

pub(super) async fn search_with(
    searches: &RunningSearches,
    readers: Readers,
    (query, provider, limit): (&str, Option<CatalogProvider>, usize),
    seen: Option<u32>,
) -> Result<UnifiedCatalogSearch, Failure> {
    let ask = Ask {
        words: bound_query(query).to_string(),
        only_musicbrainz: provider == Some(CatalogProvider::Musicbrainz),
        limit: limit.clamp(1, 50),
    };
    if ask.words.is_empty() {
        return Ok(staged_search::blank_answer(ask.words));
    }
    let question = Question {
        ask: ask.clone(),
        generation: readers.generation(),
    };
    let search = |progress| staged_search::search(readers, ask, progress);
    searches.answer(question, seen, search).await
}

/// Albums or tracks that `query` names, of `artist` when given.
pub async fn search(
    kind: SearchKind,
    artist: Option<&str>,
    query: &str,
    limit: usize,
) -> Result<Vec<SearchResult>, Failure> {
    let live = MusicBrainzProvider::new();
    search_in(&Readers::now(), &live, kind, artist, query, limit).await
}

async fn search_in(
    readers: &Readers,
    live: &dyn MetadataProvider,
    kind: SearchKind,
    artist: Option<&str>,
    query: &str,
    limit: usize,
) -> Result<Vec<SearchResult>, Failure> {
    let query = bound_query(query);
    let artist = artist.map(bound_query).filter(|s| !s.is_empty());
    if let Some(local) = &readers.local {
        let catalog = &local.catalog;
        let found = match kind {
            SearchKind::Albums => (catalog.search_albums_of(artist, query, limit).await)
                .map(|found| sure_rows(found, |album| SearchResult::Album(album.to_album()))),
            SearchKind::Tracks => (catalog.search_tracks_of(artist, query, limit).await)
                .map(|found| sure_rows(found, |track| SearchResult::Track(track.to_track()))),
        };
        match found {
            Ok(Some(rows)) => return Ok(rows),
            Ok(None) => {}
            Err(e) => warn!("Asking MusicBrainz in place of the music catalog: {e}"),
        }
    }
    match kind {
        SearchKind::Albums => live.search_albums(artist, query, limit).await,
        SearchKind::Tracks => live.search_tracks(artist, query, limit).await,
    }
    .map_err(|e| provider_failure(&e))
}

/// None when MusicBrainz may well know better.
fn sure_rows<T>(
    found: local_catalog::Found<T>,
    row: impl Fn(T) -> SearchResult,
) -> Option<Vec<SearchResult>> {
    (!found.is_weak()).then(|| found.rows.into_iter().map(row).collect())
}

/// The release `id` with its tracks, see `album_detail`.
pub async fn album(id: &str, known: KnownFacts<'_>) -> Result<AlbumWithTracks, Failure> {
    let detail = album_detail(id, known).await?;
    Ok(AlbumWithTracks {
        album: detail.album.to_album(),
        tracks: detail.tracks.iter().map(CatalogTrack::to_track).collect(),
    })
}

/// The release `id` with its tracks in order. An id that Soulbeet kept from a catalog it no longer
/// reads opens only when `known` singles out one release.
pub async fn album_detail(
    id: &str,
    known: KnownFacts<'_>,
) -> Result<CatalogAlbumDetail, Failure> {
    in_time(album_detail_in(&Readers::now(), id, known)).await
}

async fn album_detail_in(
    readers: &Readers,
    id: &str,
    known: KnownFacts<'_>,
) -> Result<CatalogAlbumDetail, Failure> {
    let mbid = old_ids::release_mbid(readers, id, known).await?;
    let found = readers.ask(
        |reader| reader.album_detail(&mbid),
        |album| !album.tracks.is_empty(),
    );
    found.await.map_err(|e| provider_failure(&e))
}

/// The artist `id`, or the best known one called `name` when there is no id. None when there is no
/// such artist. `seen` is the stage that is shown already, to get the albums that the catalog on
/// this server lacks once MusicBrainz told them. Without it the page comes at once.
pub async fn artist_catalog(
    id: &str,
    name: Option<&str>,
    seen: Option<u32>,
) -> Result<Option<ArtistCatalog>, Failure> {
    let (asked, readers) = (Instant::now(), Readers::now());
    let Some(page) = in_time(artist_catalog_in(&readers, id, name)).await? else {
        return Ok(None);
    };
    let wait = PAGE_DEADLINE.saturating_sub(asked.elapsed());
    Ok(Some(LATE.stage(&readers, page, seen.unwrap_or(0), wait).await))
}

async fn artist_catalog_in(
    readers: &Readers,
    id: &str,
    name: Option<&str>,
) -> Result<Option<ArtistCatalog>, Failure> {
    let id = id.trim();
    let name = name.map(bound_query).filter(|name| !name.is_empty());
    let mbid = match (canonical_mbid(id), DeezerId::parse(id)) {
        (Some(mbid), _) => Some(mbid),
        (None, Some(old @ DeezerId::Artist(_))) => {
            let known = KnownFacts::named(name, None);
            Some(old_ids::artist_mbid(readers, old, known).await?)
        }
        _ => None,
    };
    let artist = match (&mbid, name.unwrap_or(bound_query(id))) {
        (Some(mbid), _) => ArtistRef::Mbid(mbid),
        (None, "") => return Ok(None),
        (None, name) => ArtistRef::Name(name),
    };
    match read_artist(readers, artist, DISCOGRAPHY_LIMIT).await {
        Err(MetadataError::NotFound { .. }) => Ok(None),
        found => found.map(Some).map_err(|e| provider_failure(&e)),
    }
}

async fn read_artist(
    readers: &Readers,
    artist: ArtistRef<'_>,
    limit: usize,
) -> Result<ArtistCatalog, MetadataError> {
    readers.ask(|reader| reader.artist_catalog(artist, limit), |_| true).await
}

/// Every official pressing of the album with the MBID `id`, else of the one that is called `title`.
pub async fn editions(
    id: Option<&str>,
    artist: Option<&str>,
    title: Option<&str>,
) -> Result<Vec<AlbumEdition>, Failure> {
    in_time(editions_in(&Readers::now(), id, artist, title)).await
}

async fn editions_in(
    readers: &Readers,
    id: Option<&str>,
    artist: Option<&str>,
    title: Option<&str>,
) -> Result<Vec<AlbumEdition>, Failure> {
    let mbid = id.and_then(canonical_mbid);
    let known = KnownFacts::named(artist, title);
    let of = match (&mbid, known.artist, known.title) {
        (Some(mbid), ..) => EditionsOf::Mbid(mbid),
        (None, Some(artist), Some(title)) => EditionsOf::Named { artist, title },
        _ => {
            return Err(Failure::new(
                FailureCode::InvalidInput,
                Stage::Input,
                RetryAdvice::NotRetryable,
                "Provide a MusicBrainz release/release-group ID or both artist and album title to list editions.",
            ))
        }
    };
    let found = readers.ask(|reader| reader.editions(of), |editions| !editions.is_empty());
    found.await.map_err(|e| provider_failure(&e))
}

/// The song that `key` names, looked up again in the active catalog.
pub async fn find_track(key: &CatalogKey) -> Result<TrackFound, Failure> {
    find_track_in(&Readers::now(), key).await
}

async fn find_track_in(readers: &Readers, key: &CatalogKey) -> Result<TrackFound, Failure> {
    let found = readers.ask(
        |reader| reader.find_by_key(key),
        |found| *found != TrackFound::Gone,
    );
    found.await.map_err(|e| provider_failure(&e))
}

/// The song that was kept as `track`: by its key, else by an id of a catalog that Soulbeet no
/// longer reads when only one song agrees with everything kept. `Gone` leaves the caller with
/// the names it has.
pub async fn find_kept_track(track: &Track) -> Result<TrackFound, Failure> {
    find_kept_track_in(&Readers::now(), track).await
}

async fn find_kept_track_in(readers: &Readers, track: &Track) -> Result<TrackFound, Failure> {
    let key = match track.key.as_deref().and_then(|key| key.parse().ok()) {
        Some(key) => Some(key),
        None => match DeezerId::parse(&track.id) {
            Some(old @ DeezerId::Track(_)) => old_track_key(readers, old, track).await?,
            _ => None,
        },
    };
    match key {
        Some(key) => find_track_in(readers, &key).await,
        None => Ok(TrackFound::Gone),
    }
}

async fn old_track_key(
    readers: &Readers,
    old: DeezerId,
    track: &Track,
) -> Result<Option<CatalogKey>, Failure> {
    let LinkedToDeezer::Tracks(mut tracks) = old_ids::linked(readers, old).await? else {
        return Ok(None);
    };
    let known = KnownFacts::of_track(track);
    tracks.retain(|track| known.fit_track(track));
    let [track] = tracks.as_slice() else {
        return Ok(None);
    };
    Ok(track.key.as_deref().and_then(|key| key.parse().ok()))
}

/// Artists by name or alias. Only MusicBrainz has all that is known of them, so the catalog on this
/// server answers with their names alone, and only when MusicBrainz cannot be asked.
pub async fn artists(query: &str, limit: u8) -> Result<Vec<ArtistMatch>, Failure> {
    let query = bound_query(query);
    let e = match musicbrainz::search_artists(query, limit).await {
        Ok(found) => return Ok(found),
        Err(e) => e,
    };
    artists_beside(&Readers::now(), query, limit).await.ok_or_else(|| provider_failure(&e))
}

async fn artists_beside(readers: &Readers, query: &str, limit: u8) -> Option<Vec<ArtistMatch>> {
    let catalog = &readers.local.as_ref()?.catalog;
    let found = catalog.search_artists(query, limit.into()).await.ok()?;
    let named = |artist: CatalogArtist| ArtistMatch {
        mbid: artist.id,
        sort_name: artist.name.clone(),
        name: artist.name,
        disambiguation: artist.disambiguation,
        artist_type: None,
        country: None,
        begin: None,
        end: None,
        aliases: Vec::new(),
    };
    (!found.is_weak()).then(|| found.rows.into_iter().map(named).collect())
}

/// The first `limit` rows of the artist named `name`, its albums and EPs
/// then its singles, or of the one
/// of that name whose MBID is `chosen`; `ArtistAlbums` says when no artist has
/// that name, or none of them is `chosen`.
pub async fn discography(
    name: &str,
    chosen: Option<&str>,
    limit: usize,
) -> Result<ArtistAlbums, Failure> {
    let readers = Readers::now();
    if let Some(found) = local_discography(&readers, name, chosen, limit).await {
        let found = with_late_albums(&LATE, &readers, found, limit).await;
        return Ok(ArtistAlbums::Found(found));
    }
    musicbrainz::discography(name, chosen, limit)
        .await
        .map_err(|e| provider_failure(&e))
}

/// None when the catalog on this server does not know the artist.
async fn local_discography(
    readers: &Readers,
    name: &str,
    chosen: Option<&str>,
    limit: usize,
) -> Option<ArtistCatalog> {
    use soulbeet::CatalogReader;

    let catalog = &readers.local.as_ref()?.catalog;
    let mut found = catalog.artist_catalog(ArtistRef::Name(name), limit).await.ok()?;
    if let Some(chosen) = chosen.filter(|chosen| *chosen != found.artist.id) {
        found.others.iter().find(|other| other.id == chosen)?;
        found = catalog.artist_catalog(ArtistRef::Mbid(chosen), limit).await.ok()?;
    }
    Some(found)
}

async fn with_late_albums(
    late: &LateAlbums,
    readers: &Readers,
    mut page: ArtistCatalog,
    limit: usize,
) -> Discography {
    // A shorter list has the best known albums, which make no room for others.
    if page.albums_complete && page.singles_complete {
        if let Late::Known(late) = late.find(readers, &page.artist.id, LATE_WAIT).await {
            late_albums::add(&mut page, late);
        }
    }
    plain_discography(page, limit)
}

/// The first `limit` rows of `page`.
fn plain_discography(mut page: ArtistCatalog, limit: usize) -> Discography {
    let is_single = |album: &CatalogAlbum| {
        let types = album.release_types.as_deref().unwrap_or_default();
        types.iter().any(|kind| kind == "Single")
    };
    for cut in page.albums.drain(limit.min(page.albums.len())..) {
        page.singles_complete = false;
        page.albums_complete &= is_single(&cut);
    }
    let summary = |artist: CatalogArtist| ArtistSummary {
        mbid: artist.id,
        name: artist.name,
        disambiguation: artist.disambiguation,
    };
    Discography {
        artist: summary(page.artist),
        others: page.others.into_iter().map(summary).collect(),
        albums: page.albums.iter().map(|album| album.to_album()).collect(),
        albums_complete: page.albums_complete,
        singles_complete: page.singles_complete,
    }
}

/// The recording `mbid` on MusicBrainz and a page of the releases it is on.
pub async fn recording_releases(
    mbid: &str,
    offset: u16,
    limit: u8,
) -> Result<RecordingReleases, Failure> {
    musicbrainz::recording_releases(mbid, offset, limit)
        .await
        .map_err(|e| provider_failure(&e))
}

/// Album queries arrive from the UI with an empty track list; source matching scores candidate
/// files against expected track titles, so the album's own tracklist is read before searching.
/// One that is there already stays. Fails only for an album query.
pub async fn hydrate_album_tracks(query: &mut DownloadQuery) -> Result<(), Failure> {
    hydrate_in(&Readers::now(), query).await
}

/// Reads the tracklist from the catalog on this server when it has the album, so that a request
/// keeps it from the start. Nothing is asked over the network.
pub async fn hydrate_from_here(query: &mut DownloadQuery) {
    hydrate_from(&Readers::now(), query).await
}

async fn hydrate_from(readers: &Readers, query: &mut DownloadQuery) {
    use soulbeet::CatalogReader;

    let Some(local) = &readers.local else { return };
    let album = query.album.as_ref().filter(|_| query.tracks.is_empty());
    let Some(mbid) = album.and_then(|album| canonical_mbid(&album.id)) else {
        return;
    };
    if let Ok(found) = local.catalog.album_detail(&mbid).await {
        query.tracks = found.tracks.iter().map(CatalogTrack::to_track).collect();
    }
}

async fn hydrate_in(
    readers: &Readers,
    query: &mut DownloadQuery,
) -> Result<(), Failure> {
    let Some(album) = query.album.as_ref().filter(|_| query.tracks.is_empty()) else {
        return Ok(());
    };
    let found = album_detail_in(readers, &album.id, KnownFacts::of_album(album)).await;
    let detail = found.map_err(|f| no_tracklist(&album.title, f))?;
    query.tracks = detail.tracks.iter().map(CatalogTrack::to_track).collect();
    Ok(())
}

/// Why the album called `title` cannot be looked for. That it can no longer be opened says enough.
pub(crate) fn no_tracklist(title: &str, f: Failure) -> Failure {
    if f.code == FailureCode::MetadataNotFound && f.cause.is_none() {
        return f;
    }
    let message = format!("could not resolve tracklist for '{title}': {}", f.message);
    f.with_message(message)
}

#[cfg(test)]
mod tests {
    use async_trait::async_trait;
    use shared::failure::Service;
    use shared::metadata::Album;
    use soulbeet::catalog_track::LateAlbum;

    use super::*;
    use crate::core::catalog_readers::test_readers::{
        album, mbid, track, with_catalog, without_catalog, FakeLive,
    };
    use crate::db::test_db;
    use crate::models::knowledge_cache::SqliteKnowledgeCache;

    const NOTHING_KNOWN: KnownFacts<'static> = KnownFacts {
        artist: None,
        title: None,
        album: None,
        duration_s: None,
    };

    fn kept_album(id: &str, title: &str, artist: &str) -> Album {
        Album {
            id: id.into(),
            title: title.into(),
            artist: artist.into(),
            release_date: None,
            mbid: None,
            cover_url: None,
            release_types: None,
            first_release_date: None,
        }
    }

    fn kept_track(id: &str, title: &str, artist: &str) -> Track {
        serde_json::from_value(serde_json::json!({
            "id": id, "title": title, "artist": artist,
        }))
        .unwrap()
    }

    fn live_album(id: &str) -> CatalogAlbumDetail {
        CatalogAlbumDetail {
            album: album(id, "Live only", "Somebody"),
            tracks: vec![track("t1", "First", "Somebody")],
        }
    }

    /// Answers with one row that says what was asked.
    struct Echo;

    #[async_trait]
    impl MetadataProvider for Echo {
        async fn search_albums(
            &self,
            artist: Option<&str>,
            query: &str,
            limit: usize,
        ) -> Result<Vec<SearchResult>, MetadataError> {
            let title = format!("{query} {limit}");
            let echo = kept_album("asked", &title, artist.unwrap_or_default());
            Ok(vec![SearchResult::Album(echo)])
        }

        async fn search_tracks(
            &self,
            artist: Option<&str>,
            query: &str,
            limit: usize,
        ) -> Result<Vec<SearchResult>, MetadataError> {
            let title = format!("{query} {limit}");
            let echo = kept_track("asked", &title, artist.unwrap_or_default());
            Ok(vec![SearchResult::Track(echo)])
        }
    }

    #[tokio::test]
    async fn a_plain_search_answers_from_here_or_asks_musicbrainz() {
        let (readers, _) = with_catalog(FakeLive::default()).await;
        let find = |kind, artist, query| search_in(&readers, &Echo, kind, artist, query, 5);
        let found = find(SearchKind::Albums, Some("daft punk"), "discovery").await;
        let SearchResult::Album(first) = &found.unwrap()[0] else {
            panic!("an album was asked for");
        };
        assert_eq!(first.id, mbid('c', 5));

        let found = find(SearchKind::Tracks, Some(" "), "zzyzx").await;
        let SearchResult::Track(asked) = &found.unwrap()[0] else {
            panic!("a song was asked for");
        };
        assert_eq!((asked.title.as_str(), asked.artist.as_str()), ("zzyzx 5", ""));
    }

    #[tokio::test]
    async fn a_search_for_an_artist_lists_nobody_elses_songs_and_albums() {
        let (readers, _) = with_catalog(FakeLive::default()).await;
        let find = |kind, artist, query| search_in(&readers, &Echo, kind, Some(artist), query, 5);
        let ids = |found: Vec<SearchResult>| -> Vec<String> {
            let id = |row| match row {
                SearchResult::Track(track) => track.id,
                SearchResult::Album(album) => album.id,
            };
            found.into_iter().map(id).collect()
        };
        // An alias, and a guest.
        for (artist, query, id) in [
            ("sheena ringo", "丸の内サディスティック", mbid('d', 11)),
            ("Romanthony", "one more time", mbid('d', 1)),
        ] {
            let found = find(SearchKind::Tracks, artist, query).await.unwrap();
            assert_eq!(ids(found), [id], "{artist}");
        }
        // Night Fever by the Bee Gees, and Discovery by Daft Punk.
        let found = find(SearchKind::Tracks, "Fever", "night").await.unwrap();
        assert_eq!(ids(found), ["asked"]);
        let found = find(SearchKind::Albums, "Discovery", "daft punk").await.unwrap();
        assert_eq!(ids(found), ["asked"]);
        // Only a song of theirs is called that.
        let found = find(SearchKind::Albums, "Daft Punk", "aerodynamic").await.unwrap();
        assert_eq!(ids(found), ["asked"]);
    }

    #[tokio::test]
    async fn an_album_that_the_catalog_here_has_is_asked_of_nobody_else() {
        let (readers, live) = with_catalog(FakeLive::default().down()).await;
        let found = album_detail_in(&readers, &mbid('c', 5), NOTHING_KNOWN).await;
        let titles: Vec<_> = (found.unwrap().tracks.into_iter())
            .map(|track| track.title)
            .collect();
        assert_eq!(titles, ["One More Time", "Aerodynamic"]);
        assert!(live.asked().is_empty());
    }

    #[tokio::test]
    async fn an_album_that_the_catalog_here_lacks_comes_from_musicbrainz() {
        let new = mbid('c', 999);
        for has_catalog in [true, false] {
            let live = FakeLive {
                detail: Some(live_album(&new)),
                ..FakeLive::default()
            };
            let (readers, live) = match has_catalog {
                true => with_catalog(live).await,
                false => without_catalog(live),
            };
            let found = album_detail_in(&readers, &new, NOTHING_KNOWN).await;
            assert_eq!(found.unwrap().album.title, "Live only");
            assert_eq!(live.asked(), ["album"]);
        }
    }

    #[tokio::test]
    async fn a_page_tells_a_missing_album_from_a_provider_that_is_down() {
        let new = mbid('c', 999);
        let (readers, _) = with_catalog(FakeLive::default()).await;
        let missing = album_detail_in(&readers, &new, NOTHING_KNOWN).await;
        assert_eq!(missing.unwrap_err().code, FailureCode::MetadataNotFound);

        let (readers, _) = with_catalog(FakeLive::default().down()).await;
        let down = album_detail_in(&readers, &new, NOTHING_KNOWN).await;
        let down = down.unwrap_err();
        assert_eq!(down.code, FailureCode::MetadataUnavailable);
        assert_eq!(down.cause.unwrap().service, Service::Musicbrainz);
        let artist = artist_catalog_in(&readers, &mbid('a', 999), None).await;
        assert_eq!(artist.unwrap_err().code, FailureCode::MetadataUnavailable);
    }

    #[tokio::test(start_paused = true)]
    async fn a_page_that_takes_too_long_says_so_before_the_apps_give_up() {
        let live = FakeLive {
            takes: Duration::from_secs(120),
            ..FakeLive::default()
        };
        let (readers, _) = without_catalog(live);
        let id = mbid('c', 1);
        let found = in_time(album_detail_in(&readers, &id, NOTHING_KNOWN)).await;
        let e = found.unwrap_err();
        assert_eq!(e.code, FailureCode::SearchTimeout);
    }

    #[tokio::test]
    async fn an_artist_opens_by_id_or_by_name() {
        let (readers, live) = with_catalog(FakeLive::default()).await;
        for (id, name) in [
            (mbid('a', 2), None),
            ("daft punk".to_string(), None),
            ("local:12".to_string(), Some("Daft Punk")),
            ("deezer:artist:27".to_string(), Some("Daft Punk")),
            ("deezer:artist:27".to_string(), None),
        ] {
            let found = artist_catalog_in(&readers, &id, name).await.unwrap();
            assert_eq!(found.unwrap().artist.id, mbid('a', 2), "{id} {name:?}");
        }
        assert!(live.asked().is_empty());
        assert_eq!(artist_catalog_in(&readers, " ", None).await.unwrap(), None);
        let nobody = artist_catalog_in(&readers, "nobody", None).await;
        assert_eq!(nobody.unwrap(), None);

        let other = artist_catalog_in(&readers, "deezer:artist:27", Some("Nirvana")).await;
        let e = other.unwrap_err();
        assert_eq!(e.code, FailureCode::MetadataNotFound);
        assert_eq!(
            e.message,
            "'Nirvana' can no longer be opened. Search for it by name."
        );
    }

    #[tokio::test]
    async fn editions_come_from_the_catalog_here_first() {
        let (readers, live) = with_catalog(FakeLive::default()).await;
        let of = |id, artist, title| editions_in(&readers, id, artist, title);
        let id = mbid('c', 2);
        let by_id = of(Some(id.as_str()), None, None).await.unwrap();
        let by_name = of(None, Some("Nirvana"), Some("Nevermind")).await.unwrap();
        assert!(by_id.len() >= 3);
        assert_eq!(by_id, by_name);
        // An old id is no reason to refuse when the names are given.
        let by_old_id = of(Some("deezer:album:1"), Some("Nirvana"), Some("Nevermind")).await;
        assert_eq!(by_old_id.unwrap(), by_id);
        assert!(live.asked().is_empty());

        let nothing = of(None, Some(" "), Some("Nevermind")).await;
        assert_eq!(nothing.unwrap_err().code, FailureCode::InvalidInput);
    }

    #[tokio::test]
    async fn an_old_album_opens_only_as_what_was_kept_of_it() {
        let (readers, _) = with_catalog(FakeLive::default()).await;
        let open = |id: &'static str, artist, title| {
            let readers = readers.clone();
            async move {
                let known = KnownFacts::named(artist, title);
                album_detail_in(&readers, id, known).await
            }
        };
        let kept = open("deezer:album:302127", Some("Daft Punk"), Some("Discovery")).await;
        assert_eq!(kept.unwrap().album.id, mbid('c', 5));
        for (id, artist, title) in [
            ("deezer:album:302127", "Daft Punk", "Homework"),
            ("deezer:album:302127", "Nirvana", "Discovery"),
            ("deezer:album:302127", "Daft Punk", "Discovery (Deluxe Edition)"),
            ("deezer:album:5", "Daft Punk", "Discovery"),
            ("deezer:track:3135553", "Daft Punk", "Discovery"),
            ("deezer:album:x", "Daft Punk", "Discovery"),
            ("lastfm:Daft Punk:Discovery", "Daft Punk", "Discovery"),
        ] {
            let e = open(id, Some(artist), Some(title)).await.unwrap_err();
            assert_eq!(e.code, FailureCode::MetadataNotFound, "{id} {title}");
            assert_eq!(
                e.message,
                format!("'{title}' can no longer be opened. Search for it by name.")
            );
        }
    }

    #[tokio::test]
    async fn an_old_album_is_not_called_gone_while_musicbrainz_is_down() {
        let (readers, _) = with_catalog(FakeLive::default().down()).await;
        let known = KnownFacts::named(Some("Daft Punk"), Some("Homework"));
        let e = album_detail_in(&readers, "deezer:album:5", known).await;
        assert_eq!(e.unwrap_err().code, FailureCode::MetadataUnavailable);
    }

    #[tokio::test]
    async fn musicbrainz_tells_an_old_album_when_there_is_no_catalog_here() {
        let group = |id: &str| CatalogAlbum {
            release_group_mbid: Some("g".into()),
            ..album(id, "Live only", "Somebody")
        };
        let id = mbid('c', 999);
        let live = |albums| FakeLive {
            detail: Some(live_album(&id)),
            linked: Some(LinkedToDeezer::Albums(albums)),
            ..FakeLive::default()
        };
        let known = KnownFacts::named(Some("Somebody"), Some("Live only"));
        let (readers, asked) = without_catalog(live(vec![group(&id)]));
        let found = album_detail_in(&readers, "deezer:album:5", known).await;
        assert_eq!(found.unwrap().album.id, id);
        assert_eq!(asked.asked(), ["linked", "album"]);

        // Two that fit as well as each other are none.
        let (readers, _) = without_catalog(live(vec![group(&id), group(&mbid('c', 998))]));
        let found = album_detail_in(&readers, "deezer:album:5", known).await;
        assert_eq!(found.unwrap_err().code, FailureCode::MetadataNotFound);
    }

    #[tokio::test]
    async fn a_kept_song_is_found_by_its_key_or_by_everything_that_was_kept() {
        let (readers, _) = with_catalog(FakeLive::default()).await;
        let find = |track: Track| {
            let readers = readers.clone();
            async move { find_kept_track_in(&readers, &track).await.unwrap() }
        };
        let old = |title: &str, artist: &str| kept_track("deezer:track:3135553", title, artist);

        // The link leads to two songs, so the number alone names neither.
        assert_eq!(find(old("", "")).await, TrackFound::Gone);
        assert_eq!(find(old("One More Time (Live)", "Daft Punk")).await, TrackFound::Gone);
        let found = find(old("Soltera codiciada", "Trío Codicia")).await;
        // One song, which is on two albums.
        let TrackFound::Several(found) = found else {
            panic!("{found:?}");
        };
        assert!(found.iter().all(|song| song.recording_mbid == mbid('d', 3)));

        let key = format!("mb:track:{}:{}", mbid('c', 5), mbid('e', 11));
        let keyed = Track {
            key: Some(key),
            ..old("whatever it was called", "")
        };
        let TrackFound::One(found) = find(keyed).await else {
            panic!("a key names one song");
        };
        assert_eq!(found.recording_mbid, mbid('d', 2));
        assert_eq!(find(kept_track("local:1", "x", "y")).await, TrackFound::Gone);
    }

    #[tokio::test]
    async fn a_key_is_looked_up_again_in_the_catalog_that_is_active() {
        let (readers, live) = with_catalog(FakeLive::default()).await;
        let find = |key: String| {
            let readers = readers.clone();
            async move { find_track_in(&readers, &key.parse().unwrap()).await.unwrap() }
        };
        let merged = find(format!("mb:track:{}:{}", mbid('c', 102), mbid('e', 106))).await;
        let TrackFound::One(merged) = merged else {
            panic!("{merged:?}");
        };
        assert_eq!(merged.release_mbid, mbid('c', 2));
        let several = find(format!("mb:recording:{}:{}", mbid('c', 3), mbid('d', 9))).await;
        assert!(matches!(several, TrackFound::Several(_)), "{several:?}");
        assert!(live.asked().is_empty());
        let gone = find(format!("mb:track:{}:{}", mbid('c', 999), mbid('e', 1))).await;
        assert_eq!(gone, TrackFound::Gone);
        assert_eq!(live.asked(), ["key"]);
    }

    #[tokio::test]
    async fn the_catalog_here_names_artists_and_their_albums_when_musicbrainz_cannot() {
        let (readers, _) = with_catalog(FakeLive::default().down()).await;
        let found = artists_beside(&readers, "daft punk", 5).await.unwrap();
        assert_eq!((found[0].mbid.as_str(), found[0].name.as_str()), (&*mbid('a', 2), "Daft Punk"));
        assert!(artists_beside(&readers, "zzyzx", 5).await.is_none());

        let of = |chosen| {
            let readers = readers.clone();
            async move { local_discography(&readers, "Nirvana", chosen, 50).await }
        };
        let shown = of(None).await.unwrap();
        let other = shown.others[0].id.clone();
        assert_ne!(shown.artist.id, other);
        assert_eq!(of(Some(&other)).await.unwrap().artist.id, other);
        assert!(of(Some("somebody else")).await.is_none());
        let (readers, _) = without_catalog(FakeLive::default());
        assert!(local_discography(&readers, "Nirvana", None, 50).await.is_none());
    }

    #[tokio::test]
    async fn a_short_list_keeps_the_best_known_albums_whatever_came_late() {
        let bleach = CatalogAlbum {
            release_types: Some(vec!["Album".into()]),
            first_release_date: Some("1989-06-15".into()),
            ..album(&mbid('c', 901), "Bleach", "Nirvana")
        };
        let live = FakeLive {
            late: vec![LateAlbum { album: bleach, releases: vec![mbid('c', 901)] }],
            ..FakeLive::default()
        };
        let (readers, _) = with_catalog(live).await;
        let cache = SqliteKnowledgeCache::new(test_db::migrated().await);
        let late = LateAlbums::kept_in(std::sync::Arc::new(cache));
        for (limit, titles) in [
            (1, vec!["Nevermind"]),
            (3, vec!["Bleach", "Nevermind", "MTV Unplugged in New York"]),
        ] {
            let page = local_discography(&readers, "Nirvana", None, limit).await.unwrap();
            let shown = with_late_albums(&late, &readers, page, limit).await;
            let shown: Vec<_> = shown.albums.iter().map(|album| &album.title).collect();
            assert_eq!(shown, titles);
        }
    }

    #[tokio::test]
    async fn a_request_gets_the_tracklist_of_its_own_edition_once() {
        let (readers, live) = with_catalog(FakeLive::default()).await;
        let query = |id: &str, tracks: Vec<Track>| {
            let album = kept_album(id, "Discovery", "Daft Punk");
            DownloadQuery::new(tracks).album(album)
        };
        let mut asked = query(&mbid('c', 5), vec![]);
        hydrate_in(&readers, &mut asked).await.unwrap();
        let ids: Vec<&str> = asked.tracks.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, [mbid('d', 1), mbid('d', 2)]);
        assert!(asked.tracks.iter().all(|track| track.key.is_some()));

        let mut on_arrival = query(&mbid('c', 5), vec![]);
        hydrate_from(&readers, &mut on_arrival).await;
        assert_eq!(on_arrival.tracks, asked.tracks);
        let mut later = query(&mbid('c', 999), vec![]);
        hydrate_from(&readers, &mut later).await;
        assert!(later.tracks.is_empty());

        let mut old = query("deezer:album:302127", vec![]);
        hydrate_in(&readers, &mut old).await.unwrap();
        assert_eq!(old.tracks, asked.tracks);

        let kept = vec![kept_track("t9", "Only this one", "Daft Punk")];
        let mut whole = query(&mbid('c', 5), kept.clone());
        hydrate_in(&readers, &mut whole).await.unwrap();
        assert_eq!(whole.tracks, kept);
        assert!(live.asked().is_empty());

        let mut song = DownloadQuery::new(kept);
        hydrate_in(&readers, &mut song).await.unwrap();
        assert!(song.album.is_none());
    }

    #[tokio::test]
    async fn an_album_whose_tracklist_cannot_be_read_fails_with_its_title() {
        let (readers, _) = without_catalog(FakeLive::default().down());
        let mut query = DownloadQuery::new(vec![]).album(kept_album(
            &mbid('c', 5),
            "Discovery",
            "Daft Punk",
        ));
        let e = hydrate_in(&readers, &mut query).await.unwrap_err();
        assert_eq!(e.code, FailureCode::MetadataUnavailable);
        assert!(e.message.contains("tracklist for 'Discovery'"), "{}", e.message);
        assert!(query.tracks.is_empty());
    }

    #[test]
    fn a_very_long_search_is_cut_between_two_letters() {
        let long = "é".repeat(MAX_SEARCH_QUERY_CHARS + 50);
        assert_eq!(bound_query(&long).chars().count(), MAX_SEARCH_QUERY_CHARS);
        assert_eq!(bound_query("  words "), "words");
    }
}
