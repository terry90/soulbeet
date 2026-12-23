//! When two files are the same song.

use super::{facts, names};
use crate::download::DownloadableItem;
use crate::live::is_live_recording;
use crate::recommendation::canonical_album_name;
use crate::search_norm::{canonical_title_key, fold_search_text};
use crate::transfers::strip_track_number;

/// Two files of one recording differ no more than this in length.
const SURE_SECONDS: u32 = 5;

/// The same while the album of one of them is not known.
const SURE_SECONDS_WITHOUT_ALBUM: u32 = 1;

/// A file differs no more than this in length from the song it may replace, as for the server's
/// own choice of another source.
const REPLACES_SECONDS: u32 = 30;

/// What tells one song from another, read once from each file.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Identity {
    /// With its version, as in "rust and salt live".
    title: String,
    /// Without what only names an edition.
    plain_title: String,
    /// Empty when nobody said it.
    artist: String,
    /// Each name in the artist's credit, the first one first.
    credits: Vec<String>,
    /// The concert of a live take, empty when only its title says that it is one. None for any
    /// other song.
    concert: Option<String>,
    album: Option<String>,
    number: Option<u32>,
    seconds: Option<u32>,
    /// The folder of one source, and the name of the file in it without its ending.
    place: Option<(String, String)>,
    /// The credits its folders may name, as in "Artist - Album".
    folders: Vec<Vec<String>>,
}

impl Identity {
    pub(super) fn of(item: &DownloadableItem) -> Self {
        let (artist, title) = names(item);
        let named = Self::named(&artist, &title);
        let folders = || facts::folders(item).into_iter().flat_map(parts);
        Self {
            concert: concert(item, &artist, &title),
            album: canonical_album_name(&item.album),
            folders: (folders().filter(|part| !is_year(part)))
                .map(|part| credits(&part))
                .filter(|names| !names.is_empty())
                .collect(),
            number: track_number(file_stem(&item.id), &named.title),
            seconds: item.duration.filter(|&seconds| seconds > 0),
            place: item.id.rsplit_once(['/', '\\']).map(|(folder, _)| {
                (
                    format!("{}::{}::{folder}", item.backend, item.source),
                    file_stem(&item.id).to_string(),
                )
            }),
            ..named
        }
    }

    pub(super) fn named(artist: &str, title: &str) -> Self {
        let title = without_guests(bare_title(title));
        let artist = match NOBODY.contains(&fold_search_text(artist).as_str()) {
            true => "",
            false => artist,
        };
        Self {
            plain_title: canonical_title_key(&title),
            title: fold_search_text(&title),
            artist: fold_search_text(artist),
            credits: credits(artist),
            ..Self::default()
        }
    }

    /// Beyond doubt for two files of one page, so that having one of them is having both. The
    /// sources of an album name it in many ways, and not all of them know how long a song is.
    pub(super) fn is_surely(&self, other: &Self) -> bool {
        if let (Some((folder, name)), Some((other_folder, other_name))) =
            (&self.place, &other.place)
        {
            if folder == other_folder {
                return name == other_name;
            }
        }
        if self.title.is_empty()
            || self.title != other.title
            || self.concert != other.concert
            || !self.is_by_the_same(other)
        {
            return false;
        }
        match (self.seconds, other.seconds, self.number, other.number) {
            (Some(one), Some(two), _, _) => one.abs_diff(two) <= SURE_SECONDS,
            (_, _, Some(one), Some(two)) => one == two,
            _ => !self.artist.is_empty() && self.artist == other.artist,
        }
    }

    /// As `is_surely`, whatever page each file is on. Another album of the same artist can have an
    /// Intro too, so the album must not speak against it, and both lengths have to be known: a box
    /// too many is better than a song that never comes.
    pub(super) fn is_surely_anywhere(&self, other: &Self) -> bool {
        let sure_seconds = match self.album.as_ref().zip(other.album.as_ref()) {
            Some((one, two)) if one != two => return false,
            Some(_) => SURE_SECONDS,
            None => SURE_SECONDS_WITHOUT_ALBUM,
        };
        let is_as_long = (self.seconds.zip(other.seconds))
            .is_some_and(|(one, two)| one.abs_diff(two) <= sure_seconds);
        is_as_long && self.is_surely(other)
    }

    /// Close enough to be sent in place of the other.
    pub(super) fn replaces(&self, other: &Self) -> bool {
        let as_long = match (self.seconds, other.seconds) {
            (Some(one), Some(two)) => one.abs_diff(two) <= REPLACES_SECONDS,
            _ => true,
        };
        as_long
            && self.concert.is_some() == other.concert.is_some()
            && !self.plain_title.is_empty()
            && self.plain_title == other.plain_title
            && !self.is_by_another(other)
    }

