//! The answers in `fixtures/clips` are real, without their addresses.

use shared::catalog_key::CatalogKey;
use shared::clips::ClipRegion;
use shared::search_norm::TrackVariantKind;

use super::itunes::{parse, Itunes};
use super::matching::{conflict, Conflict};
use super::*;
use crate::catalog_track::{CreditedArtist, TrackOccurrence};
use crate::test_http::{serve, serve_with_headers, Reply};
use crate::traits::ClipSource;

macro_rules! answer {
    ($name:literal) => {
        parse(include_bytes!(concat!(
            "../../fixtures/clips/",
            $name,
            ".json"
        )))
        .unwrap()
    };
}

fn region(code: &str) -> ClipRegion {
    ClipRegion::parse(code).unwrap()
}

fn typed() -> ClipLookup {
    ClipLookup::Words("what was typed".to_string())
}

fn barcode() -> ClipLookup {
    ClipLookup::Barcode("044003238480".to_string())
}

fn credit(names: &[(&str, &str)]) -> Vec<CreditedArtist> {
    let artist = |(name, join): &(&str, &str)| CreditedArtist {
        mbid: String::new(),
        name: name.to_string(),
        own_name: name.to_string(),
        join_phrase: join.to_string(),
    };
    names.iter().map(artist).collect()
}

/// A track of an album by one artist. `place` is disc, discs, position and tracks of the disc.
fn track(artist: &str, title: &str, album: &str, place: [u32; 4], ms: u32) -> TrackOccurrence {
    let id = "0bbcc0df-54de-40bf-86b0-bf8c515c30de";
    TrackOccurrence {
        key: CatalogKey::track(id, id).unwrap(),
        recording_mbid: id.to_string(),
        release_mbid: id.to_string(),
        release_track_mbid: id.to_string(),
        release_group_mbid: None,
        title: title.to_string(),
        recording_title: title.to_string(),
        recording_note: None,
        credits: credit(&[(artist, "")]),
        release_title: album.to_string(),
        release_credits: credit(&[(artist, "")]),
        release_types: vec!["Album".to_string()],
        edition: None,
        date: None,
        country: None,
        format: None,
        barcode: None,
        disc: place[0],
        disc_count: place[1],
        position: place[2],
        track_count: place[3],
        duration_ms: Some(ms),
        isrcs: Vec::new(),
        variant: TrackVariantKind::Studio,
        is_explicit: None,
    }
}

fn phuket_sunrise() -> TrackOccurrence {
    TrackOccurrence {
        date: Some("2021-03-26".to_string()),
        barcode: Some("00044003238480".to_string()),
        ..track(
            "Zeds Dead",
            "phuket sunrise",
            "Catching Z’s",
            [1, 1, 4, 13],
            225_000,
        )
    }
}

fn get_lucky() -> TrackOccurrence {
    let guests = [
        ("Daft Punk", " feat. "),
        ("Pharrell Williams", " & "),
        ("Nile Rodgers", ""),
    ];
    TrackOccurrence {
        credits: credit(&guests),
        date: Some("2013-05-17".to_string()),
        edition: Some("Apple Digital Master".to_string()),
        ..track(
            "Daft Punk",
            "Get Lucky",
            "Random Access Memories",
            [1, 1, 8, 13],
            367_000,
        )
    }
}

fn reaper() -> TrackOccurrence {
    let title = "(Don’t Fear) The Reaper";
    track(
        "Blue Öyster Cult",
        title,
        "Agents of Fortune",
        [1, 1, 3, 10],
        308_123,
    )
}

fn humble() -> TrackOccurrence {
    TrackOccurrence {
        date: Some("2017-04-14".to_string()),
        ..track("Kendrick Lamar", "HUMBLE.", "DAMN.", [1, 1, 8, 14], 177_000)
    }
}

fn first_love(title: &str, position: u32, ms: u32) -> TrackOccurrence {
    let mut track = track(
        "宇多田ヒカル",
        title,
        "First Love",
        [1, 1, position, 11],
        ms,
    );
    track.edition = Some("2014 remastered, Mastered for iTunes".to_string());
    track.date = Some("2014-03-10".to_string());
    track
}

/// The id of the row that was picked.
fn picked(
    track: &TrackOccurrence,
    rows: &[ClipRow],
    code: &str,
    lookup: &ClipLookup,
) -> Result<u64, NoClip> {
    clip_of(track, rows, region(code), lookup).map(|found| found.row.id)
}

/// The edition that the listener is told of.
fn told<'a>(track: &TrackOccurrence, rows: &'a [ClipRow], lookup: &ClipLookup) -> Option<&'a str> {
    let region = rows[0].region.unwrap();
    clip_of(track, rows, region, lookup).unwrap().other_edition
}

/// Why the row `id` is not `track`.
fn why(
    track: &TrackOccurrence,
    rows: &[ClipRow],
    id: u64,
    lookup: &ClipLookup,
) -> Option<Conflict> {
    let row = rows.iter().find(|row| row.id == id).unwrap();
    conflict(track, row, row.region.unwrap(), lookup)
}

#[test]
fn a_song_is_found_in_each_region_by_its_facts() {
    let track = phuket_sunrise();
    assert_eq!(
        picked(&track, &answer!("phuket_sunrise_fr"), "FR", &typed()),
        Ok(1553119901)
    );
    assert_eq!(
        picked(&track, &answer!("phuket_sunrise_us"), "US", &typed()),
        Ok(1553119901)
    );
}

#[test]
fn another_region_is_never_used() {
    let rows = answer!("phuket_sunrise_us");
    assert_eq!(
        picked(&phuket_sunrise(), &rows, "FR", &typed()),
        Err(NoClip::NoSuchSong)
    );
}

