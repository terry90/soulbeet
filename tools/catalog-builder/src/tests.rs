use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags};
use shared::search_norm::{search_text, TrackVariantKind};
use soulbeet::local_catalog::schema::{encode_mbid, RecordingFlags};
use tempfile::TempDir;

use super::*;

struct Snapshot {
    db: Connection,
    _folder: TempDir,
}

impl Snapshot {
    fn new(change: impl FnOnce(&mut Options)) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let mut options = fixture::options(&folder.path().join("catalog.sqlite"));
        change(&mut options);
        build(&options).unwrap();
        let file = format!("file:{}?immutable=1", options.out.display());
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI;
        Self {
            db: Connection::open_with_flags(file, flags).unwrap(),
            _folder: folder,
        }
    }

    /// Each row with a bar between its values and "-" for NULL.
    fn rows(&self, sql: &str) -> Vec<String> {
        let mut statement = self.db.prepare(sql).unwrap();
        let columns = statement.column_count();
        let rows = statement.query_map([], |row| {
            let values = (0..columns).map(|column| match row.get_ref(column).unwrap() {
                ValueRef::Null => "-".to_string(),
                ValueRef::Integer(number) => number.to_string(),
                other => other.as_str().unwrap().to_string(),
            });
            Ok(values.collect::<Vec<_>>().join("|"))
        });
        rows.unwrap().collect::<rusqlite::Result<_>>().unwrap()
    }

    fn number(&self, sql: &str) -> i64 {
        self.db.query_row(sql, [], |row| row.get(0)).unwrap()
    }

    /// The tracks of the `nth` release of the fixture as a reader walks to them.
    fn tracks(&self, nth: u32) -> Vec<String> {
        self.rows(&format!(
            "SELECT m.disc, t.position, ifnull(t.title, r.title) FROM edition e
               JOIN medium m ON m.id BETWEEN e.id AND e.id + e.tracks - 1
               JOIN track t ON t.id BETWEEN m.id AND m.id + m.tracks - 1
               JOIN recording r ON r.id = t.recording
             WHERE e.id = {} ORDER BY t.id",
            self.edition(nth)
        ))
    }

    fn edition(&self, nth: u32) -> i64 {
        self.number(&format!(
            "SELECT id FROM edition WHERE mbid = {}",
            mbid('c', nth)
        ))
    }

    /// Ids of the rows with these words, the best known first.
    fn found(&self, table: &str, words: &str) -> Vec<i64> {
        let words = search_text(words);
        let quoted: Vec<String> = words.split(' ').map(|w| format!("\"{w}\"")).collect();
        let sql = format!("SELECT rowid FROM {table} WHERE {table} MATCH ?1 ORDER BY rowid");
        let mut statement = self.db.prepare(&sql).unwrap();
        let rows = statement.query_map([quoted.join(" ")], |row| row.get(0));
        rows.unwrap().map(|id| id.unwrap()).collect()
    }

    fn recordings(&self, words: &str) -> Vec<String> {
        let ids = self.found("recording_fts", words).into_iter();
        ids.flat_map(|id| {
            self.rows(&format!(
                "SELECT r.title || '|' || ifnull(c.name, a.name) FROM recording r
                   JOIN credit c ON c.id = r.credit AND c.at = 0 LEFT JOIN artist a ON a.id = c.artist
                 WHERE r.id = {id}"
            ))
        })
        .collect()
    }
}

/// The MBIDs of the fixture say what they are of: a for artists, b for albums, c for editions,
/// d for recordings, e for tracks.
fn mbid(kind: char, nth: u32) -> String {
    let bytes = encode_mbid(&format!("{kind}0000000-0000-4000-8000-{nth:012}")).unwrap();
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("x'{hex}'")
}

fn snapshot() -> Snapshot {
    Snapshot::new(|_| {})
}

/// A copy of the fixture in `folder` with one of its files changed.
fn changed_export(folder: &Path, file: &str, change: impl FnOnce(String) -> String) -> PathBuf {
    let fixture = fixture::options(folder).export;
    let export = folder.join("export");
    fs::create_dir_all(export.join("mbdump")).unwrap();
    for name in ["", "mbdump"] {
        for entry in fs::read_dir(fixture.join(name)).unwrap() {
            let path = entry.unwrap().path();
            if path.is_file() {
                let to = export.join(name).join(path.file_name().unwrap());
                fs::copy(&path, to).unwrap();
            }
        }
    }
    let file = export.join(file);
    fs::write(&file, change(fs::read_to_string(&file).unwrap())).unwrap();
    export
}

