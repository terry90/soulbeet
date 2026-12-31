use itertools::Itertools;
use shared::clips::ClipRegion;
use shared::search_norm::{
    classify_track_variant, fold_latin_ascii, search_text, TrackVariantKind,
};

use super::{ClipLookup, ClipRow, Wording};
use crate::catalog_track::{CreditedArtist, TrackOccurrence};
use crate::edition_words::{edition_tokens_match, is_edition_word};

/// Catalogs round the length of a song differently.
const LENGTH_SLACK_MS: u32 = 3_000;

/// Between two editions, where the place does not hold a song.
const MOVED_SLACK_MS: u32 = 1_500;

/// Between two names, folded or as a sign.
const JOINING: &[&str] = &["and", "&", "+", "x", "vs", "/"];

/// Before the name of a guest.
const GUEST: &[&str] = &["feat", "ft", "featuring", "with"];

const DASHES: &[&str] = &[" - ", " \u{2013} ", " \u{2014} "];

/// Words that tell no version by themselves.
const SILENT: &[&str] = &[
    "and",
    "the",
    "version",
    "versions",
    "edition",
    "album",
    "original",
    "from",
    "music",
    "motion",
    "picture",
    "movie",
    "soundtrack",
    "studio",
];

/// Words of an edition that also tell how a song is played or worded.
const SOUNDING: &[&str] = &[
    "instrumental",
    "acoustic",
    "unplugged",
    "demo",
    "demos",
    "session",
    "sessions",
    "extended",
    "explicit",
    "clean",
];

/// What a catalog notes of a recording although it sounds like the song that is meant.
/// Whether it is explicit is a fact of its own.
const PLAIN_NOTES: &[&str] = &[
    "single", "ep", "lp", "radio", "edit", "mix", "master", "dolby", "atmos", "360", "reality",
    "audio", "digital", "apple", "explicit", "clean", "censored",
];

/// Words of the album of a film, whose songs are often played or mixed again.
const OF_FILM: &[&str] = &["soundtrack", "motion", "picture", "movie"];

/// Words of an edition with songs of their own, or with another sound.
const OTHER_SONGS: &[&str] = &["mono", "stereo", "archive", "anthology"];

/// Words of an edition that say nothing without "deluxe", "remastered" and the like beside them.
const BESIDE_REISSUE: &[&str] = &["track", "tracks", "digital"];

/// Words of an edition whose songs were mixed or played again.
const REDONE: &[&str] = &[
    "mix",
    "mixes",
    "mixed",
    "remix",
    "remixes",
    "remixed",
    "rerecorded",
    "recorded",
];

/// What a catalog may leave out of a name that the other one has in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Leeway {
    Nothing,
    /// Of a song: "remastered" or "mono", but not for "stereo".
    Pressing,
    /// Of a release.
    Edition,
    /// Of a song on another edition: "2011 remaster", which is the same performance.
    Remaster,
    /// Of another edition with the same songs: "30th anniversary deluxe".
    Reissue,
}

impl Leeway {
    /// Whether `word` can be missing. `said` are all the words of both names.
    fn allows(self, word: &str, said: &[String]) -> bool {
        let has = |is: fn(&str) -> bool| said.iter().any(|word| is(word));
        match self {
            Self::Nothing => false,
            Self::Pressing => is_edition_word(word) && !SOUNDING.contains(&word),
            Self::Edition => is_edition_word(word),
            Self::Remaster => {
                is_remaster(word) || (is_year(word) || word == "digital") && has(is_remaster)
            }
            Self::Reissue => {
                is_reissue(word)
                    || (is_year(word) || is_ordinal(word) || BESIDE_REISSUE.contains(&word))
                        && has(is_reissue)
            }
        }
    }
}

fn is_remaster(word: &str) -> bool {
    matches!(word, "remaster" | "remastered")
}

fn is_year(word: &str) -> bool {
    is_edition_word(word) && word.starts_with(|c: char| c.is_ascii_digit())
}

/// Like "30th".
fn is_ordinal(word: &str) -> bool {
    let number = word.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    number.parse::<u32>().is_ok() && matches!(&word[number.len()..], "st" | "nd" | "rd" | "th")
}