#[test]
fn a_video_as_long_as_the_song_is_not_the_song() {
    let rows = answer!("catching_zs_barcode_fr");
    assert_eq!(rows.iter().filter(|row| row.is_video).count(), 13);
    assert_eq!(rows.len(), 26);
    let track = phuket_sunrise();
    assert_eq!(picked(&track, &rows, "FR", &barcode()), Ok(1553119901));
    assert_eq!(
        why(&track, &rows, 1560507053, &barcode()),
        Some(Conflict::Video)
    );
}

#[test]
fn a_song_without_a_preview_has_nothing_to_hear() {
    let mut rows = answer!("phuket_sunrise_fr");
    rows[0].address = None;
    assert_eq!(
        picked(&phuket_sunrise(), &rows, "FR", &typed()),
        Err(NoClip::NothingToHear)
    );
}

#[test]
fn a_shared_isrc_does_not_make_two_performers_one() {
    let rows = answer!("more_than_a_woman_us");
    let film = "Saturday Night Fever: The Original Movie Sound Track";
    let on_the_film = |artist, position, ms| TrackOccurrence {
        release_credits: credit(&[("Various Artists", "")]),
        release_types: vec!["Album".to_string(), "Soundtrack".to_string()],
        isrcs: vec!["GBAKW7701041".to_string()],
        ..track(artist, "More Than a Woman", film, [1, 1, position, 17], ms)
    };
    let bee_gees = on_the_film("Bee Gees", 4, 196_440);
    let tavares = on_the_film("Tavares", 7, 196_040);
    assert_eq!(picked(&bee_gees, &rows, "US", &barcode()), Ok(1445668468));
    assert_eq!(picked(&tavares, &rows, "US", &barcode()), Ok(1445668677));

    let misplaced = on_the_film("Tavares", 4, 196_440);
    assert_eq!(
        why(&misplaced, &rows, 1445668468, &barcode()),
        Some(Conflict::Artist)
    );
}

#[test]
fn every_version_of_a_song_is_told_from_the_others() {
    let rows = answer!("get_lucky_us");
    let track = get_lucky();
    assert_eq!(picked(&track, &rows, "US", &typed()), Ok(617154366));
    assert_eq!(
        why(&track, &rows, 1673536443, &typed()),
        Some(Conflict::Place)
    );
    assert_eq!(
        why(&track, &rows, 1708115310, &typed()),
        Some(Conflict::Title)
    );
    assert_eq!(
        why(&track, &rows, 1708115310, &barcode()),
        Some(Conflict::Title)
    );

    let anniversary = TrackOccurrence {
        disc_count: 2,
        edition: Some("10th anniversary edition".to_string()),
        date: Some("2023-05-12".to_string()),
        duration_ms: Some(369_626),
        ..get_lucky()
    };
    assert_eq!(picked(&anniversary, &rows, "US", &typed()), Ok(1673536443));
    // A plain edition of two discs says nothing of an anniversary.
    let plain = TrackOccurrence {
        edition: None,
        date: None,
        ..anniversary
    };
    assert_eq!(
        why(&plain, &rows, 1673536443, &typed()),
        Some(Conflict::Album)
    );

    let drumless = TrackOccurrence {
        title: "Get Lucky (drumless edition)".to_string(),
        recording_title: "Get Lucky (drumless edition)".to_string(),
        release_title: "Random Access Memories (drumless edition)".to_string(),
        date: Some("2023-11-17".to_string()),
        duration_ms: Some(369_747),
        edition: None,
        ..get_lucky()
    };
    assert_eq!(picked(&drumless, &rows, "US", &typed()), Ok(1708115310));
    assert_eq!(
        why(&drumless, &rows, 617154366, &barcode()),
        Some(Conflict::Title)
    );

    let remix = TrackOccurrence {
        title: "Get Lucky (Daft Punk remix)".to_string(),
        release_title: "Get Lucky (Daft Punk remix)".to_string(),
        variant: TrackVariantKind::Remix,
        disc: 1,
        position: 1,
        track_count: 1,
        duration_ms: Some(632_694),
        edition: None,
        ..get_lucky()
    };
    assert_eq!(picked(&remix, &rows, "US", &typed()), Ok(664332744));
    let studio = TrackOccurrence {
        variant: TrackVariantKind::Studio,
        ..remix
    };
    assert_eq!(
        why(&studio, &rows, 664332744, &barcode()),
        Some(Conflict::Version)
    );
}

#[test]
fn a_song_of_a_compilation_is_the_one_on_that_compilation() {
    let rows = answer!("get_lucky_us");
    let track = TrackOccurrence {
        credits: credit(&[("Daft Punk", " feat. "), ("Pharrell Williams", "")]),
        release_credits: credit(&[("Various Artists", "")]),
        recording_note: Some("radio edit".to_string()),
        ..track(
            "Daft Punk",
            "Get Lucky",
            "2014 GRAMMY Nominees",
            [1, 1, 5, 18],
            248_000,
        )
    };
    assert_eq!(picked(&track, &rows, "US", &typed()), Ok(791354180));
    let own = TrackOccurrence {
        release_credits: credit(&[("Daft Punk", "")]),
        ..track
    };
    assert_eq!(why(&own, &rows, 791354180, &typed()), Some(Conflict::Album));
}

#[test]
fn a_demo_and_a_concert_are_not_the_studio_song() {
    let rows = answer!("reaper_us");
    assert_eq!(picked(&reaper(), &rows, "US", &typed()), Ok(217556132));

    let at = |place: [u32; 4], album: &str, ms| TrackOccurrence {
        release_title: album.to_string(),
        disc: place[0],
        disc_count: place[1],
        position: place[2],
        track_count: place[3],
        duration_ms: Some(ms),
        ..reaper()
    };
    let concert = at([1, 1, 13, 13], "Extraterrestrial Live", 392_129);
    assert_eq!(
        why(&concert, &rows, 186081047, &barcode()),
        Some(Conflict::Version)
    );
    let concert = TrackOccurrence {
        variant: TrackVariantKind::Live,
        ..concert
    };
    assert_eq!(picked(&concert, &rows, "US", &typed()), Ok(186081047));

    let demo = at([2, 2, 2, 18], "Rarities (1969-1988)", 378_867);
    assert_eq!(
        why(&demo, &rows, 1131348299, &barcode()),
        Some(Conflict::Title)
    );
    let demo = TrackOccurrence {
        variant: TrackVariantKind::Demo,
        ..demo
    };
    assert_eq!(picked(&demo, &rows, "US", &typed()), Ok(1131348299));
}

