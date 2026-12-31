use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use catalog_builder::build;
use catalog_builder::fixture::{
    build_additions, build_snapshot, later_export, listeners, options, ADDITIONS_GENERATION,
    GENERATION,
};
use shared::catalog_key::CatalogKey;
use shared::metadata::{CatalogProvider, CatalogTrack};
use shared::search_norm::TrackVariantKind;
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::{ConnectOptions, Connection};
use tempfile::TempDir;

use super::schema::SCHEMA_VERSION;
use super::{LocalCatalog, OpenError};
use crate::catalog_track::{
    ArtistRef, DeezerId, EditionsOf, LinkedToDeezer, TrackFound, TrackOccurrence,
};
use crate::traits::CatalogReader;
use crate::MetadataError;

struct Snapshot {
    catalog: LocalCatalog,
    _folder: TempDir,
}

impl std::ops::Deref for Snapshot {
    type Target = LocalCatalog;

    fn deref(&self) -> &LocalCatalog {
        &self.catalog
    }
}

impl Snapshot {
    async fn songs(&self, query: &str) -> Vec<String> {
        let found = self.find_tracks(query, 20).await.unwrap();
        found.iter().map(shown).collect()
    }

    async fn album_titles(&self, query: &str) -> Vec<String> {
        let found = self.find_albums(query, 20).await.unwrap();
        found.into_iter().map(|album| album.title).collect()
    }

    async fn artist_ids(&self, query: &str) -> Vec<String> {
        let found = self.find_artists(query, 20).await.unwrap();
        found.into_iter().map(|artist| artist.id).collect()
    }

    async fn one(&self, key: &CatalogKey) -> TrackOccurrence {
        match self.find_by_key(key).await.unwrap() {
            TrackFound::One(track) => *track,
            other => panic!("{key} led to {other:?}"),
        }
    }
}

async fn snapshot_of(build_to: impl FnOnce(&Path)) -> Snapshot {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("catalog.sqlite");
    build_to(&file);
    let catalog = LocalCatalog::open(&file).await.unwrap();
    Snapshot {
        catalog,
        _folder: folder,
    }
}

async fn snapshot() -> Snapshot {
    snapshot_of(|file| build_snapshot(file).unwrap()).await
}

/// The fixture with its additions.
async fn with_additions() -> Snapshot {
    let folder = tempfile::tempdir().unwrap();
    let [full, additions] = ["full", "additions"].map(|name| folder.path().join(name));
    build_snapshot(&full).unwrap();
    build_additions(&additions).unwrap();
    Snapshot {
        catalog: LocalCatalog::open_with(&full, &additions).await.unwrap(),
        _folder: folder,
    }
}

/// The same music in one file.
async fn later_snapshot() -> Snapshot {
    snapshot_of(|file| {
        let export = file.with_extension("export");
        later_export(&export).unwrap();
        build(&catalog_builder::Options {
            export,
            ..options(file)
        })
        .unwrap();
    })
    .await
}

/// "Title / Artist / version".
fn shown(track: &CatalogTrack) -> String {
    let version = track.variant_label.as_deref();
    let version = version
        .map(|label| format!(" / {label}"))
        .unwrap_or_default();
    format!("{} / {}{version}", track.title, track.artist)
}

/// 'a' to 'e' for an artist, album, edition, recording and track of the fixture.
fn mbid(kind: char, nth: u32) -> String {
    format!("{kind}0000000-0000-4000-8000-{nth:012}")
}

fn track_key(release: u32, track: u32) -> CatalogKey {
    CatalogKey::track(&mbid('c', release), &mbid('e', track)).unwrap()
}

fn recording_key(release: u32, recording: u32) -> CatalogKey {
    CatalogKey::recording(&mbid('c', release), &mbid('d', recording)).unwrap()
}

async fn change(file: &Path, sql: &str) {
    let mut db = SqliteConnectOptions::new()
        .filename(file)
        .connect()
        .await
        .unwrap();
    sqlx::raw_sql(sql).execute(&mut db).await.unwrap();
    db.close().await.unwrap();
}

#[tokio::test]
async fn a_song_row_has_everything_the_live_reader_gives_and_its_place() {
    let catalog = snapshot().await;
    assert_eq!(catalog.generation(), Some(GENERATION));
    let found = catalog
        .find_tracks("nirvana smells like teen spirit", 5)
        .await
        .unwrap();
    let track = &found[0];
    assert_eq!(track.id, mbid('d', 8));
    assert_eq!(track.mbid, Some(mbid('d', 8)));
    assert_eq!(
        (track.title.as_str(), track.artist.as_str()),
        ("Smells Like Teen Spirit", "Nirvana")
    );
    assert_eq!(track.artist_id, Some(mbid('a', 5)));
    assert_eq!(track.album_title.as_deref(), Some("Nevermind"));
    assert_eq!(track.album_id, track.release_mbid);
    assert_eq!(track.release_group_mbid, Some(mbid('b', 2)));
    assert_eq!(track.duration.as_deref(), Some("05:01"));
    assert_eq!((track.disc, track.position), (Some(1), Some(1)));
    assert_eq!(track.provider, CatalogProvider::Musicbrainz);
    let release = track.release_mbid.clone().unwrap();
    let cover = format!("https://coverartarchive.org/release/{release}/front-250");
    assert_eq!(track.cover_url.as_deref(), Some(cover.as_str()));
    // It is on several releases, so its key names the recording.
    let key = CatalogKey::recording(&release, &mbid('d', 8)).unwrap();
    assert_eq!(track.key, Some(key.to_string()));

    let only_once = catalog.find_tracks("aerodynamic", 5).await.unwrap();
    assert_eq!(only_once[0].key, Some(track_key(5, 11).to_string()));
}

#[tokio::test]
async fn an_album_row_is_its_usual_edition() {
    let catalog = snapshot().await;
    let found = catalog.find_albums("nevermind", 5).await.unwrap();
    assert_eq!(found.len(), 1);
    let album = &found[0];
    assert_eq!(album.id, mbid('c', 2));
    assert_eq!(album.mbid, Some(mbid('c', 2)));
    assert_eq!(album.release_group_mbid, Some(mbid('b', 2)));
    assert_eq!(
        (album.title.as_str(), album.artist.as_str()),
        ("Nevermind", "Nirvana")
    );
    assert_eq!(album.artist_id, Some(mbid('a', 5)));
    assert_eq!(album.release_date.as_deref(), Some("1991-09-24"));
    assert_eq!(album.first_release_date.as_deref(), Some("1991-09-24"));
    assert_eq!(album.country.as_deref(), Some("US"));
    assert_eq!(album.format.as_deref(), Some("CD"));
    assert_eq!(album.track_count, Some(2));
    assert_eq!(album.edition, None);
    assert_eq!(album.release_types, Some(vec!["Album".to_string()]));
}

#[tokio::test]
async fn an_edition_that_was_typed_is_the_one_that_is_shown() {
    let catalog = snapshot().await;
    for query in [
        "nevermind super deluxe",
        "nirvana nevermind 2011",
        "nevermind remastered",
    ] {
        let found = catalog.search_albums(query, 5).await.unwrap();
        assert_eq!(found.rows[0].id, mbid('c', 13), "{query}");
        assert!(!found.is_weak(), "{query}");
    }
    let found = catalog
        .search_albums("nevermind club edition", 5)
        .await
        .unwrap();
    assert_eq!(found.rows[0].id, mbid('c', 3));
    let found = catalog.search_albums("nevermind 1997", 5).await.unwrap();
    assert_eq!(found.rows[0].id, mbid('c', 2));
    assert!(found.lacks_version);
}

