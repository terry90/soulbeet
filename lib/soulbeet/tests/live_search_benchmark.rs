//! Catalog search quality benchmarks derived from real production library tracks.
//!
//! Marked `#[ignore]` so CI depends neither on external network availability nor on a catalog.
//! Run the one against MusicBrainz with:
//! `cargo test -p soulbeet --test live_search_benchmark -- --ignored --nocapture musicbrainz`
//!
//! and the one against a catalog on this machine with:
//! `CATALOG=/path/catalog.sqlite cargo test --release -p soulbeet --test live_search_benchmark
//! -- --ignored --nocapture catalog_on_disk`
//!
//! `CATALOG_QUERIES` may name a JSON file with more searches:
//! `[{"query": "get lucky live", "artist": "Daft Punk", "title": "Get Lucky", "version": "Live"}]`
//! `version` is "Studio" or the label of another one. With an `edition`, which may be empty,
//! `title` is an album. Without a `title` the artist is looked for.

use std::collections::HashSet;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use serde::Deserialize;
use shared::catalog_key::CatalogKey;
use shared::metadata::{CatalogAlbum, CatalogTrack};
use shared::search_norm::{canonical_artist_key, canonical_title_key, fold_search_text};
use soulbeet::catalog_track::{ArtistRef, TrackFound};
use soulbeet::local_catalog::{Found, LocalCatalog};
use soulbeet::musicbrainz::MusicBrainzProvider;
use soulbeet::CatalogReader;

fn assert_no_duplicate_studio_tracks(query: &str, tracks: &[CatalogTrack]) {
    let mut seen = HashSet::new();
    for t in tracks {
        if t.variant_label.is_none() {
            let key = (canonical_artist_key(&t.artist), canonical_title_key(&t.title));
            assert!(
                seen.insert(key.clone()),
                "Duplicate studio track for query {query:?}: {} - {} (album: {:?})",
                t.artist,
                t.title,
                t.album_title
            );
        }
    }
}

fn assert_no_karaoke(query: &str, tracks: &[CatalogTrack]) {
    for t in tracks {
        assert_ne!(
            t.variant_label.as_deref(),
            Some("Karaoke"),
            "Karaoke leaked into query {query:?}: {} - {}",
            t.artist,
            t.title
        );
        let low_art = fold_search_text(&t.artist);
        assert!(
            !low_art.contains("karaoke") && !low_art.contains("prosource"),
            "Karaoke artist leaked into query {query:?}: {}",
            t.artist
        );
    }
}

struct TrackCase {
    query: &'static str,
    expect_artist_sub: &'static str,
    expect_title_sub: &'static str,
    expect_variant: Option<&'static str>,
    forbid_live: bool,
    max_same_song_rows: usize,
}