#[test]
fn the_same_song_twice_on_a_release_is_told_by_its_place() {
    let rows = answer!("reaper_us");
    let first = TrackOccurrence {
        release_title: "Cult Classic".to_string(),
        recording_note: Some("1994 re-recording".to_string()),
        position: 1,
        track_count: 14,
        duration_ms: Some(307_654),
        ..reaper()
    };
    assert_eq!(picked(&first, &rows, "US", &barcode()), Ok(1482042412));
    let last = TrackOccurrence {
        title: "(Don’t Fear) The Reaper (TV mix)".to_string(),
        recording_title: "(Don’t Fear) The Reaper (TV mix)".to_string(),
        recording_note: None,
        position: 13,
        duration_ms: Some(308_397),
        ..first
    };
    assert_eq!(
        why(&last, &rows, 1482043253, &barcode()),
        Some(Conflict::Title)
    );
}

#[test]
fn of_two_equal_pressings_either_will_do() {
    let mut rows = answer!("reaper_us");
    let track = TrackOccurrence {
        release_title: "Rock: The Train Kept a Rollin’".to_string(),
        release_credits: credit(&[("Various Artists", "")]),
        disc_count: 2,
        position: 19,
        track_count: 23,
        duration_ms: Some(230_800),
        ..reaper()
    };
    assert_eq!(picked(&track, &rows, "US", &typed()), Ok(155679743));
    assert_eq!(told(&track, &rows, &typed()), None);
    let first = rows.iter_mut().find(|row| row.id == 155679743).unwrap();
    first.address = None;
    assert_eq!(picked(&track, &rows, "US", &typed()), Ok(333333917));
    assert_eq!(told(&track, &rows, &typed()), None);
    let second = rows.iter_mut().find(|row| row.id == 333333917).unwrap();
    // Both can be the song, but they are not one another.
    second.duration_ms = Some(232_900);
    assert_eq!(picked(&track, &rows, "US", &typed()), Err(NoClip::Several));
}

/// "phuket sunrise" as another edition sells it.
fn reissued(change: impl Fn(&mut ClipRow)) -> Vec<ClipRow> {
    let mut rows = answer!("phuket_sunrise_fr");
    rows[0].album = "Catching Z’s (Deluxe Edition)".to_string();
    rows[0].track_count = 20;
    change(&mut rows[0]);
    rows
}

#[test]
fn another_edition_of_the_album_has_the_same_recording() {
    let track = phuket_sunrise();
    let found = |change: &dyn Fn(&mut ClipRow)| {
        let rows = reissued(change);
        let found = picked(&track, &rows, "FR", &typed());
        assert_eq!(picked(&track, &rows, "FR", &barcode()), found);
        found
    };
    let same = Ok(1553119901);
    assert_eq!(found(&|_| {}), same);
    for album in [
        "Catching Z's",
        "Catching Z's (Remastered)",
        "Catching Z's (2031 Remaster)",
        "Catching Z's (10th Anniversary Super Deluxe Edition)",
        "Catching Z's (Bonus Track Version)",
        "Catching Z's [Expanded Edition]",
    ] {
        assert_eq!(found(&|row| row.album = album.into()), same, "{album}");
    }
    for title in [
        "phuket sunrise (Remastered)",
        "phuket sunrise - Remastered 2031",
        "phuket sunrise (2031 Digital Remaster)",
    ] {
        assert_eq!(found(&|row| row.title = title.into()), same, "{title}");
    }
}

#[test]
fn another_edition_with_another_recording_is_refused() {
    let track = phuket_sunrise();
    let refused = |what: &str, change: &dyn Fn(&mut ClipRow)| {
        let rows = reissued(change);
        for lookup in [typed(), barcode()] {
            let found = picked(&track, &rows, "FR", &lookup);
            assert_eq!(found, Err(NoClip::NoSuchSong), "{what}");
        }
    };
    for album in [
        "Catching Z's (Acoustic)",
        "Catching Z's (Instrumental Edition)",
        "Catching Z's (2031)",
        "Catching Z's (2031 Mix)",
        "Catching Z's (Mono)",
        "Catching Z's Sessions",
        "Catching Z's (Re-Recorded)",
        "Catching Z's (Zeds' Version)",
        "Catching Z's 2",
        "Greatest Hits",
    ] {
        refused(album, &|row| row.album = album.into());
    }
    for title in [
        "phuket sunrise (2031)",
        "phuket sunrise (2031 Mix)",
        "phuket sunrise (Mono)",
        "phuket sunrise (Deluxe)",
        "phuket sunrise (Live)",
        "phuket sunrise (Alternate Take)",
        "phuket sunrise (Remastered Demo)",
    ] {
        refused(title, &|row| row.title = title.into());
    }
    refused("length", &|row| row.duration_ms = Some(227_000));
    refused("no length", &|row| row.duration_ms = None);
    refused("video", &|row| row.is_video = true);
    refused("artist", &|row| row.artist = "Zeds Dead & Else".into());
    refused("clean", &|row| row.words = Wording::Clean);
    refused("bonus disc", &|row| row.disc = 2);
    refused("compilation", &|row| {
        row.album_artist = Some("Various Artists".into())
    });
}

