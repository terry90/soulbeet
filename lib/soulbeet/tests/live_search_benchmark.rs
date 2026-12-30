//! Catalog search quality benchmarks derived from real production library tracks.
//!
//! Marked `#[ignore]` so CI depends neither on external network availability nor on a catalog.
//! Run the one against Deezer and MusicBrainz with:
//! `cargo test -p soulbeet --test live_search_benchmark -- --ignored --nocapture prod_library`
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
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use serde::Deserialize;
use shared::catalog_key::CatalogKey;
use shared::metadata::{CatalogAlbum, CatalogProvider, CatalogTrack, UnifiedCatalogSearch};
use shared::search_norm::{canonical_artist_key, canonical_title_key, fold_search_text};
use soulbeet::catalog_track::{ArtistRef, TrackFound};
use soulbeet::deezer::DeezerClient;
use soulbeet::knowledge::CacheError;
use soulbeet::local_catalog::{Found, LocalCatalog};
use soulbeet::musicbrainz;
use soulbeet::polite::Pace;
use soulbeet::traits::{CatalogReader, KnowledgeCache};

struct BenchNoopCache;

#[async_trait]
impl KnowledgeCache for BenchNoopCache {
    async fn get(&self, _key: &str) -> Result<Option<String>, CacheError> {
        Ok(None)
    }

    async fn put(&self, _key: &str, _value: &str, _ttl: Duration) -> Result<(), CacheError> {
        Ok(())
    }
}

async fn hybrid_search(
    deezer: &DeezerClient,
    query: &str,
    limit: usize,
) -> UnifiedCatalogSearch {
    match deezer.search_unified(query, limit).await {
        Ok(res)
            if !res.tracks.is_empty()
                || !res.albums.is_empty()
                || !res.artists.is_empty() =>
        {
            res
        }
        _ => {
            let mut mb = musicbrainz::search_unified(query, limit)
                .await
                .expect("MusicBrainz fallback should succeed");
            mb.fallback_used = true;
            mb
        }
    }
}

fn assert_no_duplicate_studio_tracks(res: &UnifiedCatalogSearch) {
    let mut seen = HashSet::new();
    for t in &res.tracks {
        if t.variant_label.is_none() {
            let key = (canonical_artist_key(&t.artist), canonical_title_key(&t.title));
            assert!(
                seen.insert(key.clone()),
                "Duplicate studio track in {:?} for query {:?}: {} - {} (album: {:?})",
                res.provider,
                res.query,
                t.artist,
                t.title,
                t.album_title
            );
        }
    }
}

fn assert_no_karaoke(res: &UnifiedCatalogSearch) {
    for t in &res.tracks {
        assert_ne!(
            t.variant_label.as_deref(),
            Some("Karaoke"),
            "Karaoke leaked into query {:?}: {} - {}",
            res.query,
            t.artist,
            t.title
        );
        let low_art = fold_search_text(&t.artist);
        assert!(
            !low_art.contains("karaoke") && !low_art.contains("prosource"),
            "Karaoke artist leaked into query {:?}: {}",
            res.query,
            t.artist
        );
    }
}