#[tokio::test]
async fn typed_words_may_mix_artist_title_album_and_version() {
    let catalog = snapshot().await;
    let studio = "Come as You Are / Nirvana";
    let live = "Come as You Are / Nirvana / Live";
    for (query, first) in [
        ("Come as You Are", studio),
        ("Nirvana Come as You Are", studio),
        ("come as you are nevermind", studio),
        ("Nirvana MTV Unplugged Come As You Are", live),
        ("Come as you are live", live),
        ("come as you are unplugged", live),
        ("more than a woman bee gees", "More Than a Woman / Bee Gees"),
        ("tavares more than a woman", "More Than a Woman / Tavares"),
        (
            "stayin alive saturday night fever",
            "Stayin’ Alive / Bee Gees",
        ),
        ("staying alive bee gees", "Stayin’ Alive / Bee Gees"),
        (
            "robot rock soulwax",
            "Robot Rock (Soulwax remix) / Daft Punk / Remix",
        ),
        (
            "one more time romanthony",
            "One More Time / Daft Punk feat. Romanthony",
        ),
        (
            "sheena ringo marunouchi",
            "丸の内サディスティック / 椎名林檎",
        ),
        ("丸の内", "丸の内サディスティック / 椎名林檎"),
        ("trio codicia", "Soltera codiciada / Trío Codicia"),
    ] {
        let songs = catalog.songs(query).await;
        assert_eq!(
            songs.first().map(String::as_str),
            Some(first),
            "{query}: {songs:?}"
        );
    }
}

#[tokio::test]
async fn both_artists_of_a_song_and_its_live_version_stay_apart() {
    let catalog = snapshot().await;
    let covers = catalog.songs("more than a woman").await;
    assert_eq!(covers.len(), 2, "{covers:?}");
    let versions = catalog.songs("come as you are").await;
    assert_eq!(
        versions,
        [
            "Come as You Are / Nirvana",
            "Come as You Are / Nirvana / Live"
        ]
    );
    let demo = catalog.songs("nirvana opinion").await;
    assert_eq!(demo[0], "Opinion / Nirvana / Demo");
}

#[tokio::test]
async fn a_search_says_whether_the_version_was_found() {
    let catalog = snapshot().await;
    let live = catalog
        .search_tracks("come as you are live", 5)
        .await
        .unwrap();
    assert!(!live.is_weak(), "{live:?}");
    let remix = catalog
        .search_tracks("come as you are remix", 5)
        .await
        .unwrap();
    assert_eq!(remix.rows[0].id, mbid('d', 9));
    assert!(remix.lacks_version && remix.is_weak());
}

#[tokio::test]
async fn an_unfinished_last_word_finds_what_it_starts() {
    let catalog = snapshot().await;
    for query in ["smells like te", "smells like teen spi", "nirvana smel"] {
        let songs = catalog.songs(query).await;
        assert_eq!(songs[0], "Smells Like Teen Spirit / Nirvana", "{query}");
    }
    let found = catalog
        .search_tracks("smells like teen spi", 5)
        .await
        .unwrap();
    assert!(!found.is_weak());
}

#[tokio::test]
async fn a_misspelled_word_is_corrected_only_when_nothing_has_it() {
    let catalog = snapshot().await;
    let found = catalog
        .search_tracks("smels like teen spirit", 5)
        .await
        .unwrap();
    assert_eq!(found.rows[0].id, mbid('d', 8));
    assert_eq!(found.respelled.as_deref(), Some("smells like teen spirit"));
    assert!(found.is_weak());

    let found = catalog.search_tracks("aerodinamyc", 5).await.unwrap();
    assert_eq!(found.rows[0].id, mbid('d', 2));
    let found = catalog.search_artists("nirvanna", 5).await.unwrap();
    assert_eq!(found.respelled.as_deref(), Some("nirvana"));
    assert_eq!(found.rows.len(), 2);

    let found = catalog
        .search_tracks("smells like teen spirit", 5)
        .await
        .unwrap();
    assert_eq!(found.respelled, None);
    let found = catalog.search_tracks("xqzvwk", 5).await.unwrap();
    assert!(found.rows.is_empty() && found.is_weak());
}

#[tokio::test]
async fn one_word_that_no_row_has_does_not_hide_the_song() {
    let catalog = snapshot().await;
    let found = catalog
        .search_tracks("smells like teen spirit xqzvwk", 5)
        .await
        .unwrap();
    assert_eq!(found.rows[0].id, mbid('d', 8));
    assert!(found.is_partial && found.is_weak());
}

#[tokio::test]
async fn artists_of_one_name_and_other_names_are_found() {
    let catalog = snapshot().await;
    assert_eq!(catalog.artist_ids("nirvana").await.len(), 2);
    assert_eq!(catalog.artist_ids("sheena ringo").await, [mbid('a', 7)]);
    assert_eq!(catalog.artist_ids("trio codicia").await, [mbid('a', 9)]);
    assert_eq!(catalog.artist_ids("daft p").await[0], mbid('a', 2));
    assert_eq!(catalog.artist_ids("nirvana live").await[0], mbid('a', 5));
    // Nobody is called that, but his song is.
    assert_eq!(catalog.artist_ids("rainbow chaser").await, [mbid('a', 6)]);
    assert_eq!(
        catalog.album_titles("rainbow chaser").await,
        ["The Story of Simon Simopath"]
    );
}

#[tokio::test]
async fn strange_queries_find_nothing_or_something_but_never_fail() {
    let catalog = snapshot().await;
    let long = "a".repeat(10_000);
    let many = "live ".repeat(2_000);
    let commas = ",".repeat(10_000);
    for query in [
        "",
        " ",
        "\"",
        "\"\"\"",
        "'",
        "\"nirvana",
        "nirvana\"",
        "nirvana OR",
        "AND",
        "NOT",
        "OR OR",
        "NEAR(nirvana, 2)",
        "title:nirvana",
        "nirvana*",
        "*",
        "^nirvana",
        "(",
        ")",
        "{a b}:c",
        "nirvana -live",
        "+",
        "a + b",
        "\0",
        "nir\0vana",
        "\u{1}\u{2}",
        "\u{200b}",
        "nirvana\u{202e}",
        "!!!",
        "???",
        "-",
        "...",
        "%",
        "_",
        "\\",
        "'; DROP TABLE artist; --",
        "\u{10ffff}",
        "\u{301}",
        "🎵",
        "👩‍👩‍👧",
        "ｎｉｒｖａｎａ",
        &long,
        &many,
        &commas,
    ] {
        let short: String = query.chars().take(20).collect();
        assert!(catalog.find_tracks(query, 10).await.is_ok(), "{short:?}");
        assert!(catalog.find_albums(query, 10).await.is_ok(), "{short:?}");
        assert!(catalog.find_artists(query, 10).await.is_ok(), "{short:?}");
        let named = ArtistRef::Name(query);
        let artist = catalog.artist_catalog(named, 10).await;
        assert!(
            !matches!(artist, Err(MetadataError::Unavailable { .. })),
            "{short:?}"
        );
        let of = EditionsOf::Named {
            artist: query,
            title: query,
        };
        assert!(catalog.editions(of).await.is_ok(), "{short:?}");
        assert!(!matches!(
            catalog.album_detail(query).await,
            Ok(_) | Err(MetadataError::Unavailable { .. })
        ));
    }
    for query in [
        "\"nirvana",
        "nirvana*",
        "(nirvana)",
        "ｎｉｒｖａｎａ",
        "nirvana\u{202e}",
    ] {
        assert_eq!(catalog.artist_ids(query).await.len(), 2, "{query:?}");
    }
    assert!(catalog.find_tracks("nirvana", 0).await.unwrap().is_empty());
}

#[tokio::test]
async fn an_album_opens_with_its_discs_in_order() {
    let catalog = snapshot().await;
    let detail = catalog.album_detail(&mbid('c', 1)).await.unwrap();
    assert_eq!(detail.album.id, mbid('c', 1));
    assert_eq!(detail.album.artist, "Various Artists");
    assert_eq!(detail.album.format.as_deref(), Some("2x12\" Vinyl"));
    let tracks: Vec<_> = detail
        .tracks
        .iter()
        .map(|t| {
            (
                t.disc.unwrap(),
                t.position.unwrap(),
                t.title.as_str(),
                t.artist.as_str(),
            )
        })
        .collect();
    assert_eq!(
        tracks,
        [
            (1, 1, "Stayin’ Alive", "Bee Gees"),
            (1, 2, "More Than a Woman", "Bee Gees"),
            (2, 1, "More Than a Woman", "Tavares"),
            (2, 2, "Night Fever", "Bee Gees"),
        ]
    );
    assert_eq!(detail.tracks[0].key, Some(track_key(1, 1).to_string()));
    assert_eq!(detail.tracks[0].id, mbid('d', 6));

    // The video disc has none of its tracks here, and the pregap is a track.
    let detail = catalog.album_detail(&mbid('c', 7)).await.unwrap();
    assert!(detail.tracks.iter().all(|track| track.disc != Some(2)));
    assert_eq!(detail.tracks[0].artist_id, Some(mbid('a', 7)));

    let merged = catalog.album_detail(&mbid('c', 102)).await.unwrap();
    assert_eq!(merged.album.id, mbid('c', 2));
    let missing = catalog.album_detail(&mbid('c', 999)).await;
    assert!(matches!(missing, Err(MetadataError::NotFound { .. })));
    assert!(!missing.unwrap_err().to_string().is_empty());
}