#[test]
fn a_newer_song_has_to_say_that_it_is_a_reissue() {
    let newer = |album: &str| {
        let rows = reissued(|row| {
            row.album = album.to_string();
            row.year = Some("2031".to_string());
        });
        picked(&phuket_sunrise(), &rows, "FR", &typed())
    };
    assert_eq!(newer("Catching Z's"), Err(NoClip::NoSuchSong));
    assert_eq!(newer("Catching Z's (Remastered)"), Ok(1553119901));
    let legacy = TrackOccurrence {
        release_title: "Legacy".to_string(),
        ..phuket_sunrise()
    };
    let rows = reissued(|row| {
        row.album = "Legacy".to_string();
        row.year = Some("2031".to_string());
    });
    assert_eq!(
        picked(&legacy, &rows, "FR", &typed()),
        Err(NoClip::NoSuchSong)
    );
    let undated = TrackOccurrence {
        date: None,
        ..phuket_sunrise()
    };
    let rows = reissued(|_| {});
    assert_eq!(
        picked(&undated, &rows, "FR", &typed()),
        Err(NoClip::NoSuchSong)
    );
}

#[test]
fn what_sets_our_edition_apart_is_heard_in_no_other() {
    let rows = reissued(|_| {});
    let found = |edition: &str, note: &str| {
        let track = TrackOccurrence {
            edition: Some(edition.to_string()),
            recording_note: Some(note.to_string()),
            ..phuket_sunrise()
        };
        picked(&track, &rows, "FR", &typed()).is_ok()
    };
    for edition in [
        "mono",
        "2031 remix",
        "new mix",
        "re-recorded",
        "instrumental",
    ] {
        assert!(!found(edition, ""), "{edition}");
    }
    for note in ["mono", "2031 mix", "re-recording", "demo", "alternate take"] {
        assert!(!found("", note), "{note}");
    }
    assert!(found("limited edition, digipak", "2031 remaster"));
}

#[test]
fn a_song_twice_on_another_edition_is_neither() {
    let mut rows = reissued(|_| {});
    let mut twin = rows[0].clone();
    twin.id += 1;
    twin.position = 17;
    rows.push(twin);
    let track = phuket_sunrise();
    assert_eq!(picked(&track, &rows, "FR", &typed()), Err(NoClip::Several));
    // On two editions they are one recording, and the place tells which is nearer.
    rows[1].release += 1;
    assert_eq!(picked(&track, &rows, "FR", &typed()), Ok(rows[0].id));
    rows[1].words = Wording::Explicit;
    assert_eq!(picked(&track, &rows, "FR", &typed()), Err(NoClip::Several));
}

#[test]
fn a_song_without_bad_words_is_taken_from_the_uncut_album() {
    let mut rows = reissued(|row| row.album_words = Wording::Clean);
    let track = phuket_sunrise();
    // Even there a cut song can lack the mark.
    assert_eq!(
        picked(&track, &rows, "FR", &typed()),
        Err(NoClip::NoSuchSong)
    );
    let mut uncut = rows[0].clone();
    (uncut.id, uncut.release, uncut.album_words) = (1, 1, Wording::Explicit);
    uncut.duration_ms = Some(226_000);
    rows.push(uncut);
    assert_eq!(picked(&track, &rows, "FR", &typed()), Ok(1));
    rows[1].words = Wording::Explicit;
    assert_eq!(picked(&track, &rows, "FR", &typed()), Err(NoClip::Several));
}

#[test]
fn the_edition_that_is_shown_comes_first() {
    let mut rows = reissued(|row| (row.id, row.release) = (1, 1));
    rows.extend(answer!("phuket_sunrise_fr"));
    let track = TrackOccurrence {
        duration_ms: Some(224_000),
        ..phuket_sunrise()
    };
    rows[0].duration_ms = track.duration_ms;
    assert_eq!(picked(&track, &rows, "FR", &typed()), Ok(1553119901));
    rows[1].address = None;
    assert_eq!(picked(&track, &rows, "FR", &typed()), Ok(1));
}

#[test]
fn only_another_edition_is_named() {
    let track = phuket_sunrise();
    let shown = answer!("phuket_sunrise_fr");
    let deluxe = reissued(|_| {});
    // The name stays as the service writes it.
    let short = reissued(|row| row.album = "Catching Z's - EP".to_string());
    for lookup in [typed(), barcode()] {
        assert_eq!(told(&track, &shown, &lookup), None);
        let name = "Catching Z’s (Deluxe Edition)";
        assert_eq!(told(&track, &deluxe, &lookup), Some(name));
        assert_eq!(told(&track, &short, &lookup), Some("Catching Z's - EP"));
    }
}

#[test]
fn of_two_shown_pressings_one_is_taken_before_a_nearer_edition() {
    let mut rows = reissued(|row| (row.id, row.release) = (1, 1));
    let track = TrackOccurrence {
        duration_ms: Some(224_000),
        ..phuket_sunrise()
    };
    rows[0].duration_ms = track.duration_ms;
    for id in [2, 3] {
        let mut pressing = answer!("phuket_sunrise_fr").remove(0);
        (pressing.id, pressing.release) = (id, id);
        rows.push(pressing);
    }
    assert_eq!(picked(&track, &rows, "FR", &typed()), Ok(2));
    assert_eq!(told(&track, &rows, &typed()), None);
    rows[1].address = None;
    rows[2].address = None;
    let name = "Catching Z’s (Deluxe Edition)";
    assert_eq!(told(&track, &rows, &typed()), Some(name));
}

/// A row of the store with the facts of `track`, on another edition.
fn sold(track: &TrackOccurrence, title: &str, album: &str, year: &str) -> Vec<ClipRow> {
    let mut row = answer!("phuket_sunrise_fr").remove(0);
    row.artist = track.credits[0].name.clone();
    (row.title, row.album) = (title.to_string(), album.to_string());
    row.year = Some(year.to_string());
    row.duration_ms = track.duration_ms.map(|ms| ms + 500);
    (row.disc, row.position, row.track_count) = (1, 2, 30);
    vec![row]
}