/// The fixture with one of its files changed.
fn build_changed(
    file: &str,
    change: impl FnOnce(String) -> String,
) -> std::result::Result<(), String> {
    let folder = tempfile::tempdir().unwrap();
    let mut options = fixture::options(&folder.path().join("catalog.sqlite"));
    options.export = changed_export(folder.path(), file, change);
    let result = build(&options)
        .map(|_| ())
        .map_err(|error| error.to_string());
    assert_eq!(options.out.exists(), result.is_ok());
    let left = fs::read_dir(folder.path()).unwrap().count();
    assert_eq!(
        left,
        1 + usize::from(result.is_ok()),
        "a file of the build is left"
    );
    result
}

#[test]
fn a_two_disc_release_keeps_its_discs_and_positions() {
    let wanted = [
        "1|1|Stayin’ Alive",
        "1|2|More Than a Woman",
        "2|1|More Than a Woman",
        "2|2|Night Fever",
    ];
    assert_eq!(snapshot().tracks(1), wanted);
}

#[test]
fn a_track_finds_its_disc_and_edition_by_the_nearest_id_below() {
    let db = snapshot();
    let last = db.edition(1) + 3;
    let disc = format!("SELECT disc FROM medium WHERE id <= {last} ORDER BY id DESC LIMIT 1");
    assert_eq!(db.number(&disc), 2);
    let edition = format!("SELECT id FROM edition WHERE id <= {last} ORDER BY id DESC LIMIT 1");
    assert_eq!(db.number(&edition), db.edition(1));
}

#[test]
fn a_video_disc_leaves_a_gap_and_a_pregap_stays_before_the_first_track() {
    let db = snapshot();
    let wanted = ["1|1|One More Time", "3|1|Robot Rock (Soulwax remix)"];
    assert_eq!(db.tracks(6), wanted);
    let wanted = [
        "1|0|[untitled]",
        "1|1|丸の内サディスティック",
        "1|3|Soltera codiciada",
    ];
    assert_eq!(db.tracks(7), wanted);
}

#[test]
fn the_pressings_of_an_album_stay_apart_and_keep_their_barcodes_as_text() {
    let db = snapshot();
    let sql = "SELECT e.title, e.date, e.country, e.barcode, e.note, e.discs, e.tracks
                 FROM album a JOIN edition e ON e.album = a.id
                WHERE a.title = 'Nevermind' ORDER BY e.id";
    let wanted = [
        "-|19910924|US|0720642442524|-|1|2",
        "-|19910924|DE|720642442524|club edition|1|2",
        "Nevermind (Super Deluxe Edition)|20110900|XW|0602527779034|remastered|2|3",
    ];
    assert_eq!(db.rows(sql), wanted);
    let sql = "SELECT main_edition, last_edition, date FROM album WHERE title = 'Nevermind'";
    let wanted = format!("{}|{}|19910924", db.edition(2), db.edition(13));
    assert_eq!(db.rows(sql), [wanted]);
}

/// Which release of the fixture stands for Nevermind once a file of the export is changed.
fn main_edition_of_nevermind(file: &str, change: impl FnOnce(String) -> String) -> u32 {
    let export = tempfile::tempdir().unwrap();
    let db = Snapshot::new(|options| options.export = changed_export(export.path(), file, change));
    let main = db.number("SELECT main_edition FROM album WHERE title = 'Nevermind'");
    let home = db.number(&format!(
        "SELECT home FROM recording WHERE mbid = {}",
        mbid('d', 9)
    ));
    let tracks = db.number(&format!("SELECT tracks FROM edition WHERE id = {main}"));
    assert!(
        (main..main + tracks).contains(&home),
        "its song is shown elsewhere"
    );
    let nth = [2, 3, 13].into_iter().find(|nth| db.edition(*nth) == main);
    nth.unwrap()
}