/// Whether an edition called so has the recordings of the first one.
fn is_reissue(word: &str) -> bool {
    is_edition_word(word)
        && !is_year(word)
        && !SOUNDING.contains(&word)
        && !OTHER_SONGS.contains(&word)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FoundClip<'a> {
    pub row: &'a ClipRow,
    /// The album of `row` as the service writes it, unless it is the edition that is shown.
    pub other_edition: Option<&'a str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoClip {
    /// No row agrees with everything that is known.
    NoSuchSong,
    /// More than one does, so nothing tells which it is.
    Several,
    /// The song is there without a clip.
    NothingToHear,
}

/// The fact on which a row and a track differ, or that is needed and missing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Conflict {
    Video,
    Region,
    Place,
    Artist,
    Title,
    Version,
    Wording,
    Length,
    Album,
    Date,
}

/// The row of an answer to `lookup` that is `track`: the one of the edition that is shown, else the
/// same recording on another edition of the album.
/// The ISRC of the track is no help: Apple does not say it, and unlike songs share one.
pub fn clip_of<'a>(
    track: &TrackOccurrence,
    rows: &'a [ClipRow],
    region: ClipRegion,
    lookup: &ClipLookup,
) -> Result<FoundClip<'a>, NoClip> {
    let row = exact_clip(track, rows, region, lookup).or_else(|reason| {
        match same_recording(track, rows, region, lookup) {
            Err(NoClip::NoSuchSong) => Err(reason),
            found => found,
        }
    })?;
    let is_other = conflict(track, row, region, lookup).is_some();
    Ok(FoundClip {
        row,
        other_edition: is_other.then_some(&row.album),
    })
}

/// The one row on the edition that is shown. A barcode names the release, so there a catalog may
/// say less. After words alone every fact has to be there and agree.
fn exact_clip<'a>(
    track: &TrackOccurrence,
    rows: &'a [ClipRow],
    region: ClipRegion,
    lookup: &ClipLookup,
) -> Result<&'a ClipRow, NoClip> {
    let left = rows
        .iter()
        .filter(|row| conflict(track, row, region, lookup).is_none());
    let mut left = left.unique_by(|row| row.id);
    let row = left.next().ok_or(NoClip::NoSuchSong)?;
    if left.next().is_some() {
        return Err(NoClip::Several);
    }
    // Its explicit twin may be what was meant.
    let has_barcode = matches!(lookup, ClipLookup::Barcode(_));
    if track.is_explicit.is_none() && row.words == Wording::Clean && !has_barcode {
        return Err(NoClip::NoSuchSong);
    }
    row.address
        .as_ref()
        .map(|_| row)
        .ok_or(NoClip::NothingToHear)
}

/// A row that is the recording of `track`, whichever edition it is on. Two that may differ from one
/// another are none.
fn same_recording<'a>(
    track: &TrackOccurrence,
    rows: &'a [ClipRow],
    region: ClipRegion,
    lookup: &ClipLookup,
) -> Result<&'a ClipRow, NoClip> {
    let fits = |row: &&ClipRow| {
        conflict(track, row, region, lookup).is_none()
            || conflict_elsewhere(track, row, region).is_none()
    };
    let found: Vec<&ClipRow> = rows.iter().filter(fits).unique_by(|row| row.id).collect();
    // Its explicit twin may be what was meant.
    let is_unsaid = track.is_explicit.is_none();
    if found.is_empty() || is_unsaid && found.iter().any(|row| row.words == Wording::Clean) {
        return Err(NoClip::NoSuchSong);
    }
    if !(found.iter().tuple_combinations()).all(|(a, b)| is_one_recording(track, a, b)) {
        return Err(NoClip::Several);
    }
    // A cut song is not always marked, but its album is.
    let is_uncut = |row: &&ClipRow| !is_unsaid || row.album_words != Wording::Clean;
    let mut uncut = found.into_iter().filter(is_uncut).peekable();
    uncut.peek().ok_or(NoClip::NoSuchSong)?;
    let nearest = uncut.filter(|row| row.address.is_some()).min_by_key(|row| {
        let is_other = conflict(track, row, region, lookup).is_some();
        let is_moved = (track.disc, track.position) != (row.disc, row.position);
        let length = track.duration_ms.zip(row.duration_ms);
        let apart = length.map(|(a, b)| a.abs_diff(b));
        (is_other, is_moved, apart, row.id)
    });
    nearest.ok_or(NoClip::NothingToHear)
}