#[tokio::test]
async fn the_editions_of_an_album_are_the_official_ones() {
    let catalog = snapshot().await;
    let release = mbid('c', 3);
    let group = mbid('b', 2);
    let merged = mbid('b', 102);
    let named = EditionsOf::Named {
        artist: "Nirvana",
        title: "Nevermind",
    };
    for of in [
        EditionsOf::Mbid(&release),
        EditionsOf::Mbid(&group),
        EditionsOf::Mbid(&merged),
        named,
    ] {
        let editions = catalog.editions(of).await.unwrap();
        let mut ids: Vec<_> = editions.iter().map(|edition| edition.id.as_str()).collect();
        ids.sort_unstable();
        assert_eq!(ids, [mbid('c', 2), mbid('c', 3), mbid('c', 13)], "{of:?}");
    }
    let editions = catalog.editions(EditionsOf::Mbid(&release)).await.unwrap();
    let deluxe = editions
        .iter()
        .find(|edition| edition.id == mbid('c', 13))
        .unwrap();
    assert_eq!(deluxe.title, "Nevermind (Super Deluxe Edition)");
    assert_eq!(deluxe.year.as_deref(), Some("2011"));
    assert_eq!(deluxe.track_count, 3);
    assert_eq!(deluxe.barcode.as_deref(), Some("0602527779034"));
    assert_eq!(deluxe.release_group_id, Some(group.clone()));

    let unknown = mbid('c', 999);
    let missing = catalog.editions(EditionsOf::Mbid(&unknown)).await;
    assert!(matches!(missing, Err(MetadataError::NotFound { .. })));
    let other = EditionsOf::Named {
        artist: "Tavares",
        title: "Nevermind",
    };
    assert_eq!(catalog.editions(other).await.unwrap(), []);
    // Nobody gave this one a status.
    let no_status = mbid('c', 8);
    let editions = catalog
        .editions(EditionsOf::Mbid(&no_status))
        .await
        .unwrap();
    assert_eq!(editions.len(), 1);
}

#[tokio::test]
async fn an_artist_page_tells_namesakes_apart() {
    let catalog = snapshot().await;
    let page = catalog
        .artist_catalog(ArtistRef::Name("NIRVANA"), 50)
        .await
        .unwrap();
    assert_eq!(page.others.len(), 1);
    assert_ne!(page.artist.id, page.others[0].id);
    assert!(page.artist.disambiguation.is_some() && page.others[0].disambiguation.is_some());

    let id = mbid('a', 5);
    let page = catalog
        .artist_catalog(ArtistRef::Mbid(&id), 50)
        .await
        .unwrap();
    assert_eq!((&page.artist.id, &page.others[0].id), (&id, &mbid('a', 6)));
    let albums: Vec<_> = page
        .albums
        .iter()
        .map(|album| album.title.as_str())
        .collect();
    assert_eq!(albums, ["Nevermind", "MTV Unplugged in New York"]);
    assert!(page.albums_complete && page.singles_complete);
    let songs: Vec<_> = page.top_tracks.iter().map(shown).collect();
    assert!(
        songs.contains(&"Smells Like Teen Spirit / Nirvana".to_string()),
        "{songs:?}"
    );
    assert!(page
        .top_tracks
        .iter()
        .all(|track| track.artist_id.as_ref() == Some(&id)));

    let page = catalog
        .artist_catalog(ArtistRef::Mbid(&id), 1)
        .await
        .unwrap();
    assert_eq!(page.albums.len(), 1);
    assert!(!page.albums_complete);

    for (name, nth) in [("Sheena Ringo", 7), ("daft punk", 2), ("ビージーズ", 3)] {
        let page = catalog.artist_catalog(ArtistRef::Name(name), 50).await;
        assert_eq!(page.unwrap().artist.id, mbid('a', nth), "{name}");
    }
    let merged = mbid('a', 102);
    let page = catalog
        .artist_catalog(ArtistRef::Mbid(&merged), 50)
        .await
        .unwrap();
    assert_eq!(page.artist.id, mbid('a', 2));
    let missing = catalog.artist_catalog(ArtistRef::Name("nobody"), 50).await;
    assert!(matches!(missing, Err(MetadataError::NotFound { .. })));
}

#[tokio::test]
async fn an_alias_makes_nobody_another_artist_of_that_name() {
    let ringo = artist(20, "Sheena Ringo");
    let song = recording(900, "Something Else", 20);
    let mut more: Vec<_> = ringo
        .iter()
        .map(|(table, row)| (*table, row.as_str()))
        .collect();
    more.push(("recording", &song));
    let catalog = snapshot_with_rows(&more, &[]).await;
    let (called_so, by_alias) = (mbid('a', 20), mbid('a', 7));
    for artist in [ArtistRef::Name("Sheena Ringo"), ArtistRef::Mbid(&called_so)] {
        let page = catalog.artist_catalog(artist, 50).await.unwrap();
        assert_eq!((page.artist.id, page.others), (called_so.clone(), vec![]));
    }
    let page = catalog
        .artist_catalog(ArtistRef::Mbid(&by_alias), 50)
        .await
        .unwrap();
    assert_eq!((page.artist.id, page.others), (by_alias, vec![]));
}

#[tokio::test]
async fn the_known_albums_of_an_artist_are_told_unless_there_are_too_many() {
    let catalog = snapshot().await;
    let id = mbid('a', 5);
    let known = catalog.known_albums(&id, 2).await.unwrap();
    assert_eq!(known.map(|known| known.len()), Some(2));
    assert_eq!(catalog.known_albums(&id, 1).await.unwrap(), None);
    assert_eq!(
        catalog.known_albums(&mbid('a', 999), 2).await.unwrap(),
        None
    );
}

#[tokio::test]
async fn a_track_key_leads_to_that_very_track() {
    let catalog = snapshot().await;
    let track = catalog.one(&track_key(3, 8)).await;
    assert_eq!(track.key, track_key(3, 8));
    assert_eq!(track.recording_mbid, mbid('d', 9));
    assert_eq!(track.release_mbid, mbid('c', 3));
    assert_eq!(track.release_group_mbid, Some(mbid('b', 2)));
    assert_eq!(
        (
            track.disc,
            track.disc_count,
            track.position,
            track.track_count
        ),
        (1, 1, 2, 2)
    );
    assert_eq!(track.edition.as_deref(), Some("club edition"));
    assert_eq!(track.barcode.as_deref(), Some("720642442524"));
    assert_eq!(track.isrcs, ["USGF19942503", "USGF19942504"]);
    assert_eq!(track.duration_ms, Some(218_920));
    assert_eq!(track.variant, TrackVariantKind::Studio);
    assert_eq!(track.credits[0].mbid, mbid('a', 5));

    // Both the release and the track were merged into others.
    let merged = catalog.one(&track_key(102, 106)).await;
    assert_eq!(merged.key, track_key(2, 6));
    let elsewhere = catalog.find_by_key(&track_key(3, 106)).await.unwrap();
    assert_eq!(elsewhere, TrackFound::Gone, "track 6 is on release 2");

    let remastered = catalog.one(&track_key(13, 25)).await;
    assert_eq!(remastered.title, "Smells Like Teen Spirit (remastered)");
    assert_eq!(remastered.recording_title, "Smells Like Teen Spirit");
    assert_eq!((remastered.disc, remastered.disc_count), (1, 2));

    let feat = catalog.one(&track_key(5, 10)).await;
    let credits: Vec<_> = feat
        .credits
        .iter()
        .map(|c| (c.name.as_str(), c.join_phrase.as_str()))
        .collect();
    assert_eq!(credits, [("Daft Punk", " feat. "), ("Romanthony", "")]);

    let live = catalog.one(&track_key(4, 9)).await;
    let note = live.recording_note.unwrap();
    assert!(note.starts_with("live, 1993-11-18"), "{note}");
    assert_eq!(live.release_mbid, mbid('c', 4));

    let romanized = catalog.one(&track_key(7, 17)).await;
    let artist = &romanized.credits[0];
    assert_eq!(
        (&*artist.name, &*artist.own_name),
        ("Sheena Ringo", "椎名林檎")
    );
}