#[test]
fn an_album_is_shown_by_its_usual_edition_and_not_by_an_odd_first_one() {
    let earlier_club_edition = main_edition_of_nevermind("mbdump/release_country", |text| {
        text.replacen("3\t81\t1991\t9", "3\t81\t1990\t12", 1)
    });
    assert_eq!(earlier_club_edition, 2);
    let first_lacks_a_track = main_edition_of_nevermind("mbdump/track", |text| {
        let is_kept = |line: &&str| !line.starts_with("5\t") && !line.starts_with("27\t");
        let kept = text.lines().filter(is_kept);
        kept.map(|line| format!("{line}\n")).collect()
    });
    assert_eq!(first_lacks_a_track, 3);
}

#[test]
fn a_track_says_only_what_it_has_of_its_own() {
    let sql = format!(
        "SELECT title, credit IS NULL, length FROM track WHERE id BETWEEN {0} AND {0} + 1",
        snapshot().edition(13)
    );
    let wanted = ["Smells Like Teen Spirit (remastered)|1|301000", "-|1|-"];
    assert_eq!(snapshot().rows(&sql), wanted);
}

#[test]
fn an_edition_is_dated_and_placed_by_where_it_came_out_first() {
    let sql = "SELECT a.title, e.date, e.country FROM edition e JOIN album a ON a.id = e.album
                WHERE a.title IN ('Discovery', 'Soltera codiciada', 'Musique Vol. 1: 1993–2005')
                ORDER BY a.title";
    let wanted = [
        "Discovery|20010307|JP",
        "Musique Vol. 1: 1993–2005|20060000|-",
        "Soltera codiciada|-|-",
    ];
    assert_eq!(snapshot().rows(sql), wanted);
}

#[test]
fn a_recording_on_several_releases_is_at_home_on_its_studio_album() {
    let db = snapshot();
    let recording = format!("SELECT id FROM recording WHERE mbid = {}", mbid('d', 1));
    let recording = db.number(&recording);
    let home = db.number(&format!(
        "SELECT home FROM recording WHERE id = {recording}"
    ));
    assert_eq!(home, db.edition(5));
    let others = db.rows(&format!(
        "SELECT track FROM appearance WHERE recording = {recording} ORDER BY track"
    ));
    let mut wanted = [db.edition(6), db.edition(11)].map(|id| id.to_string());
    wanted.sort_by_key(|id| id.parse::<i64>().unwrap());
    assert_eq!(others, wanted);
}

#[test]
fn a_recording_says_which_version_it_is_and_where_it_is() {
    let db = snapshot();
    let flags = |nth| {
        let sql = format!(
            "SELECT flags FROM recording WHERE mbid = {}",
            mbid('d', nth)
        );
        let flags = RecordingFlags::decode(db.number(&sql));
        (
            flags.variant,
            flags.is_on_several_editions,
            flags.is_on_official_edition,
        )
    };
    assert_eq!(flags(9), (TrackVariantKind::Studio, true, true));
    assert_eq!(flags(10), (TrackVariantKind::Live, false, true));
    assert_eq!(flags(19), (TrackVariantKind::Remix, false, true));
    assert_eq!(flags(14), (TrackVariantKind::Demo, false, false));
}

#[test]
fn a_standalone_recording_is_there_without_a_home() {
    let sql = "SELECT title FROM recording WHERE home IS NULL ORDER BY title";
    assert_eq!(snapshot().rows(sql), ["Opinion", "Side A\\B"]);
}

#[test]
fn videos_and_what_is_only_on_video_discs_stay_out() {
    let db = snapshot();
    let sql =
        "SELECT count(*) FROM recording WHERE title IN ('歌舞伎町の女王', 'Lithium', 'Aneurysm')";
    assert_eq!(db.number(sql), 0);
    let sql = "SELECT key, value FROM meta WHERE key LIKE '%.%' AND key NOT LIKE '%credit%'
                 AND key NOT LIKE '%word' ORDER BY key";
    let wanted = [
        "read.album|10",
        "read.artist|10",
        "read.edition|13",
        "read.medium|17",
        "read.recording|19",
        "read.track|27",
        "rows.album|9",
        "rows.artist|9",
        "rows.deezer|4",
        "rows.edition|11",
        "rows.isrc|6",
        "rows.medium|14",
        "rows.recording|16",
        "rows.redirect|6",
        "rows.track|22",
        "skipped.album.without_editions|1",
        "skipped.artist.without_music|1",
        "skipped.edition.without_songs|2",
        "skipped.medium.video|2",
        "skipped.medium.without_songs|1",
        "skipped.recording.only_on_video_discs|1",
        "skipped.recording.video|2",
        "skipped.track.on_video_disc|4",
        "skipped.track.video|1",
    ];
    assert_eq!(db.rows(sql), wanted);
}