/// Whether two rows that both fit `track` are the same. One edition has a song twice only when
/// something sets the two apart.
fn is_one_recording(track: &TrackOccurrence, a: &ClipRow, b: &ClipRow) -> bool {
    let lengths = a.duration_ms.zip(b.duration_ms);
    a.release != b.release
        && lengths.is_some_and(|(a, b)| a.abs_diff(b) <= MOVED_SLACK_MS)
        && (track.is_explicit.is_some() || a.words == b.words)
}

/// Like `conflict` for a row on another edition of the album. The place no longer holds the song,
/// so nothing may be missing and the length has to be closer.
fn conflict_elsewhere(
    track: &TrackOccurrence,
    row: &ClipRow,
    region: ClipRegion,
) -> Option<Conflict> {
    if row.is_video {
        return Some(Conflict::Video);
    }
    if row.region != Some(region) {
        return Some(Conflict::Region);
    }
    // Later discs have the other versions.
    if row.disc > track.disc {
        return Some(Conflict::Place);
    }
    let lengths = track.duration_ms.zip(row.duration_ms);
    if lengths.is_none_or(|(ours, theirs)| ours.abs_diff(theirs) > MOVED_SLACK_MS) {
        return Some(Conflict::Length);
    }
    if !is_same_wording(track, row) {
        return Some(Conflict::Wording);
    }
    let ours = said_of_track(track);
    let theirs = said_of_row(row);
    let titles = [&track.title, &track.recording_title];
    let is_same_title = titles
        .iter()
        .any(|title| is_same_name(title, &ours, &row.title, &theirs, Leeway::Remaster));
    if !is_same_title
        || !is_version_told(&track.title, &theirs, Leeway::Remaster)
        || !is_recording_told(track, &theirs)
    {
        return Some(Conflict::Title);
    }
    if !is_same_artist(track, row, false) || !is_release_artist_named(track, row) {
        return Some(Conflict::Artist);
    }
    if !is_same_version(track, row, false)
        || !is_note_told(track, row, &theirs, Leeway::Remaster)
        || !is_same_sound(track, row)
    {
        return Some(Conflict::Version);
    }
    let (our_album, their_album) = (&track.release_title, album_name(row));
    let edition = words(track.edition.as_deref().unwrap_or_default());
    let mut edition = edition.iter().map(String::as_str);
    let is_apart = |word: &str| {
        let sounds = SOUNDING.contains(&word) && !is_plain_note(word);
        sounds || OTHER_SONGS.contains(&word) || REDONE.contains(&word)
    };
    if !is_same_name(our_album, &ours, their_album, &theirs, Leeway::Reissue)
        || is_of_various(track, row)
        || is_of_film_alone(track, row)
        || edition.any(|word| is_apart(word) && !is_explained(word, &theirs.facts))
    {
        return Some(Conflict::Album);
    }
    // One recorded again is sold under the same names.
    let named = words(&format!("{} {}", track.title, our_album));
    let is_reissue = words(&format!("{} {their_album}", row.title))
        .iter()
        .any(|word| is_reissue(word) && !named.contains(word));
    let year = track.date.as_deref().and_then(|date| date.get(..4));
    let is_known = year
        .zip(row.year.as_deref())
        .is_some_and(|(ours, theirs)| theirs <= ours || is_reissue);
    (!is_known || is_older_concert(track, row)).then_some(Conflict::Date)
}

/// Whether the row was out before the concert of `track`: an act plays the same songs again, and
/// sells them under the same name. A song that kept its place is on the same release.
fn is_older_concert(track: &TrackOccurrence, row: &ClipRow) -> bool {
    let year = |text: &str| -> Option<u32> {
        let words = words(text);
        words.iter().find(|word| is_year(word))?.parse().ok()
    };
    let told = [track.recording_note.as_ref(), Some(&track.release_title)];
    let of_concert = told.into_iter().flatten().find_map(|text| year(text));
    // Without the year of the concert, the edition cannot be long after it.
    let of_edition = || Some(year(track.date.as_deref()?)?.saturating_sub(1));
    let first = of_concert.or_else(of_edition);
    let theirs = row.year.as_deref().and_then(year);
    track.variant == TrackVariantKind::Live
        && track.release_types.iter().any(|kind| kind == "Live")
        && (track.disc, track.position) != (row.disc, row.position)
        && first
            .zip(theirs)
            .is_some_and(|(first, theirs)| theirs < first)
}