    /// Whether they have the same artist and title.
    pub(super) fn has_names_of(&self, other: &Self) -> bool {
        !self.artist.is_empty()
            && self.artist == other.artist
            && !self.plain_title.is_empty()
            && self.plain_title == other.plain_title
    }

    /// Direct search names no artist. A folder does only where it has the name the other file gives
    /// itself, as most folders name an album, a year or nothing.
    fn is_by_the_same(&self, other: &Self) -> bool {
        let is_in_folder_of = |file: &Self, credits: &[String]| {
            (file.folders.iter()).any(|names| is_same_credit(names, credits))
        };
        match (self.credits.is_empty(), other.credits.is_empty()) {
            (false, false) => is_same_credit(&self.credits, &other.credits),
            (false, true) => is_in_folder_of(other, &self.credits),
            (true, false) => is_in_folder_of(self, &other.credits),
            (true, true) => false,
        }
    }

    fn is_by_another(&self, other: &Self) -> bool {
        let (one, two) = (&self.artist, &other.artist);
        !(one.is_empty()
            || two.is_empty()
            || one.contains(two.as_str())
            || two.contains(one.as_str()))
    }
}

/// What stands for an artist and names none.
const NOBODY: [&str; 13] = [
    "artist",
    "complete",
    "download",
    "downloads",
    "incoming",
    "music",
    "shared",
    "unknown",
    "unknown artist",
    "unsorted",
    "va",
    "various",
    "various artists",
];

/// The names in a credit, as in "Static Harbor & Hollow Pines feat. Someone".
fn credits(artist: &str) -> Vec<String> {
    const JOINS: [&str; 6] = ["and", "feat", "featuring", "ft", "vs", "with"];
    let mut names = Vec::new();
    for part in artist.split([',', ';', '&', '+', '/']) {
        let folded = fold_search_text(part);
        let words: Vec<&str> = folded.split_whitespace().collect();
        let each = words.split(|word| JOINS.contains(word));
        names.extend(
            each.map(|name| match name {
                ["the", rest @ ..] if !rest.is_empty() => rest.join(" "),
                _ => name.join(" "),
            })
            .filter(|name| !name.is_empty()),
        );
    }
    names
}

/// Some services leave out the guests, and some name two artists the other way round.
fn is_same_credit(one: &[String], two: &[String]) -> bool {
    let has = |all: &[String], name: Option<&String>| name.is_some_and(|name| all.contains(name));
    let are_in = |some: &[String], all: &[String]| some.iter().all(|name| all.contains(name));
    has(one, two.first()) && has(two, one.first()) && (are_in(one, two) || are_in(two, one))
}

/// The parts of a folder's name, as in "Artist - 1998 - Album [FLAC]".
fn parts(folder: &str) -> Vec<String> {
    let mut depth = 0u32;
    let bare: String = (folder.chars())
        .filter(|letter| {
            match letter {
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => {
                    depth = depth.saturating_sub(1);
                    return false;
                }
                _ => {}
            }
            depth == 0
        })
        .collect();
    (bare.split(" - ").flat_map(|part| part.split(" \u{2013} ")))
        .map(|part| part.trim().to_string())
        .filter(|part| !part.is_empty())
        .collect()
}

fn is_year(name: &str) -> bool {
    name.len() == 4
        && (name.starts_with("19") || name.starts_with("20"))
        && name.bytes().all(|digit| digit.is_ascii_digit())
}

/// The concert a live take is from, as its album or a folder names it.
fn concert(item: &DownloadableItem, artist: &str, title: &str) -> Option<String> {
    let is_live = |name: &str| is_live_recording("", Some(name), None);
    let folders = facts::folders(item).into_iter().rev();
    let named = (std::iter::once(item.album.as_str()).chain(folders))
        .filter(|name| !name.trim().eq_ignore_ascii_case(artist.trim()))
        .find(|name| is_live(name));
    match named {
        Some(name) => {
            let part = parts(name).into_iter().find(|part| is_live(part));
            Some(fold_search_text(part.as_deref().unwrap_or(name)))
        }
        None => is_live_recording(title, None, Some(file_stem(&item.id))).then(String::new),
    }
}

/// The title of a song without the track number some files put in front of it.
pub(super) fn bare_title(title: &str) -> &str {
    let once = strip_track_number(title, false);
    // As in "1-03 - Title", with the number of the disc.
    strip_track_number(once, false)
}