#[test]
fn two_artists_share_an_isrc_and_a_recording_can_have_two_or_none() {
    let db = snapshot();
    let codes = |nth| {
        db.rows(&format!(
            "SELECT code FROM isrc JOIN recording r ON r.id = recording WHERE r.mbid = {}",
            mbid('d', nth)
        ))
    };
    assert_eq!(codes(4), ["NLF057790024"]);
    assert_eq!(codes(5), ["NLF057790024"]);
    assert_eq!(codes(9), ["USGF19942503", "USGF19942504"]);
    assert!(codes(11).is_empty());
}

#[test]
fn a_credit_keeps_its_names_as_credited_and_what_joins_them() {
    let sql =
        "SELECT at, a.name, c.name, join_phrase FROM credit c LEFT JOIN artist a ON a.id = artist
                WHERE c.id IN (SELECT credit FROM recording WHERE title = ?) ORDER BY at";
    let db = snapshot();
    let of = |title: &str| db.rows(&sql.replace('?', &format!("'{title}'")));
    assert_eq!(
        of("One More Time"),
        ["0|Daft Punk|-| feat. ", "1|Romanthony|-|-"]
    );
    assert_eq!(of("Side A\\B"), ["0|-|Nobody Known|-"]);
    let sql = "SELECT a.name, c.name FROM track t JOIN credit c ON c.id = t.credit
                 JOIN artist a ON a.id = c.artist";
    assert_eq!(db.rows(sql), ["椎名林檎|Sheena Ringo"]);
}

#[test]
fn an_old_mbid_leads_to_what_it_was_merged_into() {
    let db = snapshot();
    let sql = "SELECT count(*) FROM redirect r JOIN artist a ON r.kind = 1 AND a.id = r.id
                WHERE a.name = 'Daft Punk'";
    assert_eq!(db.number(sql), 1);
    let id = |kind, letter, nth| {
        let mbid = mbid(letter, nth);
        db.number(&format!(
            "SELECT id FROM redirect WHERE kind = {kind} AND mbid = {mbid}"
        ))
    };
    assert_eq!(id(3, 'c', 102), db.edition(2));
    assert_eq!(id(5, 'e', 106), db.edition(2) + 1);
    let wanted = format!("SELECT id FROM recording WHERE mbid = {}", mbid('d', 9));
    assert_eq!(id(4, 'd', 109), db.number(&wanted));
    let wanted = format!("SELECT id FROM album WHERE mbid = {}", mbid('b', 2));
    assert_eq!(id(2, 'b', 102), db.number(&wanted));
}

#[test]
fn a_deezer_number_leads_to_all_that_it_is_linked_to() {
    let db = snapshot();
    let sql = "SELECT r.title FROM deezer d JOIN recording r ON r.id = d.id
                WHERE d.kind = 4 AND number = 3135553 ORDER BY r.title";
    assert_eq!(db.rows(sql), ["One More Time", "Soltera codiciada"]);
    let sql = "SELECT id FROM deezer WHERE kind = 3 AND number = 302127";
    assert_eq!(db.number(sql), db.edition(5));
    let sql =
        "SELECT name FROM deezer d JOIN artist a ON a.id = d.id WHERE d.kind = 1 AND number = 27";
    assert_eq!(db.rows(sql), ["Daft Punk"]);
}