struct TrackCase {
    query: &'static str,
    expect_artist_sub: &'static str,
    expect_title_sub: &'static str,
    expect_provider: Option<CatalogProvider>,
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
            expect_provider: Some(CatalogProvider::Deezer),
            expect_variant: None,
            forbid_live: true,
            max_same_song_rows: 2,
        },
        TrackCase {
            query: "the reaper",
            expect_artist_sub: "blue oyster cult",
            expect_title_sub: "reaper",
            expect_provider: Some(CatalogProvider::Deezer),
            expect_variant: None,
            forbid_live: true,
            max_same_song_rows: 2,
        },
        TrackCase {
            query: "Ours Samplus Saliverne",
            expect_artist_sub: "ours samplus",
            expect_title_sub: "saliverne",
            expect_provider: Some(CatalogProvider::Deezer),
            expect_variant: None,
            forbid_live: true,
            max_same_song_rows: 2,
        },
        TrackCase {
            query: "Lorien Testard Lumiere",
            expect_artist_sub: "lorien testard",
            expect_title_sub: "lumiere",
            expect_provider: Some(CatalogProvider::Deezer),
            expect_variant: None,
            forbid_live: true,
            max_same_song_rows: 2,
        },
        TrackCase {
            query: "Hermanos Gutierrez Tres hermanos",
            expect_artist_sub: "hermanos gutierrez",
            expect_title_sub: "tres hermanos",
            expect_provider: Some(CatalogProvider::Deezer),
            expect_variant: None,
            forbid_live: true,
            max_same_song_rows: 2,
        },
        TrackCase {
            query: "Gealdyr Eptir Ragnarok",
            expect_artist_sub: "gealdyr",
            expect_title_sub: "eptir ragnarok",
            expect_provider: Some(CatalogProvider::Deezer),
            expect_variant: None,
            forbid_live: true,
            max_same_song_rows: 2,
        },
        TrackCase {
            query: "4 non blondes whats up",
            expect_artist_sub: "4 non blondes",
            expect_title_sub: "whats up",
            expect_provider: Some(CatalogProvider::Deezer),
            expect_variant: None,
            forbid_live: true,
            max_same_song_rows: 2,
        },
        TrackCase {
            query: "Bee Gees Stayin Alive",
            expect_artist_sub: "bee gees",
            expect_title_sub: "stayin alive",
            expect_provider: Some(CatalogProvider::Deezer),
            expect_variant: None,
            forbid_live: true,
            max_same_song_rows: 2,
        },
        TrackCase {
            query: "Palace Live Well",
            expect_artist_sub: "palace",
            expect_title_sub: "live well",
            expect_provider: Some(CatalogProvider::Deezer),
            expect_variant: None,
            forbid_live: true,
            max_same_song_rows: 2,
        },
        TrackCase {
            query: "OMI Cheerleader",
            expect_artist_sub: "omi",
            expect_title_sub: "cheerleader",
            expect_provider: Some(CatalogProvider::Deezer),
            expect_variant: None,
            forbid_live: true,
            max_same_song_rows: 2,
        },
        TrackCase {
            query: "Alain Bashung Residents de la Republique",
            expect_artist_sub: "alain bashung",
            expect_title_sub: "residents de la republique",
            expect_provider: Some(CatalogProvider::Deezer),
            expect_variant: None,
            forbid_live: true,
            max_same_song_rows: 2,
        },
        TrackCase {
            query: "Alain Bashung Residents de la Republique live",
            expect_artist_sub: "alain bashung",
            expect_title_sub: "residents de la republique",
            expect_provider: Some(CatalogProvider::Deezer),
            expect_variant: Some("Live"),
            forbid_live: false,
            max_same_song_rows: 3,
        },
        TrackCase {
            query: "Mylene Farmer Sans contrefacon",
            expect_artist_sub: "mylene farmer",
            expect_title_sub: "sans contrefacon",
            expect_provider: Some(CatalogProvider::Deezer),
            expect_variant: None,
            forbid_live: true,
            max_same_song_rows: 2,
        },
        TrackCase {
            query: "4 non blondes whats up piano",
            expect_artist_sub: "4 non blondes",
            expect_title_sub: "whats up",
            expect_provider: Some(CatalogProvider::Deezer),
            expect_variant: Some("Acoustic"),
            forbid_live: true,
            max_same_song_rows: 3,
        },
        // Niche / OST / underground queries that Deezer misses -> MusicBrainz automatic fallback!
        TrackCase {
            query: "Akira Yamaoka Murder Song",
            expect_artist_sub: "akira yamaoka",
            expect_title_sub: "murder song",
            expect_provider: Some(CatalogProvider::Musicbrainz),
            expect_variant: None,
            forbid_live: true,
            max_same_song_rows: 2,
        },
        TrackCase {
            query: "Drago Cheese Road To Dawn",
            expect_artist_sub: "drago cheese",
            expect_title_sub: "road to dawn",
            expect_provider: Some(CatalogProvider::Musicbrainz),
            expect_variant: None,
            forbid_live: true,
            max_same_song_rows: 2,
        },
    ]
}