#[tokio::test]
async fn a_recording_key_leads_to_every_place_with_the_shown_one_first() {
    let catalog = snapshot().await;
    for release in [3, 13] {
        let TrackFound::Several(found) = catalog
            .find_by_key(&recording_key(release, 9))
            .await
            .unwrap()
        else {
            panic!("it is on more than one release");
        };
        assert_eq!(found[0].release_mbid, mbid('c', release));
        assert!(found
            .iter()
            .all(|track| track.recording_mbid == mbid('d', 9)));
        assert!(found.len() >= 4, "{}", found.len());
        let mut keys: Vec<_> = found.iter().map(|track| track.key.to_string()).collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), found.len());
    }
    let merged = catalog.find_by_key(&recording_key(3, 109)).await.unwrap();
    assert!(matches!(merged, TrackFound::Several(_)));
    let once = catalog.one(&recording_key(5, 2)).await;
    assert_eq!(once.key, track_key(5, 11));
}

#[tokio::test]
async fn a_key_whose_release_or_track_is_gone_says_so() {
    let catalog = snapshot().await;
    for key in [
        track_key(999, 8),
        track_key(3, 999),
        recording_key(999, 9),
        recording_key(3, 999),
    ] {
        let found = catalog.find_by_key(&key).await.unwrap();
        assert_eq!(found, TrackFound::Gone, "{key}");
    }
}

#[tokio::test]
async fn every_key_in_a_row_leads_back_to_its_song() {
    let catalog = snapshot().await;
    for query in [
        "nirvana",
        "daft punk",
        "bee gees",
        "tavares",
        "椎名林檎",
        "codiciada",
        "rainbow",
    ] {
        for track in catalog.find_tracks(query, 50).await.unwrap() {
            let Some(key) = &track.key else {
                assert_eq!(track.release_mbid, None, "{}", shown(&track));
                continue;
            };
            let first = match catalog.find_by_key(&key.parse().unwrap()).await.unwrap() {
                TrackFound::One(found) => *found,
                TrackFound::Several(mut found) => found.remove(0),
                TrackFound::Gone => panic!("{} is gone", shown(&track)),
            };
            assert_eq!(first.recording_mbid, track.id);
            assert_eq!(Some(first.release_mbid), track.release_mbid);
            assert_eq!(
                (Some(first.disc), Some(first.position)),
                (track.disc, track.position)
            );
        }
    }
}

#[tokio::test]
async fn a_deezer_number_leads_to_its_mbids() {
    let catalog = snapshot().await;
    let LinkedToDeezer::Tracks(tracks) = catalog
        .linked_to_deezer(DeezerId::Track(3_135_553))
        .await
        .unwrap()
    else {
        panic!("a track was asked for");
    };
    assert_eq!(tracks[0].id, mbid('d', 1));
    assert!(tracks[0].key.is_some());
    let LinkedToDeezer::Albums(albums) = catalog
        .linked_to_deezer(DeezerId::Album(302_127))
        .await
        .unwrap()
    else {
        panic!("an album was asked for");
    };
    assert_eq!(albums[0].id, mbid('c', 5));
    let LinkedToDeezer::Artists(artists) = catalog
        .linked_to_deezer(DeezerId::Artist(27))
        .await
        .unwrap()
    else {
        panic!("an artist was asked for");
    };
    assert_eq!(artists[0].id, mbid('a', 2));
    for id in [
        DeezerId::Track(1),
        DeezerId::Track(u64::MAX),
        DeezerId::Album(27),
    ] {
        let missing = catalog.linked_to_deezer(id).await;
        assert!(
            matches!(missing, Err(MetadataError::NotFound { .. })),
            "{id:?}"
        );
    }
}

/// The fixture with `change` made to the rows of each table, beside `file`.
fn changed_export(file: &Path, change: impl Fn(&str, String) -> String) -> PathBuf {
    let export = file.with_file_name("export");
    std::fs::create_dir_all(export.join("mbdump")).unwrap();
    let from = options(file).export;
    for name in ["TIMESTAMP", "SCHEMA_SEQUENCE"] {
        std::fs::copy(from.join(name), export.join(name)).unwrap();
    }
    for table in std::fs::read_dir(from.join("mbdump")).unwrap() {
        let table = table.unwrap();
        let name = table.file_name().into_string().unwrap();
        let rows = std::fs::read_to_string(table.path()).unwrap();
        std::fs::write(export.join("mbdump").join(&name), change(&name, rows)).unwrap();
    }
    export
}

fn shuffled(rows: String) -> String {
    let mut rows: Vec<&str> = rows.split_inclusive('\n').collect();
    let third = rows.len() / 3;
    rows.rotate_left(third);
    rows.reverse();
    rows.concat()
}

/// A row of the `recording` table with the fixture's credit `credit`.
fn recording(nth: u32, title: &str, credit: u32) -> String {
    let mbid = mbid('d', nth);
    format!("{nth}\t{mbid}\t{title}\t{credit}\t\\N\t\t0\t2026-01-01 00:00:00+00\tf\n")
}