/// Whether both are in mono or both are not. A release that has both sounds tells neither for one
/// of its songs, but there the ones in mono are marked.
fn is_same_sound(track: &TrackOccurrence, row: &ClipRow) -> bool {
    let has = |words: &[String], sound: &str| words.iter().any(|word| word == sound);
    let has_both = |release: &[String]| has(release, "mono") && has(release, "stereo");
    let is_mono = |song: &[String], release: &[String]| {
        has(song, "mono") || !has(song, "stereo") && has(release, "mono") && !has_both(release)
    };
    let note = track.recording_note.as_deref().unwrap_or_default();
    let edition = track.edition.as_deref().unwrap_or_default();
    let our_song = words(&format!("{} {} {note}", track.title, track.recording_title));
    let our_release = words(&format!("{} {edition}", track.release_title));
    let (their_song, their_release) = (words(&row.title), words(&row.album));
    !(has_both(&our_release) || has_both(&their_release))
        || is_mono(&our_song, &our_release) == is_mono(&their_song, &their_release)
}

/// Whether the row is of the film that was made of our album.
fn is_of_film_alone(track: &TrackOccurrence, row: &ClipRow) -> bool {
    let is_of_film = |text: &str| {
        let words = words(text);
        words.iter().any(|word| OF_FILM.contains(&word.as_str()))
    };
    let edition = track.edition.as_deref().unwrap_or_default();
    let mut ours = [track.release_title.as_str(), edition]
        .into_iter()
        .chain(track.release_types.iter().map(String::as_str));
    is_of_film(&row.album) && !ours.any(is_of_film)
}

/// Whether one of the releases is by various artists and the other is not.
fn is_of_various(track: &TrackOccurrence, row: &ClipRow) -> bool {
    is_various(&credit_text(&track.release_credits))
        != is_various(row.album_artist.as_deref().unwrap_or(&row.artist))
}

pub(super) fn conflict(
    track: &TrackOccurrence,
    row: &ClipRow,
    region: ClipRegion,
    lookup: &ClipLookup,
) -> Option<Conflict> {
    let has_barcode = matches!(lookup, ClipLookup::Barcode(_));
    let place = (track.disc, track.position, track.track_count);
    if row.is_video {
        return Some(Conflict::Video);
    }
    if row.region != Some(region) {
        return Some(Conflict::Region);
    }
    if place != (row.disc, row.position, row.track_count)
        || !has_barcode && track.disc_count != row.disc_count
    {
        return Some(Conflict::Place);
    }
    let has_length = match (track.duration_ms, row.duration_ms) {
        (Some(ours), Some(theirs)) if ours.abs_diff(theirs) > LENGTH_SLACK_MS => {
            return Some(Conflict::Length);
        }
        (ours, theirs) => ours.is_some() && theirs.is_some(),
    };
    if !has_length && !has_barcode {
        return Some(Conflict::Length);
    }
    if !is_same_wording(track, row) {
        return Some(Conflict::Wording);
    }

    let ours = said_of_track(track);
    let theirs = said_of_row(row);
    let titles = [&track.title, &track.recording_title];
    let (of_title, of_album) = match has_barcode {
        true => (Leeway::Pressing, Leeway::Edition),
        false => (Leeway::Nothing, Leeway::Nothing),
    };
    // Within a barcode, one name in another script is held by the place and the length.
    let is_held = has_barcode && has_length;
    let is_same_title = titles
        .iter()
        .any(|title| is_same_name(title, &ours, &row.title, &theirs, of_title));
    // The recording is often called by the song alone, and the track says which version it is.
    let is_told = is_version_told(&track.title, &theirs, of_title);
    let is_translated = is_held && is_in_another_script(&track.title, &row.title);
    if !(is_same_title && is_told || is_translated) {
        return Some(Conflict::Title);
    }
    let is_translated = is_held && is_same_title && is_artist_in_another_script(track, row);
    if !is_translated && !is_same_artist(track, row, has_barcode) {
        return Some(Conflict::Artist);
    }
    if !is_same_version(track, row, has_barcode) {
        return Some(Conflict::Version);
    }
    let is_same_album = is_same_name(
        &track.release_title,
        &ours,
        album_name(row),
        &theirs,
        of_album,
    );
    if has_barcode {
        let is_translated = is_in_another_script(&track.release_title, &row.album);
        return (!is_same_album && !is_translated).then_some(Conflict::Album);
    }
    if !is_release_artist_named(track, row) {
        return Some(Conflict::Artist);
    }
    if !is_note_told(track, row, &theirs, Leeway::Nothing) {
        return Some(Conflict::Version);
    }
    let edition = words(track.edition.as_deref().unwrap_or_default());
    let mut edition = edition.iter().filter(|word| is_edition_word(word));
    if !is_same_album
        || is_of_various(track, row)
        || edition.any(|word| !is_plain_note(word) && !is_explained(word, &theirs.facts))
    {
        return Some(Conflict::Album);
    }
    let year = track.date.as_deref().and_then(|date| date.get(..4));
    match (year, row.year.as_deref()) {
        // Apple tends to keep the year of the first edition.
        (Some(ours), Some(theirs)) if theirs > ours => Some(Conflict::Date),
        _ => None,
    }
}