#[test]
fn a_song_is_found_by_title_artist_alias_album_and_version_in_any_script() {
    let db = snapshot();
    for (words, wanted) in [
        (
            "more than a woman tavares",
            vec!["More Than a Woman|Tavares"],
        ),
        (
            "more woman ビー・ジーズ",
            vec!["More Than a Woman|Bee Gees"],
        ),
        (
            "ONE MORE TIME romanthony discovery",
            vec!["One More Time|Daft Punk"],
        ),
        ("one time musique", vec!["One More Time|Daft Punk"]),
        ("come as you are live", vec!["Come as You Are|Nirvana"]),
        ("come unplugged", vec!["Come as You Are|Nirvana"]),
        ("丸の内", vec!["丸の内サディスティック|椎名林檎"]),
        (
            "shiina ringo sadistic",
            vec!["丸の内サディスティック|椎名林檎"],
        ),
        ("marunouchi", vec!["丸の内サディスティック|椎名林檎"]),
        (
            "teen spirit remastered",
            vec!["Smells Like Teen Spirit|Nirvana"],
        ),
        ("trio codicia", vec!["Soltera codiciada|Trío Codicia"]),
        ("lithium", vec![]),
    ] {
        assert_eq!(db.recordings(words), wanted, "{words:?}");
    }
    assert_eq!(db.recordings("come as you are").len(), 2);
}

#[test]
fn albums_and_artists_are_found_by_their_other_names() {
    let db = snapshot();
    let albums = |words| db.found("album_fts", words).len();
    assert_eq!(albums("muzai moratorium"), 1);
    assert_eq!(albums("nevermind super deluxe"), 1);
    assert_eq!(albums("nirvana"), 3);
    let artists = |words| db.found("artist_fts", words).len();
    assert_eq!(artists("sheena ringo"), 1);
    assert_eq!(artists("椎名"), 1);
    assert_eq!(artists("nirvana"), 2);
    assert_eq!(artists("uncredited writer"), 0);
}

#[test]
fn an_unfinished_word_is_found_by_its_start() {
    let db = snapshot();
    let sql = "SELECT count(*) FROM recording_fts WHERE recording_fts MATCH '\"aerod\"*'";
    assert_eq!(db.number(sql), 1);
}

#[test]
fn an_artist_is_found_by_any_name_exactly() {
    let db = snapshot();
    let of = |name: &str| {
        db.rows(&format!(
            "SELECT a.name, a.note FROM artist_name n JOIN artist a ON a.id = n.artist
              WHERE key = '{}' ORDER BY artist",
            search_text(name)
        ))
    };
    let namesakes = [
        "Nirvana|1980s–1990s US grunge band",
        "Nirvana|60s band from the UK",
    ];
    assert_eq!(of("NIRVANA"), namesakes);
    for name in ["椎名林檎", "Sheena Ringo", "Shiina, Ringo"] {
        assert_eq!(of(name), ["椎名林檎|-"], "{name}");
    }
    assert!(of("Nirv").is_empty());
}

#[test]
fn an_artist_lists_his_albums_and_songs_with_the_best_known_first() {
    let db = snapshot();
    let list = |table: &str, artist: &str| {
        db.rows(&format!(
            "SELECT x.title FROM artist_{table} l JOIN {table} x ON x.id = l.{table}
              WHERE l.artist = (SELECT min(artist) FROM artist_name WHERE key = '{artist}')
              ORDER BY l.{table}"
        ))
    };
    assert_eq!(
        list("album", "nirvana"),
        ["Nevermind", "MTV Unplugged in New York"]
    );
    let songs = list("recording", "nirvana");
    assert_eq!(songs.len(), 4);
    assert_eq!(songs[0], "Come as You Are");
    assert_eq!(list("album", "romanthony"), ["One More Time"]);
}

#[test]
fn words_for_spelling_come_with_the_number_of_songs_that_have_them() {
    let db = snapshot();
    let weight = |word: &str| db.rows(&format!("SELECT weight FROM word WHERE term = '{word}'"));
    assert_eq!(weight("nirvana"), ["5"]);
    assert_eq!(weight("woman"), ["2"]);
    assert!(weight("a").is_empty());
    let odd = "SELECT term FROM word WHERE term GLOB '*[0-9]*' OR unicode(term) > 0x3000";
    assert!(db.rows(odd).is_empty());
}

#[test]
fn numbers_of_formats_types_and_statuses_have_names() {
    let db = snapshot();
    let sql =
        "SELECT DISTINCT name FROM medium JOIN code ON of = 5 AND code.id = format ORDER BY name";
    assert_eq!(db.rows(sql), ["12\" Vinyl", "CD", "Digital Media"]);
    let sql = "SELECT c.name FROM album a JOIN code c ON of = 3 AND kinds & (1 << (c.id - 1))
                WHERE a.title = 'Saturday Night Fever' ORDER BY c.id";
    assert_eq!(db.rows(sql), ["Compilation", "Soundtrack"]);
}