#[test]
fn a_concert_is_not_an_older_one_with_the_same_songs() {
    let title = "Do You Need the Service?";
    let live = |date: &str, note: Option<&str>| TrackOccurrence {
        variant: TrackVariantKind::Live,
        release_types: vec!["Album".to_string(), "Live".to_string()],
        date: Some(date.to_string()),
        recording_note: note.map(str::to_string),
        ..track(
            "Gary Numan",
            title,
            "Replicas Live",
            [1, 1, 11, 12],
            218_000,
        )
    };
    let found = |track: &TrackOccurrence, year: &str| {
        let rows = sold(
            track,
            &format!("{title} (Live)"),
            "Replicas Live (Live)",
            year,
        );
        picked(track, &rows, "FR", &typed()).is_ok()
    };
    assert!(!found(&live("2016-05", None), "1998"));
    assert!(found(&live("2016-05", None), "2016"));
    assert!(found(&live("2016-05", None), "2015"));
    // A later pressing of the concert has the song in its place.
    let pressing = TrackOccurrence {
        position: 2,
        ..live("2016-05", None)
    };
    assert!(found(&pressing, "1998"));
    let noted = live("2016-05", Some("live, 2008-03-08: Manchester, UK"));
    assert!(!found(&noted, "1998"));
    assert!(found(&noted, "2008"));
    let named = TrackOccurrence {
        release_title: "Replicas Live 2008".to_string(),
        ..live("2016-05", None)
    };
    let rows = |year| {
        sold(
            &named,
            &format!("{title} (Live)"),
            "Replicas Live 2008",
            year,
        )
    };
    assert!(picked(&named, &rows("2008"), "FR", &typed()).is_ok());
    assert!(picked(&named, &rows("1998"), "FR", &typed()).is_err());
}

#[test]
fn an_album_in_mono_and_stereo_tells_neither_of_a_song() {
    let ours = |title: &str, note: Option<&str>, edition: Option<&str>| TrackOccurrence {
        date: Some("2001".to_string()),
        recording_note: note.map(str::to_string),
        edition: edition.map(str::to_string),
        ..track(
            "The Beach Boys",
            title,
            "Pet Sounds",
            [1, 1, 3, 27],
            150_106,
        )
    };
    let found = |track: &TrackOccurrence, title: &str| {
        let album = "Pet Sounds (Mono & Stereo) [2001 Remaster]";
        picked(track, &sold(track, title, album, "1966"), "FR", &typed()).is_ok()
    };
    let (stereo, mono) = ("That's Not Me", "That's Not Me (Mono)");
    let both = Some("Remastered, Stereo, Mono");
    let noted = ours("That’s Not Me", Some("mono"), both);
    assert!(!found(&noted, stereo));
    assert!(found(&noted, mono));
    assert!(!found(&ours("That’s Not Me", None, both), mono));
    assert!(found(&ours("That’s Not Me (mono)", None, both), mono));
    assert!(found(&ours("That’s Not Me (stereo)", None, both), stereo));
    assert!(!found(&ours("That’s Not Me", None, Some("mono")), stereo));
}

#[test]
fn a_version_named_by_the_recording_alone_is_not_the_song_of_the_album() {
    let named = |recording: &str| TrackOccurrence {
        date: Some("2015-12-04".to_string()),
        edition: Some("deluxe edition".to_string()),
        recording_title: recording.to_string(),
        ..track("Fleetwood Mac", "Storms", "Tusk", [3, 5, 7, 20], 331_600)
    };
    let found = |recording: &str| {
        let track = named(recording);
        let rows = sold(&track, "Storms", "Tusk (Remastered)", "1979");
        picked(&track, &rows, "FR", &typed()).is_ok()
    };
    assert!(!found("Storms (6/2/79 version)"));
    assert!(!found("Storms (alternate take)"));
    assert!(found("Storms"));
    assert!(found("Storms (2015 remaster)"));
    assert!(found("Storms (single edit)"));
    let told = TrackOccurrence {
        title: "Storms (demo)".to_string(),
        variant: TrackVariantKind::Demo,
        ..named("Storms (sketch)")
    };
    let rows = sold(&told, "Storms (Demo)", "Tusk (Remastered)", "1979");
    assert!(picked(&told, &rows, "FR", &typed()).is_ok());
}

#[test]
fn the_film_of_an_album_is_not_an_edition_of_it() {
    let bell_boy = |types: &[&str]| TrackOccurrence {
        date: Some("2012-08-14".to_string()),
        release_types: types.iter().map(|kind| kind.to_string()).collect(),
        ..track(
            "The Who",
            "Bell Boy",
            "Quadrophenia",
            [2, 2, 1, 15],
            296_440,
        )
    };
    let found = |track: &TrackOccurrence, album: &str| {
        picked(
            track,
            &sold(track, "Bell Boy", album, "1979"),
            "FR",
            &typed(),
        )
        .is_ok()
    };
    let (album, film) = (bell_boy(&["Album"]), bell_boy(&["Album", "Soundtrack"]));
    assert!(found(&album, "Quadrophenia (Deluxe Edition)"));
    for name in [
        "Quadrophenia (Original Motion Picture Soundtrack)",
        "Quadrophenia (Music from the Motion Picture)",
    ] {
        assert!(!found(&album, name), "{name}");
        assert!(found(&film, name), "{name}");
    }
    assert!(found(&film, "Quadrophenia"));
}

#[test]
fn the_name_of_an_album_is_one_clean_line() {
    let named = |name: &str| {
        let body = serde_json::json!({"results": [{"kind": "song", "trackId": 1, "artistName": "A",
            "trackName": "T", "collectionName": name, "collectionId": 1, "discNumber": 1,
            "discCount": 1, "trackNumber": 1, "trackCount": 1, "country": "FRA"}]});
        parse(body.to_string().as_bytes()).unwrap().remove(0).album
    };
    assert_eq!(
        named(" Catching\n\u{0}Z's \u{202e}(Deluxe)\u{2069}  "),
        "Catching Z's (Deluxe)"
    );
    // Joins the letters of some scripts.
    let joined = "\u{0645}\u{06cc}\u{200c}\u{062e}\u{0648}\u{0627}\u{0647}\u{0645}";
    assert_eq!(named(joined), joined);
}