/// The rows of an artist and of a credit of his, both with the number `nth`.
fn artist(nth: u32, name: &str) -> [(&'static str, String); 3] {
    let changed = "2026-01-01 00:00:00+00";
    let (own, credit) = (mbid('a', nth), mbid('8', nth));
    let dates = "\t\\N".repeat(6);
    [
        (
            "artist",
            format!(
                "{nth}\t{own}\t{name}\t{name}{dates}\t2\t\\N\t\\N\t\t0\t{changed}\tf\t\\N\t\\N\n"
            ),
        ),
        (
            "artist_credit",
            format!("{nth}\t{name}\t1\t1\t{changed}\t0\t{credit}\n"),
        ),
        ("artist_credit_name", format!("{nth}\t0\t{nth}\t{name}\t\n")),
    ]
}

/// The fixture with more recordings, and with listeners for some of all.
async fn snapshot_with(recordings: &str, heard: &[(u32, u32)]) -> Snapshot {
    snapshot_with_rows(&[("recording", recordings)], heard).await
}

/// The fixture with `more` rows of some tables, and with listeners for some recordings.
async fn snapshot_with_rows(more: &[(&str, &str)], heard: &[(u32, u32)]) -> Snapshot {
    snapshot_of(|file| {
        let export = changed_export(file, |table, rows| {
            let more = more.iter().filter(|(name, _)| *name == table);
            more.fold(rows, |rows, (_, more)| rows + more)
        });
        let counts = file.with_file_name("listeners.tsv");
        let lines = heard.iter();
        let lines = lines.map(|(nth, count)| format!("{}\t{count}\n", mbid('d', *nth)));
        std::fs::write(&counts, lines.collect::<String>()).unwrap();
        let mut options = options(file);
        options.export = export;
        options.listeners = Some(counts);
        build(&options).unwrap();
    })
    .await
}

#[tokio::test]
async fn a_little_known_title_of_common_words_is_found_below_hundreds_that_hold_them() {
    for known in [1000..1300, 1000..1600] {
        let longer = |nth: u32| recording(nth, &format!("The Day of the Night {nth}"), 2);
        let rows = recording(900, "The Night", 4) + &known.clone().map(longer).collect::<String>();
        let heard: Vec<_> = known.map(|nth| (nth, 500)).collect();
        let catalog = snapshot_with(&rows, &heard).await;
        assert_eq!(catalog.songs("the night").await[0], "The Night / Tavares");
    }
}

/// Each has to be looked up before it is known to lack the words typed twice like the others.
#[tokio::test]
async fn a_song_recorded_very_often_is_found_by_words_it_has_only_once() {
    let takes = 1000..1100;
    let take = |nth: u32| {
        let (recording, track) = (mbid('d', nth), mbid('e', nth));
        let (length, position) = (100_000 + nth * 20_000, nth - 900);
        let end = "0\t2026-01-01 00:00:00+00\tf\n";
        (
            format!("{nth}\t{recording}\tCome as You Are\t5\t{length}\t\t{end}"),
            format!("{nth}\t{track}\t{nth}\t3\t{position}\t{position}\tCome as You Are\t5\t{length}\t{end}"),
        )
    };
    let (recordings, tracks): (String, String) = takes.map(take).unzip();
    let more = [("recording", &*recordings), ("track", &*tracks)];
    let catalog = snapshot_with_rows(&more, &[]).await;
    let found = catalog.songs("nirvana come as you are come as you are").await;
    assert_eq!(found[0], "Come as You Are / Nirvana");
}

/// Thousands of songs better known than any that nobody has heard.
fn filler() -> (String, Vec<(u32, u32)>) {
    let known = 10_000..16_000;
    let rows = known
        .clone()
        .map(|nth| recording(nth, &format!("Filler {nth}"), 2));
    (rows.collect(), known.map(|nth| (nth, 500)).collect())
}

#[tokio::test]
async fn a_misspelling_that_a_little_known_song_carries_does_not_hide_the_famous_one() {
    let (mut rows, mut heard) = filler();
    rows += &recording(900, "Smels Like Teen Spirit", 4);
    // The right word is far more common.
    rows.extend((1000..1100).map(|nth| recording(nth, &format!("Smells {nth}"), 2)));
    heard.push((8, 1_000_000));
    let catalog = snapshot_with(&rows, &heard).await;
    let found = catalog
        .search_tracks("smels like teen spirit", 20)
        .await
        .unwrap();
    let songs: Vec<_> = found.rows.iter().map(shown).collect();
    assert_eq!(
        songs,
        [
            "Smells Like Teen Spirit / Nirvana",
            "Smels Like Teen Spirit / Tavares"
        ]
    );
    assert_eq!(found.respelled.as_deref(), Some("smells like teen spirit"));
    let albums = catalog.album_titles("smels like teen spirit").await;
    assert_eq!(albums[0], "Nevermind");
}

#[tokio::test]
async fn a_little_known_song_that_was_typed_right_stays_first() {
    let (mut rows, mut heard) = filler();
    rows += &recording(900, "Nirvanna", 4);
    rows += &recording(901, "Aerodynamik", 5);
    // Not known enough to be meant by who types another name.
    heard.push((2, 600));
    let catalog = snapshot_with(&rows, &heard).await;
    for (query, first) in [
        ("tavares nirvanna", "Nirvanna / Tavares"),
        ("nirvana aerodynamik", "Aerodynamik / Nirvana"),
    ] {
        let found = catalog.search_tracks(query, 20).await.unwrap();
        assert_eq!(shown(&found.rows[0]), first, "{query}");
        assert_eq!(found.respelled, None, "{query}");
    }
}

#[tokio::test]
async fn a_name_or_a_title_that_exists_stays_before_a_far_better_known_neighbour() {
    let (mut rows, mut heard) = filler();
    rows += &recording(900, "Something Else", 20);
    rows += &recording(902, "Nirvanna Jam", 4);
    rows += &recording(901, "Aerodynamik", 5);
    rows.extend((1000..1003).map(|nth| recording(nth, &format!("Aerodynamic {nth}"), 4)));
    heard.extend([(8, 1_000_000), (2, 900_000)]);
    let nirvanna = artist(20, "Nirvanna");
    let more: Vec<_> = nirvanna
        .iter()
        .map(|(table, row)| (*table, row.as_str()))
        .collect();
    let more = [more, vec![("recording", rows.as_str())]].concat();
    let catalog = snapshot_with_rows(&more, &heard).await;
    for (query, respelled, first) in [
        (
            "nirvanna",
            Some("nirvana"),
            [
                "Something Else / Nirvanna",
                "Smells Like Teen Spirit / Nirvana",
            ]
            .as_slice(),
        ),
        (
            "aerodynamik",
            Some("aerodynamic"),
            &["Aerodynamik / Nirvana", "Aerodynamic / Daft Punk"],
        ),
        (
            "nirvanna something else",
            None,
            &["Something Else / Nirvanna"],
        ),
    ] {
        let found = catalog.search_tracks(query, 20).await.unwrap();
        let songs: Vec<_> = found.rows.iter().map(shown).collect();
        assert_eq!(songs[..first.len()], *first, "{query}: {songs:?}");
        assert_eq!(found.respelled.as_deref(), respelled, "{query}");
    }
}

#[tokio::test]
async fn the_artist_of_a_far_better_known_song_comes_before_those_who_are_called_like_it() {
    let (mut rows, mut heard) = filler();
    rows += &recording(900, "Something Else", 20);
    rows += &recording(901, "Another Thing", 21);
    rows += &recording(902, "Nirvana", 4);
    rows += &recording(903, "Daft Punk", 4);
    heard.extend([
        (902, 9_000_000),
        (2, 1_000_000),
        (901, 800_000),
        (8, 700_000),
    ]);
    let more = [artist(20, "Aerodynamic"), artist(21, "Aerodynamic Boys")].concat();
    let mut more: Vec<_> = more
        .iter()
        .map(|(table, row)| (*table, row.as_str()))
        .collect();
    more.push(("recording", &rows));
    let catalog = snapshot_with_rows(&more, &heard).await;
    let [daft_punk, nirvana, namesake, called_so, boys] =
        [2, 5, 6, 20, 21].map(|nth| mbid('a', nth));
    let words = "aerodynamic";
    assert_eq!(
        catalog.artist_ids(words).await,
        [daft_punk.clone(), called_so, boys]
    );
    // Somebody known has a name that goes on where the typing stopped.
    assert!(!catalog.artist_ids("aerody").await.contains(&daft_punk));
    // Known by a song that is better known than any of the one with his name, but not by far.
    let tavares = mbid('a', 4);
    assert_eq!(
        catalog.artist_ids("nirvana").await,
        [nirvana, tavares, namesake]
    );
    // His song is less known than those of who has its title for a name.
    assert_eq!(catalog.artist_ids("daft punk").await, [daft_punk]);

    let (songs, albums, artists) = catalog.search_all(words, 20).await;
    assert_eq!(
        songs.unwrap(),
        catalog.search_tracks(words, 20).await.unwrap()
    );
    assert_eq!(
        albums.unwrap(),
        catalog.search_albums(words, 20).await.unwrap()
    );
    assert_eq!(
        artists.unwrap(),
        catalog.search_artists(words, 20).await.unwrap()
    );
}

#[tokio::test]
async fn the_artist_of_a_far_better_known_album_comes_before_those_who_are_called_like_it() {
    let (mut rows, heard) = filler();
    let called_so = ["Nevermind", "Saturday Night Fever", "Someone"];
    for (nth, name) in (20..).zip(called_so) {
        rows += &recording(880 + nth, &format!("Something Else by {name}"), nth);
    }
    rows += &recording(910, "Nevermind", 22);
    rows += &recording(911, "Discovery", 22);
    let more = (20..).zip(called_so).map(|(nth, name)| artist(nth, name));
    let more: Vec<_> = more.flatten().collect();
    let mut more: Vec<_> = more
        .iter()
        .map(|(table, row)| (*table, row.as_str()))
        .collect();
    more.push(("recording", &rows));
    let catalog = snapshot_with_rows(&more, &heard).await;
    let [daft_punk, nirvana, called_nevermind, called_fever, someone] =
        [2, 5, 20, 21, 22].map(|nth| mbid('a', nth));
    assert_eq!(
        catalog.artist_ids("nevermind").await,
        [nirvana, called_nevermind]
    );
    // Nobody is called that.
    assert_eq!(
        catalog.artist_ids("discovery").await[..2],
        [daft_punk, someone]
    );
    // Its artist is Various Artists.
    assert_eq!(
        catalog.artist_ids("saturday night fever").await,
        [called_fever]
    );
    for words in ["nevermind", "discovery"] {
        let (_, albums, artists) = catalog.search_all(words, 20).await;
        assert_eq!(
            albums.unwrap(),
            catalog.search_albums(words, 20).await.unwrap()
        );
        assert_eq!(
            artists.unwrap(),
            catalog.search_artists(words, 20).await.unwrap()
        );
    }
}

#[tokio::test]
async fn a_new_song_of_a_known_artist_does_not_make_him_less_known() {
    let nirvana = super::schema::encode_mbid(&mbid('a', 5)).unwrap();
    let mut places = Vec::new();
    for catalog in [snapshot().await, with_additions().await] {
        let mut lookup = catalog.lookup().await.unwrap();
        let known = lookup.files.best_known_songs(&[nirvana]).await.unwrap();
        places.push(known[&nirvana]);
    }
    assert_eq!(places[0], places[1]);
}

#[tokio::test]
async fn the_plain_song_comes_first_and_the_version_everybody_knows_right_after() {
    let (mut rows, mut heard) = filler();
    rows += &recording(900, "Come as You Are (Vig remix / radio edit)", 5);
    rows += &recording(901, "Come as You Are (Butch remix)", 5);
    rows += &recording(902, "Come as You Are", 4);
    heard.extend([(900, 1_000_000), (901, 100)]);
    let catalog = snapshot_with(&rows, &heard).await;
    let plain = "Come as You Are / Nirvana";
    let remix = "Come as You Are (Vig remix / radio edit) / Nirvana / Remix";
    let other = "Come as You Are (Butch remix) / Nirvana / Remix";
    for (query, first) in [
        ("nirvana come as you are", vec![plain, remix]),
        ("come as you are", vec![plain, remix]),
        ("come as you are remix", vec![remix, other]),
        ("come as you are vig", vec![remix]),
    ] {
        let songs = catalog.songs(query).await;
        assert_eq!(songs[..first.len()], first, "{query}: {songs:?}");
    }
}

#[tokio::test]
async fn the_plain_song_is_found_below_hundreds_that_hold_its_title() {
    let known = 1000..1600;
    let longer = |nth: u32| recording(nth, &format!("Come as You Are or Not {nth}"), 2);
    let rows = recording(900, "Come as You Are (Vig remix)", 5)
        + &known.clone().map(longer).collect::<String>();
    let mut heard: Vec<_> = known.map(|nth| (nth, 500)).collect();
    heard.push((900, 1_000_000));
    let catalog = snapshot_with(&rows, &heard).await;
    assert_eq!(
        catalog.songs("come as you are").await[..2],
        [
            "Come as You Are / Nirvana",
            "Come as You Are (Vig remix) / Nirvana / Remix"
        ]
    );
}

#[tokio::test]
async fn a_key_leads_to_the_same_track_after_a_rebuild_that_renumbers_everything() {
    let before = snapshot().await;
    // Listener counts give other ids to nearly every row.
    let after = snapshot_of(|file| {
        let mut options = options(file);
        options.export = changed_export(file, |_, rows| shuffled(rows));
        options.listeners = Some(listeners());
        build(&options).unwrap();
    })
    .await;
    // Release 9 has no tracks, and release 10 is a video disc.
    for release in (1..=13).filter(|nth| ![9, 10].contains(nth)) {
        let detail = before.album_detail(&mbid('c', release)).await.unwrap();
        for track in detail.tracks {
            let key: CatalogKey = track.key.unwrap().parse().unwrap();
            assert_eq!(before.one(&key).await, after.one(&key).await);
        }
    }
    for (release, recording) in [(5, 1), (6, 1), (11, 1), (2, 8), (13, 8), (2, 9), (3, 9)] {
        let key = recording_key(release, recording);
        let mut both = Vec::new();
        for catalog in [&before, &after] {
            match catalog.find_by_key(&key).await.unwrap() {
                TrackFound::Several(mut tracks) => both.push(tracks.remove(0)),
                other => panic!("{key} led to {other:?}"),
            }
        }
        assert_eq!(both[0], both[1]);
        assert_eq!(both[0].release_mbid, mbid('c', release));
    }
}

#[tokio::test]
async fn a_file_that_is_no_catalog_of_this_schema_is_refused() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("catalog.sqlite");
    let missing = LocalCatalog::open(&file).await;
    assert!(matches!(missing, Err(OpenError::NotACatalog(_))));
    assert!(!file.exists(), "opening must not create a file");

    std::fs::write(&file, "not a database at all".repeat(500)).unwrap();
    assert!(matches!(
        LocalCatalog::open(&file).await,
        Err(OpenError::NotACatalog(_))
    ));
    std::fs::write(&file, "").unwrap();
    assert!(matches!(
        LocalCatalog::open(&file).await,
        Err(OpenError::NotACatalog(_))
    ));

    for (schema, is_new) in [(SCHEMA_VERSION + 1, true), (SCHEMA_VERSION - 1, false)] {
        build_snapshot(&file).unwrap();
        // A newer one may lack everything that this version knows besides `meta`.
        let sql = format!("UPDATE meta SET value = {schema} WHERE key = 'schema'; DROP TABLE code");
        change(&file, &sql).await;
        match LocalCatalog::open(&file).await {
            Err(OpenError::TooNew { found }) => assert!(is_new && found == schema),
            Err(OpenError::TooOld { found }) => assert!(!is_new && found == schema),
            Err(other) => panic!("{other}"),
            Ok(_) => panic!("schema {schema} was opened"),
        }
    }
}