#[test]
fn an_mbid_is_looked_up_through_its_index() {
    let db = snapshot();
    for table in ["artist", "album", "edition"] {
        let plan = db.rows(&format!(
            "EXPLAIN QUERY PLAN SELECT id FROM {table}
              WHERE substr(mbid, 1, 5) = substr({0}, 1, 5) AND mbid = {0}",
            mbid('a', 2)
        ));
        assert!(plan[0].contains(&format!("{table}_by_mbid")), "{plan:?}");
    }
}

#[test]
fn listener_counts_come_before_everything_that_editors_entered() {
    let best = "SELECT title FROM recording ORDER BY id LIMIT 2";
    let with = Snapshot::new(|options| options.listeners = Some(fixture::listeners()));
    assert_eq!(with.rows(best), ["Come as You Are", "Aerodynamic"]);
    assert_eq!(
        with.number("SELECT value FROM meta WHERE key = 'listeners'"),
        6
    );
    let sql = "SELECT note FROM artist WHERE name = 'Nirvana' ORDER BY id LIMIT 1";
    assert_eq!(with.rows(sql), ["60s band from the UK"]);
    assert_eq!(snapshot().rows(sql), ["1980s–1990s US grunge band"]);
}

#[test]
fn a_build_goes_on_without_listener_counts_it_cannot_read() {
    let folder = tempfile::tempdir().unwrap();
    let out = folder.path().join("catalog.sqlite");
    let plain = folder.path().join("plain.sqlite");
    fixture::build_snapshot(&plain).unwrap();
    let damaged = folder.path().join("damaged.tsv");
    let good = fs::read_to_string(fixture::listeners()).unwrap();
    fs::write(&damaged, format!("{good}nonsense\n")).unwrap();
    for (file, problem) in [
        (folder.path().join("nowhere"), "No such file"),
        (damaged, "line 7 is malformed"),
    ] {
        let mut options = fixture::options(&out);
        options.listeners = Some(file);
        let built = build(&options).unwrap();
        assert!(built.listeners_problem.unwrap().contains(problem));
        assert!(fs::read(&out).unwrap() == fs::read(&plain).unwrap());
    }
}

#[test]
fn the_same_export_gives_the_same_bytes() {
    let folder = tempfile::tempdir().unwrap();
    let files = ["one", "two"].map(|name| {
        let mut options = fixture::options(&folder.path().join(name));
        options.listeners = Some(fixture::listeners());
        build(&options).unwrap();
        fs::read(&options.out).unwrap()
    });
    assert!(files[0] == files[1]);
}

#[test]
fn a_build_replaces_the_snapshot_before_it() {
    let folder = tempfile::tempdir().unwrap();
    let out = folder.path().join("catalog.sqlite");
    fs::write(&out, "old").unwrap();
    fixture::build_snapshot(&out).unwrap();
    assert!(fs::read(&out).unwrap().starts_with(b"SQLite format 3"));
}

#[test]
fn an_export_that_does_not_hold_together_builds_nothing() {
    for (file, from, to, problem) in [
        (
            "SCHEMA_SEQUENCE",
            "31",
            "32",
            "its schema is 32, this builder knows 31",
        ),
        (
            "mbdump/track",
            "\t9\t",
            "\t999\t",
            "it refers to 999, which is not there",
        ),
        (
            "mbdump/release_status",
            "Official",
            "Approved",
            "\"Official\"",
        ),
        ("mbdump/recording", "\tf\n", "\n", "8 columns in place of 9"),
    ] {
        let error = build_changed(file, |text| text.replacen(from, to, 1)).unwrap_err();
        assert!(error.contains(problem), "{error}");
    }
    assert_eq!(build_changed("TIMESTAMP", |text| text), Ok(()));
}

/// The additions of the later export, and a full catalog of it.
fn additions() -> (Snapshot, Snapshot) {
    let folder = tempfile::tempdir().unwrap();
    let export = folder.path().join("later");
    fixture::later_export(&export).unwrap();
    let additions = Snapshot::new(|options| {
        *options = fixture::additions_options(&export, &options.out);
    });
    (additions, Snapshot::new(|options| options.export = export))
}