#[test]
fn an_edition_behind_the_same_barcode_is_told_by_its_tracks() {
    let rows = answer!("riptide_barcode_us");
    let track = track(
        "Robert Palmer",
        "Addicted To Love",
        "Riptide",
        [1, 1, 3, 9],
        363_000,
    );
    assert_eq!(picked(&track, &rows, "US", &barcode()), Ok(1440651176));
    assert_eq!(
        why(&track, &rows, 1646562078, &barcode()),
        Some(Conflict::Place)
    );
    let deluxe = TrackOccurrence {
        track_count: 17,
        duration_ms: Some(350_000),
        ..track
    };
    assert_eq!(picked(&deluxe, &rows, "US", &barcode()), Ok(1646562078));
}

#[test]
fn explicit_and_clean_are_never_exchanged() {
    let rows = answer!("damn_us");
    let clean = TrackOccurrence {
        is_explicit: Some(false),
        ..humble()
    };
    let explicit = TrackOccurrence {
        is_explicit: Some(true),
        ..humble()
    };
    assert_eq!(picked(&clean, &rows, "US", &typed()), Ok(1440882165));
    assert_eq!(
        picked(&explicit, &rows, "US", &typed()),
        Err(NoClip::NoSuchSong)
    );
    assert_eq!(
        picked(&explicit, &rows, "US", &barcode()),
        Err(NoClip::NoSuchSong)
    );
    // Only the clean one was found, and nothing says that it is meant.
    assert_eq!(
        picked(&humble(), &rows, "US", &typed()),
        Err(NoClip::NoSuchSong)
    );
    assert_eq!(picked(&humble(), &rows, "US", &barcode()), Ok(1440882165));

    // A song without a bad word on an explicit album.
    let love = |is_explicit| TrackOccurrence {
        credits: credit(&[("Kendrick Lamar", " feat. "), ("Zacari", "")]),
        title: "LOVE.".to_string(),
        recording_title: "LOVE.".to_string(),
        position: 10,
        duration_ms: Some(213_400),
        is_explicit,
        ..humble()
    };
    assert_eq!(
        picked(&love(Some(true)), &rows, "US", &typed()),
        Ok(1440881708)
    );
    assert_eq!(
        picked(&love(Some(false)), &rows, "US", &typed()),
        Ok(1440882172)
    );
    assert_eq!(
        picked(&love(None), &rows, "US", &typed()),
        Err(NoClip::Several)
    );
}

#[test]
fn a_name_in_another_script_needs_the_barcode() {
    let (home, abroad) = (answer!("first_love_jp"), answer!("first_love_us"));
    let song = first_love("First Love", 4, 257_000);
    assert_eq!(picked(&song, &home, "JP", &typed()), Ok(1440763358));
    assert_eq!(picked(&song, &abroad, "US", &barcode()), Ok(1440763358));
    assert_eq!(
        why(&song, &abroad, 1440763358, &typed()),
        Some(Conflict::Artist)
    );
    let unmeasured = TrackOccurrence {
        duration_ms: None,
        ..song
    };
    assert_eq!(
        why(&unmeasured, &abroad, 1440763358, &barcode()),
        Some(Conflict::Artist)
    );

    let song = first_love("甘いワナ ～Paint It, Black", 5, 302_000);
    assert_eq!(picked(&song, &home, "JP", &typed()), Ok(1440763359));
    let named_abroad = TrackOccurrence {
        credits: credit(&[("Hikaru Utada", "")]),
        ..song.clone()
    };
    assert_eq!(
        picked(&named_abroad, &abroad, "US", &barcode()),
        Ok(1440763359)
    );
    // Neither name can be read.
    assert_eq!(
        why(&song, &abroad, 1440763359, &barcode()),
        Some(Conflict::Artist)
    );
}

#[test]
fn another_artist_is_refused_whatever_else_agrees() {
    let rows = answer!("phuket_sunrise_fr");
    for artist in [
        "Zeds",
        "Dead",
        "Zeds Dead Orchestra",
        "Подмосковье 5 Zeds",
        "",
    ] {
        let track = TrackOccurrence {
            credits: credit(&[(artist, "")]),
            ..phuket_sunrise()
        };
        for lookup in [typed(), barcode()] {
            assert_eq!(
                why(&track, &rows, 1553119901, &lookup),
                Some(Conflict::Artist),
                "{artist}"
            );
        }
    }
}

#[test]
fn one_fact_that_differs_is_enough() {
    let rows = answer!("phuket_sunrise_fr");
    let id = 1553119901;
    let good = phuket_sunrise;
    let moved = TrackOccurrence {
        position: 5,
        ..good()
    };
    let longer = TrackOccurrence {
        duration_ms: Some(228_419),
        ..good()
    };
    let part = TrackOccurrence {
        title: "phuket sunrise (part 2)".into(),
        ..good()
    };
    let part = TrackOccurrence {
        recording_title: part.title.clone(),
        ..part
    };
    for lookup in [typed(), barcode()] {
        assert_eq!(why(&good(), &rows, id, &lookup), None);
        assert_eq!(why(&moved, &rows, id, &lookup), Some(Conflict::Place));
        assert_eq!(why(&longer, &rows, id, &lookup), Some(Conflict::Length));
        assert_eq!(why(&part, &rows, id, &lookup), Some(Conflict::Title));
    }
    let older = TrackOccurrence {
        date: Some("2020".into()),
        ..good()
    };
    let reissued = TrackOccurrence {
        date: Some("2022".into()),
        ..good()
    };
    assert_eq!(why(&reissued, &rows, id, &typed()), None);
    let deluxe = TrackOccurrence {
        edition: Some("deluxe edition".into()),
        ..good()
    };
    let unmeasured = TrackOccurrence {
        duration_ms: None,
        ..good()
    };
    for (track, reason) in [
        (older, Conflict::Date),
        (deluxe, Conflict::Album),
        (unmeasured, Conflict::Length),
    ] {
        assert_eq!(why(&track, &rows, id, &typed()), Some(reason));
        assert_eq!(why(&track, &rows, id, &barcode()), None);
    }
}