#[tokio::test]
async fn additions_open_only_together_with_the_catalog_that_they_belong_to() {
    let folder = tempfile::tempdir().unwrap();
    let [full, additions] = ["full", "additions"].map(|name| folder.path().join(name));
    build_snapshot(&full).unwrap();
    build_additions(&additions).unwrap();
    let both = LocalCatalog::open_with(&full, &additions).await.unwrap();
    assert_eq!(both.generation(), Some(GENERATION));
    assert_eq!(both.additions(), Some(ADDITIONS_GENERATION));
    let alone = LocalCatalog::open(&full).await.unwrap();
    assert_eq!(alone.additions(), None);

    let refused = LocalCatalog::open(&additions).await;
    assert!(matches!(refused, Err(OpenError::OnlyAdditions)));
    let refused = LocalCatalog::open_with(&full, &full).await;
    assert!(matches!(refused, Err(OpenError::NoAdditions)));
    let missing = LocalCatalog::open_with(&full, &folder.path().join("missing")).await;
    assert!(matches!(missing, Err(OpenError::NotACatalog(_))));

    let other = "20270401-000000-1";
    let sql = format!("UPDATE meta SET value = '{other}' WHERE key = 'generation'");
    change(&full, &sql).await;
    match LocalCatalog::open_with(&full, &additions).await {
        Err(OpenError::OtherBase { base, found }) => {
            assert_eq!((base.as_str(), found.as_str()), (GENERATION, other));
        }
        _ => panic!("the additions belong to another catalog"),
    }
}

/// Searches for what is in either file or in both, with corrections, versions and half words.
const ASKED_OF_BOTH: [&str; 22] = [
    "night ferry",
    "marlow quint",
    "marlow quint night ferry",
    "night ferry demo",
    "night fery",
    "harbor lights",
    "harbour li",
    "マーロウ・クイント",
    "nirvana",
    "come as you are",
    "come as you are remix",
    "come as you are lost reels",
    "nirvana come as you ar",
    "smells like teen spirit",
    "smells like teen spirit lost reels",
    "nirvana drain you",
    "tavares more than a woman",
    // The new album makes the older one of two better known.
    "more than a woman",
    "bee gees more than a woman",
    "stayin alive",
    "stayin alive disco forever",
    "daft punk",
];

#[tokio::test]
async fn a_catalog_with_additions_answers_a_search_like_one_file() {
    let (both, one) = (with_additions().await, later_snapshot().await);
    for query in ASKED_OF_BOTH {
        let without_key = |mut track: CatalogTrack| {
            track.key = None;
            track
        };
        let mut found = both.search_tracks(query, 20).await.unwrap();
        let mut wanted = one.search_tracks(query, 20).await.unwrap();
        // One on no release has no key.
        for track in found.rows.iter().filter(|track| track.album_id.is_some()) {
            let key = track.key.as_deref().unwrap().parse().unwrap();
            let places = match both.find_by_key(&key).await.unwrap() {
                TrackFound::One(place) => vec![*place],
                TrackFound::Several(places) => places,
                other => panic!("{key} led to {other:?}"),
            };
            assert!(places.iter().all(|place| place.recording_mbid == track.id));
            assert_eq!(Some(&places[0].release_mbid), track.release_mbid.as_ref());
        }
        found.rows = found.rows.into_iter().map(without_key).collect();
        wanted.rows = wanted.rows.into_iter().map(without_key).collect();
        assert_eq!(found, wanted, "songs for {query:?}");

        let found = both.search_albums(query, 10).await.unwrap();
        assert_eq!(
            found,
            one.search_albums(query, 10).await.unwrap(),
            "albums for {query:?}"
        );
        let found = both.search_artists(query, 5).await.unwrap();
        assert_eq!(
            found,
            one.search_artists(query, 5).await.unwrap(),
            "artists for {query:?}"
        );
    }
    for limit in 1..4 {
        let found = both.find_tracks("nirvana", limit).await.unwrap();
        assert_eq!(found.len(), limit);
    }
}