fn words(text: &str) -> Vec<String> {
    search_text(text).split(' ').map(str::to_string).collect()
}

fn is_silent(word: &str) -> bool {
    SILENT.contains(&word) || GUEST.contains(&word)
}

/// The words that one side says of a song.
struct Said {
    /// Of the song and its release.
    facts: Vec<String>,
    /// The names of its artists, which tell a guest and nothing else: "Taylor's Version" is not
    /// known from the name of Taylor Swift.
    names: Vec<String>,
}

fn said_of_track(track: &TrackOccurrence) -> Said {
    let credits = track.credits.iter().chain(&track.release_credits);
    let names = credits.flat_map(|artist| [&artist.name, &artist.own_name]);
    let notes = [&track.recording_note, &track.edition]
        .into_iter()
        .flatten();
    let year = track.date.as_deref().and_then(|date| date.get(..4));
    let facts = [&track.title, &track.recording_title, &track.release_title]
        .into_iter()
        .chain(notes)
        .map(String::as_str)
        .chain(year)
        .chain(track.variant.label());
    Said {
        facts: facts.flat_map(words).collect(),
        names: names.flat_map(|name| words(name)).collect(),
    }
}

fn said_of_row(row: &ClipRow) -> Said {
    let facts = [&row.title, &row.album]
        .into_iter()
        .chain(&row.year)
        .map(String::as_str)
        .chain(row_variant(row).label());
    let names = [&row.artist].into_iter().chain(&row.album_artist);
    Said {
        facts: facts.flat_map(words).collect(),
        names: names.flat_map(|name| words(name)).collect(),
    }
}

/// Whether `others`, said of the other one, tell `word` too.
fn is_explained(word: &str, others: &[String]) -> bool {
    is_silent(word)
        || others
            .iter()
            .any(|other| edition_tokens_match(word, other) || is_same_stem(word, other))
}

/// "recorded" and "recording".
fn is_same_stem(a: &str, b: &str) -> bool {
    let shared = a.chars().zip(b.chars()).take_while(|(a, b)| a == b).count();
    a.is_ascii() && shared >= 5 && a.len().max(b.len()) - shared <= 3
}

/// The words of a name, and those of each bracket or part after a dash that follows it.
fn parted(name: &str) -> (Vec<String>, Vec<Vec<String>>) {
    let brackets = name
        .char_indices()
        .skip(1)
        .find(|(_, c)| matches!(c, '(' | '['));
    let dash = DASHES.iter().filter_map(|dash| name.find(dash)).min();
    let cut = brackets.map(|(at, _)| at).into_iter().chain(dash).min();
    let (core, rest) = name.split_at(cut.unwrap_or(name.len()));
    let rest = DASHES
        .iter()
        .fold(rest.to_string(), |rest, dash| rest.replace(dash, "("));
    let parts = rest.split(['(', ')', '[', ']']);
    let parts = parts.filter(|part| !part.trim().is_empty());
    (words(core), parts.map(words).collect())
}

/// The words of a part of a name that the other side does not tell.
fn unexplained<'a>(part: &'a [String], others: &'a Said) -> impl Iterator<Item = &'a String> {
    let guest = part.iter().position(|word| GUEST.contains(&word.as_str()));
    let guest = guest.unwrap_or(part.len());
    part.iter().enumerate().filter_map(move |(at, word)| {
        let is_named = at > guest && others.names.contains(word);
        (!is_named && !is_explained(word, &others.facts)).then_some(word)
    })
}

fn is_plain_note(word: &str) -> bool {
    PLAIN_NOTES.contains(&word)
}