#[test]
fn a_song_recorded_again_is_not_the_first_one() {
    let rows = answer!("wildest_dreams_us");
    let dreams =
        |title: &str, album: &str, place, ms| track("Taylor Swift", title, album, place, ms);
    let again = "Wildest Dreams (Taylor’s version)";
    let single = dreams("Wildest Dreams", "Wildest Dreams", [1, 1, 1, 1], 220_440);
    let single_again = dreams(again, again, [1, 1, 1, 1], 220_426);
    let album = dreams("Wildest Dreams", "1989", [1, 1, 9, 13], 220_440);
    let album_again = dreams(again, "1989 (Taylor’s version)", [1, 1, 9, 13], 220_426);
    for lookup in [typed(), barcode()] {
        assert_eq!(picked(&single_again, &rows, "US", &lookup), Ok(1586258772));
        assert_eq!(picked(&album, &rows, "US", &lookup), Ok(1440936036));
        for (track, id) in [(&single, 1586258772), (&album_again, 1440936036)] {
            assert_eq!(why(track, &rows, id, &lookup), Some(Conflict::Title));
        }
    }
}

#[test]
fn what_the_catalog_notes_of_a_recording_counts_without_a_barcode() {
    let rows = answer!("wildest_dreams_us");
    let noted = |note: &str| TrackOccurrence {
        recording_note: Some(note.to_string()),
        is_explicit: (note == "clean").then_some(false),
        ..track(
            "Taylor Swift",
            "Wildest Dreams",
            "1989",
            [1, 1, 9, 13],
            220_440,
        )
    };
    for (note, reason) in [
        ("re-recording", Some(Conflict::Version)),
        ("Spanish version", Some(Conflict::Version)),
        ("alternate mix", Some(Conflict::Version)),
        ("album version", None),
        ("Dolby Atmos mix", None),
        ("clean", None),
    ] {
        assert_eq!(
            why(&noted(note), &rows, 1440936036, &typed()),
            reason,
            "{note}"
        );
        assert_eq!(why(&noted(note), &rows, 1440936036, &barcode()), None);
    }

    let mut long = rows.clone();
    long[0].title = "Wildest Dreams (Album Version)".to_string();
    assert_eq!(
        why(&noted("album version"), &long, 1440936036, &typed()),
        None
    );
    assert_eq!(
        why(&noted("radio edit"), &long, 1440936036, &typed()),
        Some(Conflict::Version)
    );
}

#[test]
fn a_version_named_in_one_title_alone_is_another_song() {
    let mut rows = answer!("phuket_sunrise_fr");
    let id = rows[0].id;
    let named = |title: &str| TrackOccurrence {
        title: title.to_string(),
        ..phuket_sunrise()
    };
    for version in ["instrumental", "acoustic", "clean", "extended"] {
        let track = named(&format!("phuket sunrise ({version})"));
        for lookup in [typed(), barcode()] {
            assert_eq!(
                why(&track, &rows, id, &lookup),
                Some(Conflict::Title),
                "{version}"
            );
        }
    }
    // The recording behind it is often called by the song alone.
    let french = named("phuket sunrise (French version)");
    assert_eq!(why(&french, &rows, id, &typed()), Some(Conflict::Title));

    let session = named("phuket sunrise (Deadbeats Studio sessions)");
    let mut there = rows.clone();
    there[0].title = "phuket sunrise (Deadbeats Session)".to_string();
    assert_eq!(why(&session, &there, id, &typed()), None);

    let remastered = named("phuket sunrise (remastered)");
    assert_eq!(why(&remastered, &rows, id, &barcode()), None);
    rows[0].title = "phuket sunrise (Mono)".to_string();
    let stereo = TrackOccurrence {
        recording_title: "phuket sunrise (stereo)".to_string(),
        ..named("phuket sunrise (stereo)")
    };
    assert_eq!(why(&stereo, &rows, id, &barcode()), Some(Conflict::Title));
}

#[test]
fn a_composer_alone_does_not_tell_who_plays() {
    let mut rows = answer!("phuket_sunrise_fr");
    rows[0].artist = "Ludwig van Beethoven".to_string();
    let track = TrackOccurrence {
        credits: credit(&[("Ludwig van Beethoven", "")]),
        release_credits: credit(&[
            ("Ludwig van Beethoven", "; "),
            ("Wiener Philharmoniker", ", "),
            ("Carlos Kleiber", ""),
        ]),
        ..phuket_sunrise()
    };
    let id = rows[0].id;
    assert_eq!(why(&track, &rows, id, &typed()), Some(Conflict::Artist));
    assert_eq!(why(&track, &rows, id, &barcode()), None);
    rows[0].album_artist = Some("Carlos Kleiber & Wiener Philharmoniker".to_string());
    let named = TrackOccurrence {
        release_credits: track.release_credits[1..].to_vec(),
        ..track
    };
    assert_eq!(why(&named, &rows, id, &typed()), None);
}