#[tokio::test]
async fn an_older_song_on_a_new_album_is_shown_once_and_where_it_was() {
    let both = with_additions().await;
    let found = both
        .find_tracks("nirvana come as you are", 20)
        .await
        .unwrap();
    let shown: Vec<_> = found.iter().map(shown).collect();
    let remix = "Come as You Are (Marlow Quint remix) / Nirvana feat. Marlow Quint / Remix";
    assert_eq!(shown[..2], ["Come as You Are / Nirvana", remix]);
    assert_eq!(
        found
            .iter()
            .filter(|track| track.id == mbid('d', 9))
            .count(),
        1
    );
    assert_eq!(found[0].album_title.as_deref(), Some("Nevermind"));
    // The new album was typed.
    let found = both
        .find_tracks("come as you are lost reels", 1)
        .await
        .unwrap();
    assert_eq!(found[0].album_title.as_deref(), Some("Lost Reels"));
    // The title of the album finds all of it, the best known first. In one file the songs that are
    // at home there come first.
    let one = later_snapshot().await;
    for (query, songs) in [("nirvana lost reels", 4), ("disco forever", 3)] {
        let (mut found, mut wanted) = (both.songs(query).await, one.songs(query).await);
        found.sort();
        wanted.sort();
        assert_eq!((found.len(), &found), (songs, &wanted));
        assert_eq!(
            both.album_titles(query).await,
            one.album_titles(query).await
        );
    }
}

#[tokio::test]
async fn an_artist_of_both_files_has_one_page() {
    let (both, one) = (with_additions().await, later_snapshot().await);
    assert_eq!(
        both.artist_ids("nirvana").await,
        one.artist_ids("nirvana").await
    );
    // Nirvana, one that only the additions know by an old id, and one of the full catalog.
    let old_id = mbid('a', 111);
    let [nirvana, new, daft_punk] = [mbid('a', 5), old_id, mbid('a', 2)];
    for artist in [
        ArtistRef::Mbid(&nirvana),
        ArtistRef::Mbid(&new),
        ArtistRef::Mbid(&daft_punk),
        ArtistRef::Name("Nirvana"),
        ArtistRef::Name("Marlow Quint"),
        ArtistRef::Name("Bee Gees"),
    ] {
        for limit in [1, 3, 100] {
            let mut found = both.artist_catalog(artist, limit).await.unwrap();
            let mut wanted = one.artist_catalog(artist, limit).await.unwrap();
            for track in found.top_tracks.iter_mut().chain(&mut wanted.top_tracks) {
                track.key = None;
            }
            assert_eq!(found, wanted, "{artist:?} with {limit}");
        }
    }
}

#[tokio::test]
async fn the_known_albums_of_an_artist_are_those_of_both_files() {
    let (both, one) = (with_additions().await, later_snapshot().await);
    let full = snapshot().await;
    let (nirvana, mut has_newer) = (mbid('a', 5), false);
    let sorted = |known: Option<Vec<String>>| {
        let mut known = known.unwrap();
        known.sort();
        known
    };
    let known = sorted(both.known_albums(&nirvana, 100).await.unwrap());
    assert_eq!(
        known,
        sorted(one.known_albums(&nirvana, 100).await.unwrap())
    );
    let too_few = both.known_albums(&nirvana, known.len() - 1).await;
    assert_eq!(too_few.unwrap(), None);

    let page = both.artist_catalog(ArtistRef::Mbid(&nirvana), 100).await;
    for album in page.unwrap().albums {
        let releases = [album.id];
        assert!(both.has_any_release(&releases).await.unwrap());
        has_newer |= !full.has_any_release(&releases).await.unwrap();
    }
    assert!(has_newer);
}

#[tokio::test]
async fn an_album_is_found_below_hundreds_of_which_one_was_merged_since() {
    let folder = tempfile::tempdir().unwrap();
    let [full, additions] = ["full", "additions"].map(|name| folder.path().join(name));
    build_snapshot(&full).unwrap();
    build_additions(&additions).unwrap();
    let copies =
        "WITH RECURSIVE nth(n) AS (SELECT 1000 UNION ALL SELECT n + 1 FROM nth WHERE n < 1600)
        INSERT INTO album
          SELECT n, randomblob(16), iif(n = 1600, 'The Night', 'The Day of the Night ' || n),
                 credit, kind, kinds, date, 90000 + n, 90000 + n
            FROM nth JOIN album ON title = 'Nevermind';
        INSERT INTO edition
          SELECT main_edition, randomblob(16), id, NULL, NULL, date, NULL, NULL, 1, NULL, 1, 1
            FROM album WHERE id >= 1000;
        INSERT INTO album_fts(rowid, text) SELECT id, lower(title) FROM album WHERE id >= 1000;
        UPDATE album SET mbid = x'000102030405060708090a0b0c0d0e0f' WHERE id = 1007;";
    change(&full, copies).await;
    let merged = "INSERT INTO redirect (kind, mbid, id)
        SELECT 2, x'000102030405060708090a0b0c0d0e0f', min(id) FROM album";
    change(&additions, merged).await;
    let both = Snapshot {
        catalog: LocalCatalog::open_with(&full, &additions).await.unwrap(),
        _folder: folder,
    };
    assert_eq!(both.album_titles("the night").await[0], "The Night");
    let found = both.album_titles("the day of the night 1007").await;
    assert!(!found.contains(&"The Day of the Night 1007".to_string()));
}

#[tokio::test]
async fn an_artist_who_got_another_name_since_has_it_on_the_page_too() {
    let folder = tempfile::tempdir().unwrap();
    let [full, additions] = ["full", "additions"].map(|name| folder.path().join(name));
    build_snapshot(&full).unwrap();
    build_additions(&additions).unwrap();
    let sql = "UPDATE artist SET name = 'Seattle Trio' WHERE name = 'Nirvana'";
    change(&additions, sql).await;
    let both = LocalCatalog::open_with(&full, &additions).await.unwrap();
    let nirvana = mbid('a', 5);
    let page = both.artist_catalog(ArtistRef::Mbid(&nirvana), 100).await;
    let page = page.unwrap();
    assert_eq!(page.artist.name, "Seattle Trio");
    let is_there = |title: &str| page.albums.iter().any(|album| album.title == title);
    assert!(is_there("Nevermind") && is_there("Lost Reels"));
    // One that was merged into another since keeps his own page.
    let old_id = nirvana.replace('-', "");
    let sql = format!(
        "UPDATE artist SET mbid = x'{}' WHERE name = 'Seattle Trio';
         INSERT INTO redirect (kind, mbid, id)
           SELECT 1, x'{old_id}', id FROM artist WHERE name = 'Seattle Trio'",
        mbid('a', 99).replace('-', "")
    );
    change(&additions, &sql).await;
    let both = LocalCatalog::open_with(&full, &additions).await.unwrap();
    let page = both.artist_catalog(ArtistRef::Mbid(&nirvana), 100).await;
    let artist = page.unwrap().artist;
    assert_eq!((artist.id, &*artist.name), (nirvana, "Nirvana"));
}

#[tokio::test]
async fn an_album_a_key_or_a_deezer_number_is_found_in_either_file() {
    let (both, one) = (with_additions().await, later_snapshot().await);
    // By an old id too.
    for release in [2, 5, 14, 15, 16, 18, 114] {
        let release = mbid('c', release);
        let found = both.album_detail(&release).await.unwrap();
        assert_eq!(found, one.album_detail(&release).await.unwrap());
        for track in &found.tracks {
            let key: CatalogKey = track.key.as_deref().unwrap().parse().unwrap();
            assert_eq!(both.one(&key).await, one.one(&key).await);
        }
        let of = EditionsOf::Mbid(&release);
        let found = both.editions(of).await.unwrap();
        assert_eq!(found, one.editions(of).await.unwrap());
    }
    for (artist, title) in [("Marlow Quint", "Night Ferry"), ("Nirvana", "Nevermind")] {
        let of = EditionsOf::Named { artist, title };
        let found = both.editions(of).await.unwrap();
        assert!(!found.is_empty());
        assert_eq!(found, one.editions(of).await.unwrap());
    }
    let missing = mbid('c', 999);
    assert!(both.album_detail(&missing).await.is_err());
    for id in [
        DeezerId::Artist(4200),
        DeezerId::Album(5200),
        DeezerId::Track(6200),
    ] {
        let found = both.linked_to_deezer(id).await.unwrap();
        assert_eq!(found, one.linked_to_deezer(id).await.unwrap());
    }
    assert!(both.linked_to_deezer(DeezerId::Album(1)).await.is_err());
}