/// Searches for songs of a real library.
fn reference_cases() -> [TrackCase; 16] {
    [
        TrackCase {
            query: "Blue oyster the reaper",
            expect_artist_sub: "blue oyster cult",
            expect_title_sub: "reaper",
            expect_variant: None,
            forbid_live: true,
            max_same_song_rows: 2,
        },
        TrackCase {
            query: "the reaper",
            expect_artist_sub: "blue oyster cult",
            expect_title_sub: "reaper",
            expect_variant: None,
            forbid_live: true,
            max_same_song_rows: 2,
        },
        TrackCase {
            query: "Ours Samplus Saliverne",
            expect_artist_sub: "ours samplus",
            expect_title_sub: "saliverne",
            expect_variant: None,
            forbid_live: true,
            max_same_song_rows: 2,
        },
        TrackCase {
            query: "Lorien Testard Lumiere",
            expect_artist_sub: "lorien testard",
            expect_title_sub: "lumiere",
            expect_variant: None,
            forbid_live: true,
            max_same_song_rows: 2,
        },
        TrackCase {
            query: "Hermanos Gutierrez Tres hermanos",
            expect_artist_sub: "hermanos gutierrez",
            expect_title_sub: "tres hermanos",
            expect_variant: None,
            forbid_live: true,
            max_same_song_rows: 2,
        },
        TrackCase {
            query: "Gealdyr Eptir Ragnarok",
            expect_artist_sub: "gealdyr",
            expect_title_sub: "eptir ragnarok",
            expect_variant: None,
            forbid_live: true,
            max_same_song_rows: 2,
        },
        TrackCase {
            query: "4 non blondes whats up",
            expect_artist_sub: "4 non blondes",
            expect_title_sub: "whats up",
            expect_variant: None,
            forbid_live: true,
            max_same_song_rows: 2,
        },
        TrackCase {
            query: "Bee Gees Stayin Alive",
            expect_artist_sub: "bee gees",
            expect_title_sub: "stayin alive",
            expect_variant: None,
            forbid_live: true,
            max_same_song_rows: 2,
        },
        TrackCase {
            query: "Palace Live Well",
            expect_artist_sub: "palace",
            expect_title_sub: "live well",
            expect_variant: None,
            forbid_live: true,
            max_same_song_rows: 2,
        },
        TrackCase {
            query: "OMI Cheerleader",
            expect_artist_sub: "omi",
            expect_title_sub: "cheerleader",
            expect_variant: None,
            forbid_live: true,
            max_same_song_rows: 2,
        },
        TrackCase {
            query: "Alain Bashung Residents de la Republique",
            expect_artist_sub: "alain bashung",
            expect_title_sub: "residents de la republique",
            expect_variant: None,
            forbid_live: true,
            max_same_song_rows: 2,
        },
        TrackCase {
            query: "Alain Bashung Residents de la Republique live",
            expect_artist_sub: "alain bashung",
            expect_title_sub: "residents de la republique",
            expect_variant: Some("Live"),
            forbid_live: false,
            max_same_song_rows: 3,
        },
        TrackCase {
            query: "Mylene Farmer Sans contrefacon",
            expect_artist_sub: "mylene farmer",
            expect_title_sub: "sans contrefacon",
            expect_variant: None,
            forbid_live: true,
            max_same_song_rows: 2,
        },
        TrackCase {
            query: "4 non blondes whats up piano",
            expect_artist_sub: "4 non blondes",
            expect_title_sub: "whats up",
            expect_variant: Some("Acoustic"),
            forbid_live: true,
            max_same_song_rows: 3,
        },
        TrackCase {
            query: "Akira Yamaoka Murder Song",
            expect_artist_sub: "akira yamaoka",
            expect_title_sub: "murder song",
            expect_variant: None,
            forbid_live: true,
            max_same_song_rows: 2,
        },
        TrackCase {
            query: "Drago Cheese Road To Dawn",
            expect_artist_sub: "drago cheese",
            expect_title_sub: "road to dawn",
            expect_variant: None,
            forbid_live: true,
            max_same_song_rows: 2,
        },
    ]
}

/// Of `reference_cases`, one song with a misspelled artist and two that few people know.
const ASKED_LIVE: [&str; 3] = [
    "Blue oyster the reaper",
    "Akira Yamaoka Murder Song",
    "Drago Cheese Road To Dawn",
];

#[tokio::test]
#[ignore = "asks MusicBrainz over the network"]
async fn musicbrainz_search_benchmark() {
    let live = MusicBrainzProvider::new();
    let cases = reference_cases();
    for c in cases.iter().filter(|c| ASKED_LIVE.contains(&c.query)) {
        let started = Instant::now();
        let tracks = live.find_tracks(c.query, 15).await.expect("MusicBrainz answers");
        let top = tracks.first().unwrap_or_else(|| panic!("No tracks returned for {:?}", c.query));
        println!(
            "{:?} -> {} tracks in {:.1?} | #1: {} - {} [album={:?}, variant={:?}]",
            c.query,
            tracks.len(),
            started.elapsed(),
            top.artist,
            top.title,
            top.album_title,
            top.variant_label
        );
        assert_no_duplicate_studio_tracks(c.query, &tracks);
        assert_no_karaoke(c.query, &tracks);
        assert!(holds(&top.artist, c.expect_artist_sub), "{top:?}");
        assert!(holds(&top.title, c.expect_title_sub), "{top:?}");
        assert_ne!(top.variant_label.as_deref(), Some("Live"), "{top:?}");
        let top_base = shared::search_norm::base_song_title_key(&top.title);
        let same = |t: &&CatalogTrack| {
            canonical_artist_key(&t.artist) == canonical_artist_key(&top.artist)
                && shared::search_norm::base_song_title_key(&t.title) == top_base
        };
        let rows_of_top = tracks.iter().filter(same).count();
        assert!(rows_of_top <= c.max_same_song_rows, "{tracks:#?}");
    }
}

#[derive(Debug, Deserialize)]
struct Search {
    query: String,
    #[serde(default)]
    artist: String,
    title: Option<String>,
    version: Option<String>,
    edition: Option<String>,
}

impl From<&TrackCase> for Search {
    fn from(case: &TrackCase) -> Self {
        let version = case.expect_variant.or(case.forbid_live.then_some("Studio"));
        Self {
            query: case.query.to_string(),
            artist: case.expect_artist_sub.to_string(),
            title: Some(case.expect_title_sub.to_string()),
            version: version.map(str::to_string),
            edition: None,
        }
    }
}