/// Whether the row tells what sets this recording apart, like "re-recording" or "French version".
/// The date and place in the note of a concert are left to the album.
fn is_note_told(track: &TrackOccurrence, row: &ClipRow, theirs: &Said, leeway: Leeway) -> bool {
    let note = words(track.recording_note.as_deref().unwrap_or_default());
    let has = |words: &[String], any: &[&str]| words.iter().any(|w| any.contains(&w.as_str()));
    let in_title = parted(&row.title).1.concat();
    let is_other_cut = has(&note, &["radio", "single", "edit"]) && has(&in_title, &["album"]);
    let mut missing = note.iter().filter(|word| {
        (track.variant == TrackVariantKind::Studio || is_edition_word(word))
            && !word.is_empty()
            && !is_plain_note(word)
            && !is_explained(word, &theirs.facts)
            && !leeway.allows(word, &note)
    });
    !is_other_cut && missing.next().is_none()
}

/// Whether the other side tells what follows the name in brackets or after a dash.
fn is_version_told(name: &str, others: &Said, leeway: Leeway) -> bool {
    let (_, rest) = parted(name);
    let said = rest.concat();
    let mut missing = rest.iter().flat_map(|part| unexplained(part, others));
    missing.all(|word| leeway.allows(word, &said))
}

/// Whether the row tells the version that only the recording is named by, like "6/2/79 version".
fn is_recording_told(track: &TrackOccurrence, theirs: &Said) -> bool {
    let is_told_by_title = !parted(&track.title).1.is_empty();
    let (_, rest) = parted(&track.recording_title);
    let said = rest.concat();
    let mut missing = rest.iter().flat_map(|part| unexplained(part, theirs));
    is_told_by_title
        || missing.all(|word| is_plain_note(word) || Leeway::Remaster.allows(word, &said))
}

/// Whether two names are one, and what either adds is known of the other.
fn is_same_name(ours: &str, we: &Said, theirs: &str, they: &Said, leeway: Leeway) -> bool {
    // "Soundtrack" and "Sound Track".
    if words(ours).concat() == words(theirs).concat() {
        return true;
    }
    let (our_core, our_rest) = parted(ours);
    let (their_core, their_rest) = parted(theirs);
    let shared = our_core
        .iter()
        .zip(&their_core)
        .take_while(|(a, b)| a == b)
        .count();
    let (our_tail, their_tail) = (&our_core[shared..], &their_core[shared..]);
    let mut tails = our_tail.iter().chain(their_tail);
    let is_version = |word: &String| is_silent(word) || is_edition_word(word);
    let missing = |tail: &[String], rest: &[Vec<String>], others: &Said| -> Vec<String> {
        let parts = [tail].into_iter().chain(rest.iter().map(Vec::as_slice));
        let missing = parts.flat_map(|part| unexplained(part, others));
        missing.cloned().collect()
    };
    let missing_there = missing(our_tail, &our_rest, they);
    let missing_here = missing(their_tail, &their_rest, we);
    let mut all = missing_there.iter().chain(&missing_here);
    let said = [words(ours), words(theirs)].concat();
    shared > 0
        && (our_tail.is_empty() || their_tail.is_empty())
        && tails.all(is_version)
        && all.all(|word| leeway.allows(word, &said))
        && (leeway != Leeway::Pressing || missing_there.is_empty() || missing_here.is_empty())
}

/// Without " - Single" or " - EP", which Apple adds.
fn album_name(row: &ClipRow) -> &str {
    let album = row.album.as_str();
    let bare = album
        .strip_suffix(" - Single")
        .or(album.strip_suffix(" - EP"));
    bare.unwrap_or(album)
}

/// Everybody the track credits is named by the row, and nobody else is. A barcode allows either
/// of them to leave out guests.
fn is_same_artist(track: &TrackOccurrence, row: &ClipRow, has_barcode: bool) -> bool {
    let mut credited = names(&row.artist);
    let in_title = names(&row.title);
    let mut is_guest = false;
    for artist in &track.credits {
        let mut forms = [&artist.name, &artist.own_name]
            .into_iter()
            .map(|name| names(name));
        let is_named = forms.any(|name| {
            if let Some(at) = position_of(&name, &credited) {
                credited.drain(at..at + name.len());
                return true;
            }
            is_guest && position_of(&name, &in_title).is_some()
        });
        if !(is_named || is_guest && has_barcode) {
            return false;
        }
        is_guest |= words(&artist.join_phrase)
            .iter()
            .any(|word| GUEST.contains(&word.as_str()));
    }
    let titled = words(&track.title);
    let mut others = credited.iter().filter(|word| !word.is_empty());
    !track.credits.is_empty() && (has_barcode || others.all(|word| titled.contains(word)))
}