#[test]
fn a_letter_of_a_name_does_not_join_two_names() {
    let mut rows = answer!("phuket_sunrise_fr");
    let id = rows[0].id;
    let by = |artist: &str| TrackOccurrence {
        credits: credit(&[(artist, "")]),
        release_credits: credit(&[(artist, "")]),
        ..phuket_sunrise()
    };
    for (whole, part) in [("X Japan", "Japan"), ("Malcolm X", "Malcolm")] {
        rows[0].artist = whole.to_string();
        for lookup in [typed(), barcode()] {
            assert_eq!(why(&by(whole), &rows, id, &lookup), None, "{whole}");
            assert_eq!(
                why(&by(part), &rows, id, &lookup),
                Some(Conflict::Artist),
                "{part}"
            );
        }
    }
    rows[0].artist = "Lil Nas X & Zeds x Dead".to_string();
    let three = TrackOccurrence {
        credits: credit(&[("Lil Nas X", " & "), ("Zeds", " x "), ("Dead", "")]),
        release_credits: credit(&[("Lil Nas X", "")]),
        ..phuket_sunrise()
    };
    assert_eq!(why(&three, &rows, id, &typed()), None);
}

#[test]
fn rows_of_one_release_need_one_request() {
    let upc = ClipLookup::Barcode("00044003238480".to_string());
    let words = |words: &str| ClipLookup::Words(words.to_string());
    let track = phuket_sunrise();
    let other = TrackOccurrence {
        title: "Other".to_string(),
        ..track.clone()
    };
    let whole = [track.clone(), other.clone()];
    assert_eq!(
        lookups(&whole, None),
        [upc.clone(), words("Zeds Dead Catching Z’s")]
    );
    assert_eq!(
        lookups(&whole[..1], None),
        [upc.clone(), words("Zeds Dead phuket sunrise")]
    );
    // The rest of the page needs those words too.
    assert_eq!(lookups(&whole[..1], Some("phuket")), [words("phuket"), upc]);
    let unmarked = TrackOccurrence {
        barcode: Some("none".to_string()),
        ..track.clone()
    };
    assert_eq!(
        lookups(&[unmarked], None),
        [words("Zeds Dead phuket sunrise")]
    );

    let elsewhere = TrackOccurrence {
        release_mbid: "another".to_string(),
        ..other
    };
    let mixed = [track, elsewhere];
    assert_eq!(
        lookups(&mixed, Some("  zeds   dead ")),
        [words("zeds dead")]
    );
    assert_eq!(lookups(&mixed, None), [words("Zeds Dead")]);
    let stranger = TrackOccurrence {
        credits: credit(&[("Else", "")]),
        ..mixed[1].clone()
    };
    assert_eq!(lookups(&[mixed[0].clone(), stranger], None), []);
    assert_eq!(lookups(&[], Some("zeds dead")), []);
}

const ROW: &str = r#"{"results": [{"kind": "song", "trackId": 1, "artistName": "A",
    "trackName": "T", "collectionName": "C", "collectionId": 1, "discNumber": 1, "discCount": 1, "trackNumber": 1,
    "trackCount": 1, "country": "FRA", "previewUrl": "ADDRESS"}]}"#;

async fn asked(
    status: u16,
    body: String,
    lookup: ClipLookup,
) -> (Result<Vec<ClipRow>, ClipError>, String) {
    let (url, seen) = serve(vec![Reply { status, body }]);
    let found = Itunes::at(&url).unwrap().find(&lookup, region("FR")).await;
    let target = seen.lock().unwrap()[0].target.clone();
    (found, target)
}

#[tokio::test]
async fn a_barcode_keeps_its_zeroes_on_the_way_to_apple() {
    let (_, target) = asked(200, ROW.to_string(), barcode()).await;
    assert!(
        target.starts_with("/lookup?upc=044003238480&country=FR"),
        "{target}"
    );
    let (_, target) = asked(200, ROW.to_string(), ClipLookup::Words("a & b".into())).await;
    assert!(
        target.starts_with("/search?term=a+%26+b&country=FR"),
        "{target}"
    );
}

#[tokio::test]
async fn only_an_address_of_apple_is_kept() {
    for (address, is_kept) in [
        ("https://audio-ssl.itunes.apple.com/x.m4a", true),
        ("https://is1.mzstatic.com/x.m4a", true),
        ("http://audio-ssl.itunes.apple.com/x.m4a", false),
        ("https://itunes.apple.com.example.org/x.m4a", false),
        ("https://eviltunes.apple.com/x.m4a", false),
        ("https://notmzstatic.com/x.m4a", false),
        ("https://user@example.org/.mzstatic.com", false),
        ("nonsense", false),
    ] {
        let (found, _) = asked(200, ROW.replace("ADDRESS", address), typed()).await;
        assert_eq!(found.unwrap()[0].address.is_some(), is_kept, "{address}");
    }
}

#[tokio::test]
async fn a_refusal_is_told_from_an_outage() {
    for (status, error) in [
        (403, ClipError::Refused),
        (429, ClipError::Refused),
        (400, ClipError::Unavailable),
        (503, ClipError::Unavailable),
    ] {
        assert_eq!(asked(status, "{}".to_string(), typed()).await.0, Err(error));
    }
    let page = asked(200, "<html>".to_string(), typed()).await;
    assert_eq!(page.0, Err(ClipError::Unavailable));
}

#[tokio::test]
async fn an_answer_without_end_is_given_up() {
    let padding = " ".repeat(5 * 1024 * 1024);
    let (found, _) = asked(200, format!("{ROW}{padding}"), typed()).await;
    assert_eq!(found, Err(ClipError::Unavailable));
}

#[tokio::test]
async fn a_redirect_is_not_followed() {
    let (elsewhere, seen_elsewhere) = serve(vec![Reply {
        status: 200,
        body: ROW.to_string(),
    }]);
    let moved = Reply {
        status: 302,
        body: String::new(),
    };
    let (url, _) = serve_with_headers(vec![(moved, vec![("Location", elsewhere)])]);
    let found = Itunes::at(&url).unwrap().find(&typed(), region("FR")).await;
    assert_eq!(found, Err(ClipError::Unavailable));
    assert_eq!(seen_elsewhere.lock().unwrap().len(), 0);
}