#[test]
fn additions_hold_the_new_albums_and_what_is_on_them_and_nothing_else() {
    let (db, _) = additions();
    let titles = |table| db.rows(&format!("SELECT title FROM {table} ORDER BY title"));
    let albums = [
        "Disco Forever",
        "Harbour Lights",
        "Lost Reels",
        "Night Ferry",
    ];
    assert_eq!(titles("album"), albums);
    let songs = [
        "Come as You Are",
        "Come as You Are (Marlow Quint remix)",
        "Drain You",
        "Harbour Lights",
        "More Than a Woman",
        "More Than a Woman",
        "Night Ferry",
        "Night Ferry (demo)",
        "Smells Like Teen Spirit",
        "Stayin’ Alive",
    ];
    assert_eq!(titles("recording"), songs);
    let artists = db.rows("SELECT name, note FROM artist ORDER BY mbid");
    let wanted = [
        "Various Artists|add compilations to this artist",
        "Bee Gees|-",
        "Nirvana|1980s–1990s US grunge band",
        "Marlow Quint|-",
        "Tavares|Portuguese singer",
    ];
    assert_eq!(db.rows("SELECT count(*) FROM edition"), ["5"]);
    let sorted = |mut rows: Vec<String>| {
        rows.sort();
        rows
    };
    assert_eq!(sorted(artists), sorted(wanted.map(str::to_string).to_vec()));
    // An older song is shown on the new album, the only one that is here.
    let elsewhere = "SELECT count(*) FROM recording r LEFT JOIN track t ON t.id = r.home
                      WHERE t.recording IS NOT r.id";
    assert_eq!(db.number(elsewhere), 0);
    assert_eq!(db.tracks(16).len(), 4);
}

#[test]
fn a_row_of_the_additions_has_the_place_that_it_has_among_everything() {
    let (additions, full) = additions();
    for table in ["artist", "album", "recording"] {
        let sql = format!("SELECT id, hex(mbid) FROM {table} ORDER BY id");
        let all = full.rows(&sql);
        let here = additions.rows(&sql);
        assert!(here.iter().all(|row| all.contains(row)), "{table}");
        assert!(here.len() < all.len(), "{table}");
    }
    let sql = "SELECT id, album, discs, tracks FROM edition ORDER BY id";
    let mut next = 1;
    for row in additions.rows(sql) {
        let row: Vec<i64> = row.split('|').map(|n| n.parse().unwrap()).collect();
        assert_eq!(row[0], next);
        next += row[3];
    }
}

#[test]
fn additions_name_the_full_catalog_that_they_belong_to() {
    let (additions, full) = additions();
    let sql =
        "SELECT key, value FROM meta WHERE key IN ('kind', 'base', 'last_album', 'generation')
                ORDER BY key";
    let base = format!("base|{}", fixture::GENERATION);
    let generation = format!("generation|{}", fixture::ADDITIONS_GENERATION);
    assert_eq!(additions.rows(sql), [&base, &generation, "kind|additions"]);
    let last = "SELECT value FROM meta WHERE key = 'last_album'";
    assert_eq!(full.number(last), 15);
    assert_eq!(snapshot().number(last), i64::from(fixture::LAST_ALBUM));
}

#[test]
fn an_export_without_a_newer_album_makes_no_additions() {
    let folder = tempfile::tempdir().unwrap();
    let out = folder.path().join("additions.sqlite");
    let export = fixture::options(&out).export;
    let refused = build(&fixture::additions_options(&export, &out)).unwrap_err();
    assert!(refused.to_string().contains("no album after number 10"));
    assert!(!out.exists());
}

#[test]
fn the_manifest_of_a_full_catalog_says_what_is_new() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("manifest.json");
    let mut manifest = serde_json::json!({
        "format": 1, "schema": 1, "min_reader": 1, "generation": fixture::GENERATION,
        "source_date": "2026-12-30", "counts": {}, "file_bytes": 1, "file_sha256": "0".repeat(64),
        "parts": [{"name": "part", "bytes": 1, "sha256": "0".repeat(64), "offset": 0,
                   "raw_bytes": 1}],
    });
    fs::write(&file, manifest.to_string()).unwrap();
    let refused = Base::read(&file).unwrap_err().to_string();
    assert!(refused.contains("last_album"), "{refused}");
    manifest["last_album"] = 5_186_254.into();
    fs::write(&file, manifest.to_string()).unwrap();
    let base = Base::read(&file).unwrap();
    assert_eq!(base.last_album, 5_186_254);
    assert_eq!(base.generation.to_string(), fixture::GENERATION);
}