/// Whether the row names everybody who made the release. The track of a classical one is often
/// credited to the composer alone, which does not tell who plays.
fn is_release_artist_named(track: &TrackOccurrence, row: &ClipRow) -> bool {
    let of_row = [&row.artist].into_iter().chain(&row.album_artist);
    let of_row: Vec<_> = of_row.map(|artist| names(artist)).collect();
    track.release_credits.iter().all(|artist| {
        let mut forms = [&artist.name, &artist.own_name].into_iter();
        is_various(&artist.name)
            || forms.any(|name| {
                let name = names(name);
                of_row.iter().any(|all| position_of(&name, all).is_some())
            })
    })
}

/// The words of a list of names, with an empty one wherever a name can end.
fn names(text: &str) -> Vec<String> {
    let bare = |part: &str| {
        let part = part.trim_matches(|c: char| "()[].,;".contains(c));
        part.to_lowercase()
    };
    let is_joint = |part: &str| {
        let bare = bare(part);
        !part.ends_with([',', ';', ')', ']'])
            && (JOINING.contains(&bare.as_str()) || GUEST.contains(&bare.as_str()))
    };
    let parts: Vec<&str> = text.split_whitespace().collect();
    let mut all = Vec::new();
    for (at, part) in parts.iter().enumerate() {
        // "X Japan" and "Malcolm X" are one name each.
        let has_next = parts.get(at + 1).is_some_and(|next| !is_joint(next));
        if at > 0 && has_next && is_joint(part) {
            all.push(String::new());
        } else if bare(part) != "the" {
            all.extend(words(part));
            all.extend(part.ends_with([',', ';', ')', ']']).then(String::new));
        }
    }
    all.dedup_by(|a, b| a.is_empty() && b.is_empty());
    all
}

/// Where the whole of `name` stands, so that "Prince" is not found in "Prince Royce".
fn position_of(name: &[String], within: &[String]) -> Option<usize> {
    let is_end = |at: Option<&String>| at.is_none_or(|word| word.is_empty());
    let mut starts = 0..(within.len() + 1).saturating_sub(name.len());
    starts.find(|&at| {
        !name.is_empty()
            && within[at..].starts_with(name)
            && is_end(at.checked_sub(1).map(|before| &within[before]))
            && is_end(within.get(at + name.len()))
    })
}

fn is_artist_in_another_script(track: &TrackOccurrence, row: &ClipRow) -> bool {
    is_in_another_script(&credit_text(&track.credits), &row.artist)
}

fn credit_text(credits: &[CreditedArtist]) -> String {
    let parts = credits
        .iter()
        .flat_map(|a| [a.name.as_str(), a.join_phrase.as_str()]);
    parts.collect()
}

fn is_various(artist: &str) -> bool {
    search_text(artist) == "various artists"
}

/// Whether one of them is written in Latin letters alone and the other is not. What the other
/// has in Latin letters is in both.
fn is_in_another_script(a: &str, b: &str) -> bool {
    let is_latin = |text: &str| {
        let folded = fold_latin_ascii(text);
        !folded.chars().any(|c| c.is_alphabetic() && !c.is_ascii())
    };
    let (latin, other) = match (is_latin(a), is_latin(b)) {
        (true, false) => (words(a), words(b)),
        (false, true) => (words(b), words(a)),
        _ => return false,
    };
    let mut kept = other.iter().filter(|word| word.is_ascii());
    kept.all(|word| latin.contains(word))
}

fn row_variant(row: &ClipRow) -> TrackVariantKind {
    classify_track_variant(&row.artist, &row.title, Some(&row.album), None, false)
}

fn is_same_version(track: &TrackOccurrence, row: &ClipRow, has_barcode: bool) -> bool {
    let theirs = row_variant(row);
    theirs == track.variant || theirs == TrackVariantKind::Studio && has_barcode
}

fn is_same_wording(track: &TrackOccurrence, row: &ClipRow) -> bool {
    let both = [row.words, row.album_words];
    match track.is_explicit {
        Some(true) => !both.contains(&Wording::Clean) && both.contains(&Wording::Explicit),
        Some(false) => !both.contains(&Wording::Explicit),
        None => true,
    }
}