fn holds(text: &str, wanted: &str) -> bool {
    fold_search_text(text).contains(&fold_search_text(wanted))
}

/// Every word of `wanted` is somewhere in `texts`.
fn holds_words<'a>(texts: impl IntoIterator<Item = &'a String>, wanted: &str) -> bool {
    let texts: Vec<String> = texts.into_iter().map(|text| fold_search_text(text)).collect();
    let wanted = fold_search_text(wanted);
    let mut words = wanted.split_whitespace();
    words.all(|word| texts.iter().any(|text| text.contains(word)))
}

impl Search {
    fn is_song(&self, track: &CatalogTrack) -> bool {
        let title = self.title.as_deref().unwrap_or_default();
        holds(&track.artist, &self.artist) && holds(&track.title, title)
    }

    fn is_album(&self, album: &CatalogAlbum) -> bool {
        let title = self.title.as_deref().unwrap_or_default();
        holds(&album.artist, &self.artist) && holds(&album.title, title)
    }
}

struct Rows {
    tracks: Found<CatalogTrack>,
    albums: Found<CatalogAlbum>,
    artists: Found<shared::metadata::CatalogArtist>,
}

/// The three searches that one page needs, and how long they took together.
async fn search_all(catalog: &LocalCatalog, query: &str) -> (Rows, Duration) {
    let started = Instant::now();
    let (tracks, albums, artists) = tokio::join!(
        catalog.search_tracks(query, 20),
        catalog.search_albums(query, 10),
        catalog.search_artists(query, 5),
    );
    let took = started.elapsed();
    let rows = Rows {
        tracks: tracks.expect("tracks are found"),
        albums: albums.expect("albums are found"),
        artists: artists.expect("artists are found"),
    };
    (rows, took)
}

/// What is wrong with the page of a release, or of the song `recording` on it.
async fn broken_album(
    catalog: &LocalCatalog,
    release: &str,
    recording: Option<&str>,
) -> Option<String> {
    let detail = match catalog.album_detail(release).await {
        Ok(detail) => detail,
        Err(error) => return Some(format!("release {release} does not open: {error}")),
    };
    let places: Vec<_> = detail.tracks.iter().map(|t| (t.disc, t.position)).collect();
    if places.is_empty() || places.iter().any(|(disc, at)| disc.is_none() || at.is_none()) {
        return Some(format!("release {release} has tracks without a place: {places:?}"));
    }
    if !places.is_sorted_by(|one, next| one < next) {
        return Some(format!("release {release} is out of order: {places:?}"));
    }
    let of_song = |track: &&CatalogTrack| recording.is_none_or(|id| track.id == id);
    let Some(track) = detail.tracks.iter().find(of_song) else {
        return Some(format!("release {release} is without its song {recording:?}"));
    };
    let key: Option<CatalogKey> = track.key.as_ref().and_then(|key| key.parse().ok());
    let Some(key) = key else {
        return Some(format!("release {release} has a song without a key"));
    };
    match catalog.find_by_key(&key).await {
        Ok(TrackFound::One(found)) if found.recording_mbid == track.id => None,
        other => Some(format!("{key} led to {other:?}")),
    }
}

async fn broken_page(catalog: &LocalCatalog, search: &Search, rows: &Rows) -> Option<String> {
    if search.title.is_none() {
        let artist = rows.artists.rows.first()?;
        let page = catalog.artist_catalog(ArtistRef::Mbid(&artist.id), 1000).await;
        return page.err().map(|error| format!("{} does not open: {error}", artist.name));
    }
    if search.edition.is_some() {
        return broken_album(catalog, &rows.albums.rows.first()?.id, None).await;
    }
    let track = rows.tracks.rows.first()?;
    let key: CatalogKey = track.key.as_ref()?.parse().ok()?;
    match catalog.find_by_key(&key).await {
        Ok(TrackFound::Gone) | Err(_) => return Some(format!("{key} leads nowhere")),
        Ok(_) => {}
    }
    broken_album(catalog, track.release_mbid.as_deref()?, Some(&track.id)).await
}

/// Makes the next read of `file` come from the disk.
fn forget(file: &Path) {
    let mut dd = Command::new("dd");
    dd.arg(format!("if={}", file.display())).args(["iflag=nocache", "count=0", "status=none"]);
    assert!(dd.status().expect("dd runs").success());
}

fn report_times(name: &str, mut times: Vec<Duration>) {
    times.sort_unstable();
    let at = |share: f64| times[((times.len() - 1) as f64 * share).round() as usize];
    println!("{name}: median {:.1?}, p95 {:.1?}, worst {:.1?}", at(0.5), at(0.95), at(1.0));
}