#[tokio::test]
async fn the_full_catalog_answers_alone_when_its_additions_cannot_be_read() {
    let folder = tempfile::tempdir().unwrap();
    let [full, additions] = ["full", "additions"].map(|name| folder.path().join(name));
    build_snapshot(&full).unwrap();
    build_additions(&additions).unwrap();
    // Opening them needs none of these.
    let lost = ["artist", "album", "edition", "recording", "deezer"];
    let sql = lost.map(|table| format!("DROP TABLE {table};")).concat();
    change(&additions, &sql).await;
    let both = LocalCatalog::open_with(&full, &additions).await.unwrap();
    let alone = LocalCatalog::open(&full).await.unwrap();

    for words in ["nirvana", "come as you are", "nevermind", "nirvna"] {
        let (tracks, albums, artists) = both.search_all(words, 20).await;
        let own = alone.search_all(words, 20).await;
        assert_eq!(tracks.unwrap(), own.0.unwrap(), "{words}");
        assert_eq!(albums.unwrap(), own.1.unwrap(), "{words}");
        assert_eq!(artists.unwrap(), own.2.unwrap(), "{words}");
    }
    let (nirvana, nevermind) = (mbid('a', 5), mbid('c', 2));
    for artist in [ArtistRef::Name("Nirvana"), ArtistRef::Mbid(&nirvana)] {
        let page = both.artist_catalog(artist, 50).await.unwrap();
        assert_eq!(page, alone.artist_catalog(artist, 50).await.unwrap());
    }
    let (artist, title) = ("Nirvana", "Nevermind");
    let named = EditionsOf::Named { artist, title };
    for of in [EditionsOf::Mbid(&nevermind), named] {
        let found = both.editions(of).await.unwrap();
        assert_eq!(found, alone.editions(of).await.unwrap());
    }
    let whole = both.whole_release(&nevermind).await.unwrap();
    assert_eq!(whole, alone.whole_release(&nevermind).await.unwrap());
    // What the full catalog does not have is looked for in the other file.
    let missing = mbid('c', 999);
    let gone = both.album_detail(&missing).await.unwrap_err();
    assert!(matches!(gone, MetadataError::NotFound { .. }), "{gone}");
    assert_eq!(both.whole_release(&missing).await.unwrap(), None);
    let key = CatalogKey::track(&missing, &mbid('e', 999)).unwrap();
    assert_eq!(both.find_by_key(&key).await.unwrap(), TrackFound::Gone);
    let gone = both.linked_to_deezer(DeezerId::Album(1)).await.unwrap_err();
    assert!(matches!(gone, MetadataError::NotFound { .. }), "{gone}");
    let known = both.known_albums(&nirvana, 50).await.unwrap();
    assert_eq!(known, alone.known_albums(&nirvana, 50).await.unwrap());
    assert!(!both.has_any_release(&[missing]).await.unwrap());
}

#[tokio::test]
async fn an_album_that_was_merged_into_a_new_one_is_not_shown_beside_it() {
    let folder = tempfile::tempdir().unwrap();
    let [full, additions] = ["full", "additions"].map(|name| folder.path().join(name));
    build_snapshot(&full).unwrap();
    build_additions(&additions).unwrap();
    let nevermind = mbid('b', 2).replace('-', "");
    let sql = format!(
        "INSERT INTO redirect (kind, mbid, id)
           SELECT 2, x'{nevermind}', id FROM album WHERE title = 'Lost Reels'"
    );
    change(&additions, &sql).await;
    let alone = LocalCatalog::open(&full).await.unwrap();
    let both = LocalCatalog::open_with(&full, &additions).await.unwrap();
    let artist = mbid('a', 5);
    for (catalog, is_there) in [(alone, true), (both, false)] {
        let found = catalog.find_albums("nirvana", 20).await.unwrap();
        assert_eq!(
            found.iter().any(|album| album.title == "Nevermind"),
            is_there
        );
        let page = catalog.artist_catalog(ArtistRef::Mbid(&artist), 100).await;
        let albums = page.unwrap().albums;
        assert_eq!(
            albums.iter().any(|album| album.title == "Nevermind"),
            is_there
        );
    }
}

#[tokio::test]
async fn a_missing_album_does_not_keep_a_search_from_ending() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("catalog.sqlite");
    build_snapshot(&file).unwrap();
    change(&file, "DELETE FROM album").await;
    let catalog = LocalCatalog::open(&file).await.unwrap();
    let found = catalog.search_tracks("nirvana come as you are live", 5);
    let found = tokio::time::timeout(Duration::from_secs(5), found).await;
    assert!(found.is_ok(), "the search does not end");
}

#[tokio::test]
async fn a_catalog_in_a_folder_with_an_odd_name_leaves_nothing_beside_it() {
    let folder = tempfile::tempdir().unwrap();
    let inner = folder.path().join("my music? 100% #1 & é");
    std::fs::create_dir(&inner).unwrap();
    let file = inner.join("catalog.sqlite");
    build_snapshot(&file).unwrap();
    let before = std::fs::read(&file).unwrap();
    let catalog = LocalCatalog::open(&file).await.unwrap();
    assert!(!catalog.find_tracks("nirvana", 5).await.unwrap().is_empty());
    drop(catalog);
    assert_eq!(std::fs::read_dir(&inner).unwrap().count(), 1);
    assert_eq!(std::fs::read(&file).unwrap(), before);
}

#[tokio::test]
async fn the_file_is_read_and_never_mapped() {
    let catalog = snapshot().await;
    let mut lookup = catalog.lookup().await.unwrap();
    let mapped = sqlx::query_scalar::<_, i64>("PRAGMA mmap_size");
    // No row where SQLite was built without mapping.
    let mapped = mapped
        .fetch_optional(&mut *lookup.files.dbs[0])
        .await
        .unwrap();
    assert_eq!(mapped.unwrap_or(0), 0);
}

/// Runs for hours when nothing stops it.
const ENDLESS: &str = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n)
                       SELECT count(*) FROM n";

#[tokio::test]
async fn a_lookup_that_is_dropped_stops_and_gives_its_connection_back() {
    let catalog = with_additions().await;
    for at in 0..16 {
        let mut lookup = catalog.lookup().await.unwrap();
        let db = &mut *lookup.files.dbs[at % 2];
        let endless = sqlx::query_scalar::<_, i64>(ENDLESS).fetch_one(db);
        let stopped = tokio::time::timeout(Duration::from_millis(50), endless).await;
        assert!(stopped.is_err());
    }
    // There are fewer connections than lookups were dropped, so some are used again.
    let started = Instant::now();
    let searches = (0..40).map(|_| catalog.find_tracks("nirvana come as you are", 5));
    for found in futures::future::join_all(searches).await {
        assert_eq!(found.unwrap()[0].id, mbid('d', 9));
    }
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );
}

#[tokio::test]
async fn waiting_for_a_connection_takes_no_time_from_a_lookup() {
    let limit = Duration::from_millis(300);
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("catalog.sqlite");
    build_snapshot(&file).unwrap();
    let catalog = LocalCatalog::open(&file).await.unwrap();
    let catalog = catalog.with_time_limit(limit);
    let mut busy = Vec::new();
    for _ in 0..4 {
        busy.push(catalog.lookup().await.unwrap());
    }
    let freed = async {
        tokio::time::sleep(2 * limit).await;
        drop(busy);
    };
    let (lookup, ()) = tokio::join!(catalog.lookup(), freed);
    let count = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n LIMIT 10000)
                 SELECT count(*) FROM n";
    let count = sqlx::query_scalar::<_, i64>(count);
    let count = count.fetch_one(&mut *lookup.unwrap().files.dbs[0]).await;
    assert_eq!(count.unwrap(), 10_000);
}
