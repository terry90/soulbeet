//! When two files are the same song.

use super::{facts, names};
use crate::download::DownloadableItem;
use crate::search_norm::{canonical_title_key, fold_search_text};
use crate::transfers::strip_track_number;

/// Two files of one recording differ no more than this in length.
const SURE_SECONDS: u32 = 5;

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
    number: Option<u32>,
    seconds: Option<u32>,
    /// The folder of one source, and the name of the file in it without its ending.
    place: Option<(String, String)>,
    /// The folders the file is in, from the last one up, without the one of its disc.
    folders: Vec<Folder>,
}

#[derive(Debug, Clone, PartialEq)]
struct Folder {
    name: String,
    /// As in "Artist - Album".
    names_two: bool,
}

impl Identity {
    pub(super) fn of(item: &DownloadableItem) -> Self {
        let (artist, title) = names(item);
        let named = Self::named(&artist, &title);
        let folder = |name: &&str| Folder {
            name: fold_search_text(name),
            names_two: name.contains(" - "),
        };
        Self {
            folders: (facts::folders(item).iter().rev())
                .skip_while(|name| facts::names_a_disc(name))
                .map(folder)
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
        Self {
            plain_title: canonical_title_key(&title),
            title: fold_search_text(&title),
            artist: fold_search_text(artist),
            ..Self::default()
        }
    }

    /// Beyond doubt, so that having one of them is having both.
    pub(super) fn is_surely(&self, other: &Self) -> bool {
        if let (Some((folder, name)), Some((other_folder, other_name))) =
            (&self.place, &other.place)
        {
            if folder == other_folder {
                return name == other_name;
            }
        }
        if self.title.is_empty() || self.title != other.title || !self.is_by_the_same(other) {
            return false;
        }
        match (self.seconds, other.seconds, self.number, other.number) {
            (Some(one), Some(two), _, _) => one.abs_diff(two) <= SURE_SECONDS,
            (_, _, Some(one), Some(two)) => one == two,
            _ => !self.artist.is_empty() && self.artist == other.artist,
        }
    }

    /// Close enough to count as the other one from now on, without anybody asked.
    pub(super) fn stands_for(&self, other: &Self) -> bool {
        self.replaces(other) && self.is_by_the_same(other)
    }

    /// Close enough to be sent in place of the other.
    pub(super) fn replaces(&self, other: &Self) -> bool {
        let as_long = match (self.seconds, other.seconds) {
            (Some(one), Some(two)) => one.abs_diff(two) <= REPLACES_SECONDS,
            _ => true,
        };
        as_long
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

    /// Direct search names no artist. Then the folders have to, or two songs called "Intro" would
    /// be one.
    fn is_by_the_same(&self, other: &Self) -> bool {
        match (self.artist.is_empty(), other.artist.is_empty()) {
            (false, false) => !self.is_by_another(other),
            (false, true) => other.is_in_folder_of(&self.artist),
            (true, false) => self.is_in_folder_of(&other.artist),
            (true, true) => match (&self.folders[..], &other.folders[..]) {
                ([one, above @ ..], [two, other_above @ ..]) => {
                    let is_above = above.first().is_some_and(|folder| {
                        (other_above.first()).is_some_and(|other| other.name == folder.name)
                    });
                    !one.name.is_empty()
                        && one.name == two.name
                        && (is_above || one.names_two && two.names_two)
                }
                _ => false,
            },
        }
    }

    fn is_in_folder_of(&self, artist: &str) -> bool {
        let artist = format!(" {artist} ");
        (self.folders.iter()).any(|folder| format!(" {} ", folder.name).contains(&artist))
    }

    fn is_by_another(&self, other: &Self) -> bool {
        let (one, two) = (&self.artist, &other.artist);
        !(one.is_empty()
            || two.is_empty()
            || one.contains(two.as_str())
            || two.contains(one.as_str()))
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
        const BAND: &str = "Static Harbor";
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

    /// Files of a direct search, which names no artist.
    fn found(id: &str, seconds: Option<u32>) -> Identity {
        file(id, "01 - Intro", "", seconds)
    }

    #[test]
    fn one_title_by_two_artists_nobody_names_is_not_one_song() {
        let lengths = [
            (Some(62), Some(62)),
            (Some(62), Some(66)),
            (Some(62), None),
            (None, None),
        ];
        for (one, two) in lengths {
            for (a, b) in [
                ("Hollow Pines/Dusk", "Static Harbor/Driftwood Codes"),
                ("Hollow Pines - Dusk", "Static Harbor - Driftwood Codes"),
                ("Music/Dusk", "Music/Driftwood Codes"),
                ("Hollow Pines/Greatest Hits", "Static Harbor/Greatest Hits"),
                ("Greatest Hits", "Greatest Hits"),
                ("Hollow Pines/Dusk/CD1", "Static Harbor/Dusk/CD1"),
            ] {
                let a = found(&format!("a:{a}/01 - Intro.flac"), one);
                let b = found(&format!("b:{b}/01 - Intro.flac"), two);
                assert!(!a.is_surely(&b) && !b.is_surely(&a), "{a:?} {b:?}");
                assert!(!a.stands_for(&b), "{a:?} {b:?}");
            }
        }
        assert!(
            !found("a:01 - Intro.flac", Some(62)).is_surely(&found("b:01 - Intro.flac", Some(62)))
        );
    }

    #[test]
    fn the_folders_name_the_artist_where_the_file_does_not() {
        for (a, b) in [
            (
                "Static Harbor/Driftwood Codes",
                "static harbor/Driftwood  Codes",
            ),
            (
                "Static Harbor - Driftwood Codes",
                "x/Static Harbor - Driftwood Codes",
            ),
            ("Static Harbor/Dusk/CD1", "Static Harbor/Dusk/Disc 1"),
        ] {
            let a = found(&format!("a:{a}/01 - Intro.flac"), Some(62));
            let b = found(&format!("b:{b}/01 - Intro.flac"), Some(63));
            assert!(a.is_surely(&b) && b.is_surely(&a), "{a:?} {b:?}");
        }
        let named = file("a:x/1.flac", "Intro", "Static Harbor", Some(62));
        assert!(named.is_surely(&found("b:Static Harbor/Codes/01 - Intro.flac", Some(62))));
        assert!(named.is_surely(&found("b:Static Harbor - Codes/01 - Intro.flac", Some(62))));
        assert!(!named.is_surely(&found("b:Hollow Pines/Codes/01 - Intro.flac", Some(62))));
        assert!(!named.is_surely(&found(
            "b:Static Harbormasters/Codes/01 - Intro.flac",
            Some(62)
        )));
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