#[tokio::test]
#[ignore = "live network benchmark against Deezer and MusicBrainz"]
async fn prod_library_unified_search_benchmark() {
    let deezer = DeezerClient::new(
        "https://api.deezer.com",
        Pace::DEEZER,
        Arc::new(BenchNoopCache),
    )
    .expect("deezer client builds");

    let cases = reference_cases();
    println!("\n=== LIVE HYBRID SEARCH BENCHMARK ({} queries) ===", cases.len());
    for c in &cases {
        let res = hybrid_search(&deezer, c.query, 15).await;
        assert_no_duplicate_studio_tracks(&res);
        assert_no_karaoke(&res);

        let top = res
            .tracks
            .first()
            .unwrap_or_else(|| panic!("No tracks returned for {:?}", c.query));

        println!(
            "[{:?}{}] Q={:?} -> {} tracks, {} albums, {} artists | #1: {} - {} [album={:?}, variant={:?}]",
            res.provider,
            if res.fallback_used { " fallback" } else { "" },
            c.query,
            res.tracks.len(),
            res.albums.len(),
            res.artists.len(),
            top.artist,
            top.title,
            top.album_title,
            top.variant_label
        );

        if let Some(p) = c.expect_provider {
            assert_eq!(res.provider, p, "Unexpected provider for {:?}", c.query);
        }
        assert!(
            fold_search_text(&top.artist).contains(c.expect_artist_sub),
            "Q={:?}: expected #1 artist containing {:?}, got {:?}",
            c.query,
            c.expect_artist_sub,
            top.artist
        );
        assert!(
            fold_search_text(&top.title).contains(c.expect_title_sub),
            "Q={:?}: expected #1 title containing {:?}, got {:?}",
            c.query,
            c.expect_title_sub,
            top.title
        );
        if let Some(v) = c.expect_variant {
            assert_eq!(
                top.variant_label.as_deref(),
                Some(v),
                "Q={:?}: expected #1 variant {:?}, got {:?}",
                c.query,
                v,
                top.variant_label
            );
        }
        if c.forbid_live {
            assert_ne!(
                top.variant_label.as_deref(),
                Some("Live"),
                "Q={:?}: #1 track falsely marked Live: {} - {}",
                c.query,
                top.artist,
                top.title
            );
        }
        let top_base = shared::search_norm::base_song_title_key(&top.title);
        let top_art = canonical_artist_key(&top.artist);
        let same_count = res
            .tracks
            .iter()
            .filter(|t| {
                canonical_artist_key(&t.artist) == top_art
                    && shared::search_norm::base_song_title_key(&t.title) == top_base
            })
            .count();
        assert!(
            same_count <= c.max_same_song_rows,
            "Q={:?}: too many near-duplicate rows ({} > {}): {:#?}",
            c.query,
            same_count,
            c.max_same_song_rows,
            res.tracks
                .iter()
                .map(|t| (&t.artist, &t.title, &t.album_title, &t.variant_label))
                .collect::<Vec<_>>()
        );
    }

    // Specific studio-album promotion proof for "the reaper": Agents Of Fortune must win over compilations!
    let reaper = hybrid_search(&deezer, "the reaper", 15).await;
    let top_reaper = &reaper.tracks[0];
    assert!(
        fold_search_text(top_reaper.album_title.as_deref().unwrap_or("")).contains("agents of fortune"),
        "Expected 'the reaper' #1 album to be Agents of Fortune, got {:?}",
        top_reaper.album_title
    );

    // Artist & Album queries
    let boc = hybrid_search(&deezer, "Blue Oyster Cult", 15).await;
    assert!(
        fold_search_text(&boc.artists[0].name).contains("blue oyster cult"),
        "Expected #1 artist Blue Öyster Cult, got {:?}",
        boc.artists[0].name
    );
    let aof = hybrid_search(&deezer, "Agents of Fortune", 15).await;
    assert!(
        fold_search_text(&aof.albums[0].title).contains("agents of fortune"),
        "Expected #1 album Agents of Fortune, got {:?}",
        aof.albums[0].title
    );

    // Explicit MusicBrainz deep-catalog proof for the exact prod bug query!
    let mb_reaper = musicbrainz::search_unified("Blue oyster the reaper", 15)
        .await
        .expect("MusicBrainz unified search succeeds");
    assert_no_duplicate_studio_tracks(&mb_reaper);
    assert_no_karaoke(&mb_reaper);
    println!(
        "[MusicBrainz direct] Q='Blue oyster the reaper' -> {} tracks | top3={:?}",
        mb_reaper.tracks.len(),
        mb_reaper
            .tracks
            .iter()
            .take(3)
            .map(|t| (&t.artist, &t.title, &t.album_title, &t.variant_label))
            .collect::<Vec<_>>()
    );
    let mb_top = &mb_reaper.tracks[0];
    assert!(fold_search_text(&mb_top.artist).contains("blue oyster cult"));
    assert!(fold_search_text(&mb_top.title).contains("reaper"));
    assert!(
        mb_reaper.tracks.len() <= 5,
        "Expected collapsed MusicBrainz results (<= 5), got {}",
        mb_reaper.tracks.len()
    );

    // Deezer album detail & artist catalog proof
    let detail = deezer
        .get_catalog_album_detail(1408080)
        .await
        .expect("album detail ok")
        .expect("Agents of Fortune exists");
    assert!(detail.tracks.len() >= 10);
    assert!(detail
        .tracks
        .iter()
        .any(|t| fold_search_text(&t.title).contains("reaper")));

    let artist = deezer
        .get_artist_catalog(692)
        .await
        .expect("artist catalog ok")
        .expect("Blue Oyster Cult exists");
    assert!(!artist.top_tracks.is_empty());
    assert!(!artist.albums.is_empty());
    println!(
        "=== BENCHMARK PASSED: 16/16 track queries + artist/album + MB deep catalog + detail lookups ==="
    );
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