/// The name of a file without its folders and its ending.
fn file_stem(path: &str) -> &str {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    (name.rsplit_once('.')).map_or(name, |(stem, _)| stem)
}

/// The number in front of `title` in the name of a file.
fn track_number(stem: &str, title: &str) -> Option<u32> {
    let mut number = None;
    let mut rest = stem.trim();
    loop {
        let next = strip_track_number(rest, true);
        if next == rest {
            break;
        }
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        number = digits.parse::<u32>().ok();
        rest = next;
        if fold_search_text(rest) == title {
            break;
        }
    }
    // The first digit of three is the disc.
    number
        .map(|number| match number {
            100.. => number % 100,
            _ => number,
        })
        .filter(|_| !title.is_empty() && fold_search_text(rest).ends_with(title))
}

/// A title without the artists it features, who are named by some services only.
fn without_guests(title: &str) -> String {
    const NAMES_THEM: [&str; 3] = ["feat", "ft", "featuring"];
    let is_guest = |word: &str| {
        let word = word.trim_end_matches('.').to_ascii_lowercase();
        NAMES_THEM.contains(&word.as_str())
    };
    let starts_guests = |text: &str| text.split_whitespace().next().is_some_and(is_guest);
    let mut kept = String::with_capacity(title.len());
    let mut rest = title;
    while let Some(open) = rest.find(['(', '[']) {
        let Some(close) = rest[open..].find([')', ']']).map(|at| open + at) else {
            break;
        };
        kept.push_str(&rest[..open]);
        if !starts_guests(&rest[open + 1..close]) {
            kept.push_str(&rest[open..=close]);
        }
        rest = &rest[close + 1..];
    }
    kept.push_str(rest);
    // Without brackets the names go on to the end, or to a version in brackets.
    let words = || kept.split_inclusive(char::is_whitespace);
    let guests = words()
        .skip(1)
        .position(|word| is_guest(word.trim()))
        .map(|at| words().take(at + 1).map(str::len).sum::<usize>());
    if let Some(from) = guests {
        let to = kept[from..]
            .find(['(', '['])
            .map_or(kept.len(), |at| from + at);
        kept.replace_range(from..to, "");
    }
    kept.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source_pick::test_support::song;

    fn file(id: &str, title: &str, artist: &str, seconds: Option<u32>) -> Identity {
        Identity::of(&DownloadableItem {
            title: title.into(),
            artist: artist.into(),
            duration: seconds,
            ..song(id.split(':').next().unwrap(), id.split(':').nth(1).unwrap())
        })
    }

    #[test]
    fn a_song_is_the_same_only_with_its_version_and_its_length_or_number() {
        let it = file(
            "a:Codes/03 - Rust and Salt.flac",
            "Rust and Salt",
            BAND,
            Some(200),
        );
        let is_it = |id, title, artist, seconds| it.is_surely(&file(id, title, artist, seconds));

        assert!(is_it("b:x/7.mp3", "Rust And Salt", BAND, Some(204)));
        assert!(is_it(
            "b:x/7.mp3",
            "Rust and Salt (feat. Someone)",
            BAND,
            Some(200)
        ));
        assert!(is_it(
            "b:Codes/1-03 Rust and Salt.mp3",
            "Rust and Salt",
            BAND,
            None
        ));
        assert!(is_it(
            "b:x/103 - Rust and Salt.mp3",
            "Rust and Salt",
            BAND,
            None
        ));
        // Direct search names neither the artist nor the title alone, but the folders do.
        assert!(is_it(
            "b:Static Harbor/Codes/03 - Rust and Salt.flac",
            "03 - Rust and Salt",
            "",
            Some(201)
        ));
        assert!(
            is_it("b:x/song", "Rust and Salt", BAND, None),
            "nothing speaks against it"
        );

        for (id, title, artist, seconds) in [
            (
                "b:x/03 - Rust and Salt.flac",
                "Rust and Salt (Live)",
                BAND,
                Some(200),
            ),
            (
                "b:x/03 - Rust and Salt.flac",
                "Rust and Salt (2011 Remaster)",
                BAND,
                Some(200),
            ),
            (
                "b:x/03 - Rust and Salt.flac",
                "Rust and Salt",
                BAND,
                Some(212),
            ),
            ("b:x/09 - Rust and Salt.flac", "Rust and Salt", BAND, None),
            (
                "b:x/03 - Rust and Salt.flac",
                "Rust and Salt",
                "Hollow Pines",
                Some(200),
            ),
            ("b:x/song", "Rust and Salt", "", None),
            (
                "b:x/03 - Rust and Salt.flac",
                "Rust and Salt",
                "",
                Some(200),
            ),
        ] {
            assert!(
                !is_it(id, title, artist, seconds),
                "{id} {title} {artist} {seconds:?}"
            );
        }
    }

    #[test]
    fn in_one_folder_only_the_same_name_in_another_format_is_the_same_song() {
        let intro = |id| file(id, "Intro", "Static Harbor", None);
        let first = intro("a:Codes/01 - Intro.flac");
        assert!(first.is_surely(&intro("a:Codes/01 - Intro.mp3")));
        assert!(!first.is_surely(&intro("a:Codes/09 - Intro.flac")));
        assert!(!intro("a:Codes/Intro.flac").is_surely(&intro("a:Codes/Intro 2.flac")));
    }

    const BAND: &str = "Static Harbor";
    /// Two files, each with its folder and the artist it names, which a direct search does not.
    type Pair = (&'static str, &'static str, &'static str, &'static str);

    fn intro(source: &str, folder: &str, artist: &str, seconds: Option<u32>) -> Identity {
        let id = format!("{source}:{folder}/01 - Intro.flac");
        file(&id, "01 - Intro", artist, seconds)
    }

    #[test]
    fn two_files_are_one_song_only_when_both_name_the_same_artist() {
        let two_songs: [Pair; 19] = [
            // Nobody names the artist. What the folders say may be anything.
            ("Hollow Pines/Dusk", "", "Static Harbor/Driftwood Codes", ""),
            ("Hollow Pines - Dusk", "", "Static Harbor - Dusk", ""),
            ("Music/Dusk", "", "Music/Driftwood Codes", ""),
            ("Music/Greatest Hits", "", "Music/Greatest Hits", ""),
            ("Greatest Hits", "", "Greatest Hits", ""),
            ("downloads/complete", "", "downloads/complete", ""),
            (
                "Hollow Pines/Greatest Hits",
                "",
                "Static Harbor/Greatest Hits",
                "",
            ),
            (
                "Hollow Pines/2005 - Greatest Hits",
                "",
                "Static Harbor/2005 - Greatest Hits",
                "",
            ),
            ("Hollow Pines/Dusk/CD1", "", "Static Harbor/Dusk/CD1", ""),
            ("Static Harbor/Codes", "", "Static Harbor/Codes", ""),
            // One names it, and the folders of the other one name somebody else, or nobody.
            ("x", BAND, "Hollow Pines/2005 - Greatest Hits", ""),
            ("x", BAND, "Static Harbormasters/Codes", ""),
            ("x", BAND, "Tribute to Static Harbor", ""),
            ("x", "2005", "Hollow Pines/2005 - Greatest Hits", ""),
            ("x", "Music", "Music/Greatest Hits", ""),
            (
                "x",
                "Various Artists",
                "Various Artists - Dusk",
                "Various Artists",
            ),
            // Both name one.
            ("x", BAND, "Static Harbor/Codes", "Hollow Pines"),
            ("x", BAND, "x", "Harbor"),
            ("x", "Hollow Pines", "x", "Static Harbor & Hollow Pines"),
        ];
        let one_song: [Pair; 10] = [
            ("x", BAND, "y", "static  harbor"),
            ("x", BAND, "y", "Static Harbor feat. Hollow Pines"),
            (
                "x",
                "Hollow Pines, Static Harbor",
                "y",
                "Static Harbor & Hollow Pines",
            ),
            ("x", "Harbormasters", "y", "The Harbormasters"),
            ("x", BAND, "Static Harbor/Codes", ""),
            ("x", BAND, "Static Harbor/2005 - Greatest Hits", ""),
            ("x", BAND, "Static Harbor - Codes", ""),
            ("x", BAND, "Static Harbor [FLAC] - 1998 - Codes", ""),
            ("x", BAND, "Static Harbor/Codes/CD1", ""),
            (
                "x",
                "Static Harbor & Hollow Pines",
                "Static Harbor/Codes",
                "",
            ),
        ];
        let lengths = [
            (Some(62), Some(62)),
            (Some(62), Some(66)),
            (Some(62), None),
            (None, None),
        ];
        for seconds in lengths {
            for (pairs, is_one) in [(&two_songs[..], false), (&one_song[..], true)] {
                for pair in pairs {
                    let a = intro("a", pair.0, pair.1, seconds.0);
                    let b = intro("b", pair.2, pair.3, seconds.1);
                    let said = [a.is_surely(&b), b.is_surely(&a)];
                    assert_eq!(said, [is_one; 2], "{pair:?} {seconds:?}");
                    let said = [a.is_surely_anywhere(&b), b.is_surely_anywhere(&a)];
                    let is_one = is_one && seconds.1.is_some();
                    assert_eq!(said, [is_one; 2], "on two pages, {pair:?} {seconds:?}");
                }
            }
        }
    }

    #[test]
    fn two_albums_of_one_artist_have_an_intro_each() {
        let from = |source: &str, album: &str, seconds| {
            Identity::of(&DownloadableItem {
                title: "Intro".into(),
                artist: BAND.into(),
                album: album.into(),
                duration: seconds,
                ..song(source, &format!("{source}/01 - Intro.flac"))
            })
        };
        let (long, next, off, near, far) = (Some(62), Some(63), Some(64), Some(65), Some(90));
        for (one, two, is_one) in [
            (("Codes", long), ("Codes", near), true),
            (("Codes", long), ("codes (Deluxe Edition)", near), true),
            (("Codes", long), ("", near), false),
            (("Codes", long), ("Unknown Album", near), false),
            (("Codes", long), ("Unknown Album", next), true),
            (("", long), ("", near), false),
            (("", long), ("", off), false),
            (("", long), ("", next), true),
            (("", long), ("", long), true),
            (("Codes", long), ("Dusk", near), false),
            (("Codes", long), ("Dusk", long), false),
            (("Codes, Pt. 1", long), ("Codes, Pt. 2", long), false),
            (("Codes", long), ("Codes", far), false),
            (("Codes", long), ("Codes", None), false),
            (("Codes", None), ("Codes", None), false),
            (("Codes", None), ("Dusk", None), false),
        ] {
            let (a, b) = (from("a", one.0, one.1), from("b", two.0, two.1));
            let said = [a.is_surely_anywhere(&b), b.is_surely_anywhere(&a)];
            assert_eq!(said, [is_one; 2], "{one:?} {two:?}");
        }
        let format = |name: &str| {
            Identity::of(&DownloadableItem {
                duration: None,
                ..song("a", &format!("Codes/{name}"))
            })
        };
        let (flac, mp3) = (format("01 - Intro.flac"), format("01 - Intro.mp3"));
        assert!(flac.is_surely(&mp3) && !flac.is_surely_anywhere(&mp3));
    }

    #[test]
    fn a_live_take_is_never_the_studio_song() {
        let from = |folder, artist| intro("a", folder, artist, Some(62));
        let studio = from("x", BAND);
        let berlin = from("Static Harbor/1998 - Live in Berlin", "");
        let of_the_album = Identity::of(&DownloadableItem {
            title: "Intro".into(),
            artist: BAND.into(),
            album: "Live in Berlin".into(),
            duration: Some(62),
            ..song("c", "7")
        });
        for live in [&berlin, &of_the_album] {
            assert!(
                !live.is_surely(&studio) && !studio.is_surely(live),
                "{live:?}"
            );
            assert!(
                !live.replaces(&studio) && !studio.replaces(live),
                "{live:?}"
            );
        }
        assert!(berlin.is_surely(&of_the_album) && of_the_album.is_surely(&berlin));
        let paris = from("Static Harbor - Live in Paris", BAND);
        assert!(!paris.is_surely(&of_the_album), "another evening");
        let bracket = |id| file(id, "Intro (Live)", BAND, Some(62));
        assert!(bracket("a:x/1").is_surely(&bracket("b:y/2")));
    }

    #[test]
    fn a_replacement_may_be_another_edition_but_no_other_version_or_artist() {
        let it = file("a:x/1", "Rust and Salt", "Static Harbor", Some(200));
        let replaces = |title, artist, seconds| file("b:y/1", title, artist, seconds).replaces(&it);
        assert!(replaces(
            "Rust and Salt (2011 Remaster)",
            "Static Harbor",
            Some(225)
        ));
        assert!(replaces("03 - Rust and Salt", "", None));
        assert!(!replaces(
            "Rust and Salt (Live)",
            "Static Harbor",
            Some(200)
        ));
        assert!(!replaces("Rust and Salt", "Static Harbor", Some(260)));
        assert!(!replaces("Rust and Salt", "Hollow Pines", Some(200)));
    }

    #[test]
    fn guests_are_left_out_of_a_title_and_its_version_is_not() {
        for (title, without) in [
            ("Song (feat. A & B)", "Song"),
            ("Song [ft. A] (Live)", "Song  (Live)"),
            ("Song feat. A", "Song"),
            ("Song featuring A (Live)", "Song (Live)"),
            ("Feat of Strength", "Feat of Strength"),
            ("Left (Behind", "Left (Behind"),
        ] {
            assert_eq!(without_guests(title), without);
        }
    }
}