#[test]
fn two_tracks_in_one_place_fail_the_check() {
    let double = |text: String| {
        let line = text
            .lines()
            .find(|line| line.contains("\tAerodynamic\t"))
            .unwrap();
        let moved = line.replace("\t2\t2\tAerodynamic", "\t1\t1\tAerodynamic");
        assert_ne!(moved, line);
        text.replace(line, &moved)
    };
    let error = build_changed("mbdump/track", double).unwrap_err();
    assert!(error.contains("are not in order"), "{error}");
}

#[test]
fn a_damaged_snapshot_fails_the_check() {
    let folder = tempfile::tempdir().unwrap();
    let good = folder.path().join("good");
    fixture::build_snapshot(&good).unwrap();
    let export = Export::read(&fixture::options(&good).export).unwrap();
    let plan = plan::plan(&export, &Listeners::default(), None).unwrap();
    let expected = expected(&export, &plan, false);
    let verdict = |damage: &str| {
        let bad = folder.path().join("bad");
        fs::copy(&good, &bad).unwrap();
        let db = Connection::open(&bad).unwrap();
        db.execute_batch(damage).unwrap();
        check::check(&db, &expected).map_err(|error| error.to_string())
    };
    assert_eq!(verdict(""), Ok(()));
    for (damage, problem) in [
        (
            "DELETE FROM recording WHERE id = 3",
            "recording has 15 rows in place of 16",
        ),
        (
            "UPDATE recording SET id = 99 WHERE id = 16",
            "the ids of recording have a gap",
        ),
        (
            "UPDATE track SET recording = 99 WHERE id = 1",
            "track.recording names",
        ),
        (
            "UPDATE edition SET credit = 99 WHERE id = 1",
            "edition.credit names",
        ),
        ("UPDATE deezer SET id = 2 WHERE kind = 3", "deezer names"),
        ("UPDATE medium SET id = 99 WHERE id = 1", "does not follow"),
        (
            "UPDATE album SET last_edition = 99 WHERE id = 9",
            "misses its editions",
        ),
        (
            "UPDATE album SET main_edition = 2 WHERE id = 1",
            "does not start at edition 1",
        ),
        (
            "UPDATE medium SET disc = 1 WHERE disc = 2",
            "are not in order",
        ),
        (
            "UPDATE track SET position = position + 1",
            "is not as in the export",
        ),
        (
            "UPDATE edition SET tracks = 9 WHERE id = 1",
            "counts its tracks wrongly",
        ),
        ("UPDATE edition SET album = 1", "is not with its album"),
        (
            "DELETE FROM appearance WHERE track = (SELECT max(track) FROM appearance)",
            "tracks are listed",
        ),
        ("DELETE FROM recording_fts_data WHERE id > 10", ""),
    ] {
        let error = verdict(damage).unwrap_err();
        assert!(error.contains(problem), "{damage}: {error}");
    }
}

#[test]
fn the_report_gives_the_bytes_of_every_table_and_index() {
    let folder = tempfile::tempdir().unwrap();
    let out = folder.path().join("catalog.sqlite");
    fixture::build_snapshot(&out).unwrap();
    let report = report(&out).unwrap();
    assert_eq!(report["bytes"], fs::metadata(&out).unwrap().len());
    let sum = |kind: &str| -> u64 {
        let sizes = report[kind].as_object().unwrap().values();
        sizes.map(|bytes| bytes.as_u64().unwrap()).sum()
    };
    assert_eq!(report["bytes"], sum("tables") + sum("indexes"));
    assert!(report["tables"]["recording_fts_data"].is_u64());
    assert!(report["indexes"]["album_by_mbid"].is_u64());
    assert_eq!(report["redirects"]["track"], 2);
    assert_eq!(report["meta"]["generation"], fixture::GENERATION);
}