#[derive(Default)]
struct Score {
    right: usize,
    of: usize,
}

impl Score {
    fn add(&mut self, is_right: bool) {
        self.right += usize::from(is_right);
        self.of += 1;
    }
}

#[tokio::test]
#[ignore = "needs a catalog on this machine"]
async fn catalog_on_disk_search_benchmark() {
    let file = std::env::var("CATALOG").expect("CATALOG names a catalog");
    let file = Path::new(&file);
    let mut searches: Vec<Search> = reference_cases().iter().map(Search::from).collect();
    if let Ok(more) = std::env::var("CATALOG_QUERIES") {
        let more = std::fs::read_to_string(more).expect("CATALOG_QUERIES can be read");
        searches.extend(serde_json::from_str::<Vec<Search>>(&more).expect("a list of searches"));
    }

    let mut cold = Vec::new();
    for search in &searches {
        forget(file);
        let catalog = LocalCatalog::open(file).await.expect("the catalog opens");
        cold.push(search_all(&catalog, &search.query).await.1);
        catalog.close().await;
    }

    let catalog = LocalCatalog::open(file).await.expect("the catalog opens");
    let mut warm = Vec::new();
    let mut pages = Vec::new();
    let mut broken = Vec::new();
    let [mut first, mut first_five, mut version, mut edition, mut opened] =
        std::array::from_fn::<_, 5, _>(|_| Score::default());
    for (search, cold) in searches.iter().zip(&cold) {
        search_all(&catalog, &search.query).await;
        let (rows, took) = search_all(&catalog, &search.query).await;
        warm.push(took);

        let is_right: Vec<bool> = match (&search.title, &search.edition) {
            (None, _) => {
                let artists = rows.artists.rows.iter();
                artists.map(|artist| holds(&artist.name, &search.artist)).collect()
            }
            (Some(_), Some(_)) => rows.albums.rows.iter().map(|a| search.is_album(a)).collect(),
            (Some(_), None) => rows.tracks.rows.iter().map(|t| search.is_song(t)).collect(),
        };
        let is_first = is_right.first() == Some(&true);
        first.add(is_first);
        first_five.add(is_right.iter().take(5).any(|is_right| *is_right));
        if let Some(wanted) = &search.version {
            let top = rows.tracks.rows.first();
            let label = top.map(|track| track.variant_label.as_deref().unwrap_or("Studio"));
            version.add(is_first && label == Some(wanted));
        }
        if let Some(wanted) = &search.edition {
            let has_it = rows.albums.rows.first().is_some_and(|album| {
                let texts = [Some(&album.title), album.edition.as_ref(), album.release_date.as_ref()];
                holds_words(texts.into_iter().flatten(), wanted)
            });
            edition.add(is_first && has_it);
        }
        let started = Instant::now();
        let trouble = broken_page(&catalog, search, &rows).await;
        pages.push(started.elapsed());
        opened.add(trouble.is_none() && !is_right.is_empty());
        broken.extend(trouble.map(|trouble| format!("{:?}: {trouble}", search.query)));

        println!(
            "{} {:?} cold {cold:.1?} warm {took:.1?} respelled={:?} lacks_version={} partial={}",
            if is_first { "ok  " } else { "MISS" },
            search.query,
            rows.tracks.respelled,
            rows.tracks.lacks_version,
            rows.tracks.is_partial,
        );
        for track in rows.tracks.rows.iter().take(3) {
            println!(
                "       {} - {} [{}] {}",
                track.artist,
                track.title,
                track.album_title.as_deref().unwrap_or_default(),
                track.variant_label.as_deref().unwrap_or_default()
            );
        }
        for album in rows.albums.rows.iter().take(2) {
            println!(
                "       album {} - {} {:?} {:?} {:?}",
                album.artist, album.title, album.release_date, album.format, album.edition
            );
        }
        let artists: Vec<&str> = rows.artists.rows.iter().map(|a| a.name.as_str()).collect();
        println!("       artists {artists:?}");
    }

    println!("\n=== {} SEARCHES IN {} ===", searches.len(), file.display());
    for (name, score) in [
        ("first result", first),
        ("first five", first_five),
        ("exact version", version),
        ("edition", edition),
        ("detail opened in order", opened),
    ] {
        println!("{name}: {} of {}", score.right, score.of);
    }
    report_times("cold", cold);
    report_times("warm", warm);
    report_times("pages", pages);
    assert!(broken.is_empty(), "broken pages: {broken:#?}");
}
