//! Which of the rows that hold the typed words come first, and which are the same song.
//!
//! The points add up on the scale of a natural logarithm: a row that is e times further down the
//! list of the best known has one point less. So 5 points for a typed title put it before a song
//! that is up to 150 times better known and only has the words somewhere.

use std::collections::{HashMap, HashSet};

use shared::search_norm::{
    base_song_title_key, canonical_artist_key, canonical_title_key, fold_search_text,
    is_edition_only_qualifier, is_karaoke_album_title, is_karaoke_or_tribute_artist, search_text,
    TrackVariantKind,
};

use super::asked::{is_version_word, Asked, Left, Typed};
use crate::release_rules::PrimaryType;

const TITLE_AND_ARTIST: f64 = 7.0;
const TITLE_AND_PART_OF_ARTIST: f64 = 6.0;
const TITLE: f64 = 5.0;
const ARTIST: f64 = 5.0;
const ARTIST_AND_PART_OF_TITLE: f64 = 3.0;
/// Words that only the name of the album has.
const ALBUM_WORDS: f64 = -1.0;
/// For each word that neither of them has: one of an alias, of another album, or of nothing.
const OTHER_WORD: f64 = -3.0;
/// Puts the version that was asked for before better known ones.
const VERSION: f64 = 14.0;
const UNOFFICIAL: f64 = -2.0;

/// A credited artist, prepared by `search_text`.
#[derive(Debug, Clone, Default)]
pub struct Name {
    pub own: String,
    pub credited: String,
}

#[derive(Debug, Clone)]
pub struct Song {
    pub id: i64,
    /// Equal for the same artist, so that namesakes stay apart.
    pub artist: Option<i64>,
    pub names: Vec<Name>,
    pub credit: String,
    pub title: String,
    pub note: Option<String>,
    pub variant: TrackVariantKind,
    pub is_official: bool,
    /// The album it is shown with.
    pub album: Option<String>,
    pub edition: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Album {
    pub id: i64,
    pub names: Vec<Name>,
    pub credit: String,
    pub title: String,
    pub primary: PrimaryType,
    /// Its secondary types.
    pub kinds: Vec<String>,
    pub is_official: bool,
}

/// How a row stands to a version in the typed words, like "live".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Version {
    /// None is in them besides what title and artist account for.
    NotAsked,
    Found,
    Missing,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Fit {
    pub score: f64,
    /// Everything that was typed is the title, the artist or what tells the version.
    pub is_exact: bool,
    /// Typed words that are in neither of them.
    pub left: Vec<String>,
    pub version: Version,
}

/// A row that is worth showing.
#[derive(Debug, Clone, PartialEq)]
pub struct Pick {
    pub id: i64,
    pub fit: Fit,
}

fn prominence(id: i64) -> f64 {
    -(id.max(1) as f64).ln()
}

fn take_names(left: &mut Left, names: &[Name]) -> Typed {
    let mut best = Typed::None;
    for name in names {
        let mut own = left.clone();
        let of_own = own.take(&name.own);
        let of_credited = left.take(&name.credited);
        if of_own > of_credited {
            *left = own;
        }
        best = best.max(of_own).max(of_credited);
    }
    best
}

/// The words of `text` that are not in `base`.
fn beyond(text: &str, base: &str) -> String {
    let mut base: Vec<&str> = base.split(' ').collect();
    let more = text.split(' ').filter(|word| {
        let at = base.iter().position(|known| known == word);
        at.map(|at| base.swap_remove(at)).is_none()
    });
    more.collect::<Vec<_>>().join(" ")
}

fn word_points(title: Typed, artist: Typed) -> f64 {
    match (title, artist) {
        (Typed::Whole, Typed::Whole) => TITLE_AND_ARTIST,
        (Typed::Whole, Typed::Partly) => TITLE_AND_PART_OF_ARTIST,
        (Typed::Whole, Typed::None) => TITLE,
        (Typed::None, Typed::Whole) => ARTIST,
        (Typed::Partly, Typed::Whole) => ARTIST_AND_PART_OF_TITLE,
        _ => 0.0,
    }
}

/// What the words left over say once title and artist have theirs. The better of the two orders:
/// a word can be in both.
fn best_reading<'a>(
    asked: &'a Asked,
    title: &str,
    names: &[Name],
    rest: impl Fn(Left<'a>, Typed, Typed) -> Option<Fit>,
) -> Option<Fit> {
    let mut left = asked.left();
    let of_title = left.take(title);
    let of_artist = take_names(&mut left, names);
    let title_first = rest(left, of_title, of_artist);

    let mut left = asked.left();
    let of_artist = take_names(&mut left, names);
    let of_title = left.take(title);
    let artist_first = rest(left, of_title, of_artist);
    match (title_first, artist_first) {
        (Some(one), Some(other)) if other.score > one.score => Some(other),
        (one, other) => one.or(other),
    }
}

fn is_exact(left: &Left, title: Typed, artist: Typed) -> bool {
    let is_whole = title == Typed::Whole || artist == Typed::Whole && title == Typed::None;
    left.count() == 0 && is_whole
}

/// `asks` before the row accounted for the words it has for its version, `left` after.
fn version(asks: bool, left: &Left) -> Version {
    match (asks, left.asks_for_version()) {
        (false, _) => Version::NotAsked,
        (true, false) => Version::Found,
        (true, true) => Version::Missing,
    }
}

fn owned(left: Left) -> Vec<String> {
    left.words.into_iter().map(str::to_string).collect()
}

/// What an unasked version costs. A remix can be the one everybody knows.
fn unasked(variant: TrackVariantKind) -> f64 {
    match variant {
        TrackVariantKind::Studio => 0.0,
        TrackVariantKind::Remix => -2.0,
        TrackVariantKind::Live | TrackVariantKind::Acoustic => -5.0,
        TrackVariantKind::Demo | TrackVariantKind::Instrumental | TrackVariantKind::Karaoke => -6.0,
    }
}

/// None for a karaoke or tribute recording that nobody asked for.
pub fn fit_song(asked: &Asked, song: &Song) -> Option<Fit> {
    let base = search_text(&base_song_title_key(&song.title));
    let qualifier = beyond(&search_text(&song.title), &base);
    let note = search_text(song.note.as_deref().unwrap_or_default());
    let albums = [&song.album, &song.edition].map(|title| title.as_deref().map(search_text));

    best_reading(asked, &base, &song.names, |mut left, title, artist| {
        let intent = left.intent();
        let is_asked_kind = song.variant != TrackVariantKind::Studio && intent.allows(song.variant);
        if song.variant == TrackVariantKind::Karaoke && !is_asked_kind && artist != Typed::Whole {
            return None;
        }
        let asks = left.asks_for_version();
        if is_asked_kind {
            left.take_version();
        }
        left.take(&qualifier);
        left.take(&note);
        let version = version(asks, &left);
        let is_exact = is_exact(&left, title, artist);
        let mut after_album = left.clone();
        albums.iter().flatten().for_each(|album| {
            after_album.take(album);
        });
        let others = after_album.count();
        let of_album = if others < left.count() {
            ALBUM_WORDS
        } else {
            0.0
        };
        let score = word_points(title, artist)
            + of_album
            + OTHER_WORD * others as f64
            + if song.is_official { 0.0 } else { UNOFFICIAL }
            + prominence(song.id);
        Some(Fit {
            score,
            is_exact,
            left: owned(left),
            version,
        })
    })
}

/// None for a karaoke or tribute album that nobody asked for.
pub fn fit_album(asked: &Asked, album: &Album) -> Option<Fit> {
    let base = search_text(&canonical_title_key(&album.title));
    let qualifier = beyond(&search_text(&album.title), &base);
    let is = |kind: &str| album.kinds.iter().any(|own| own == kind);
    let is_karaoke = is_karaoke_or_tribute_artist(&album.credit)
        || is_karaoke_album_title(&fold_search_text(&album.title));

    best_reading(asked, &base, &album.names, |mut left, title, artist| {
        let intent = left.intent();
        let is_asked_kind = intent.live && is("Live")
            || intent.remix && is("Remix")
            || intent.demo && is("Demo")
            || is_karaoke && (intent.karaoke || intent.cover);
        if is_karaoke && !is_asked_kind && artist != Typed::Whole {
            return None;
        }
        let asks = left.asks_for_version();
        if is_asked_kind {
            left.take_version();
        }
        left.take(&qualifier);
        // The album has a word of an edition somewhere, which is no miss.
        let others = left.words.iter().filter(|word| !is_version_word(word));
        let score = word_points(title, artist)
            + OTHER_WORD * others.count() as f64
            + if album.is_official { 0.0 } else { UNOFFICIAL }
            + prominence(album.id);
        Some(Fit {
            score,
            is_exact: is_exact(&left, title, artist),
            version: version(asks, &left),
            left: owned(left),
        })
    })
}

/// What an album that is no plain one costs when its kind was not asked for.
fn unasked_kind(album: &Album) -> f64 {
    let is_soundtrack = album.kinds.iter().any(|kind| kind == "Soundtrack");
    match (album.primary, album.kinds.len()) {
        (PrimaryType::Album, 0) => 0.0,
        (PrimaryType::Album, 1) if is_soundtrack => -0.5,
        (PrimaryType::Album, _) => -2.0,
        (PrimaryType::SingleOrEp, _) => -1.5,
        (PrimaryType::Other, _) => -3.0,
    }
}

/// Adds what the version counts for, and puts the best first.
///
/// "Live Forever" asks for no live version while a song of that name is at least as good a
/// reading as "Forever" played live.
fn weigh_versions(picks: &mut [Pick], unasked: impl Fn(i64) -> f64) {
    let best = |is_wanted: &dyn Fn(&Fit) -> bool| {
        let scores = picks.iter().filter(|pick| is_wanted(&pick.fit));
        scores.map(|pick| pick.fit.score).max_by(f64::total_cmp)
    };
    let as_name = best(&|fit| fit.version == Version::NotAsked && fit.is_exact);
    let as_version = best(&|fit| fit.version != Version::NotAsked);
    let is_asked = match (as_name, as_version) {
        (Some(as_name), Some(as_version)) => as_version > as_name,
        (None, as_version) => as_version.is_some(),
        _ => false,
    };
    for pick in picks.iter_mut() {
        if !is_asked {
            pick.fit.version = Version::NotAsked;
        }
        pick.fit.score += match pick.fit.version {
            Version::Found => VERSION,
            _ => unasked(pick.id),
        };
    }
    best_first(picks);
}

fn best_first(picks: &mut [Pick]) {
    picks.sort_by(|a, b| b.fit.score.total_cmp(&a.fit.score).then(a.id.cmp(&b.id)));
}

pub fn select_albums(asked: &Asked, albums: &[Album], limit: usize) -> Vec<Pick> {
    let by_id: HashMap<i64, &Album> = albums.iter().map(|album| (album.id, album)).collect();
    let fits = by_id.values().filter_map(|album| {
        Some(Pick {
            id: album.id,
            fit: fit_album(asked, album)?,
        })
    });
    let mut picks: Vec<Pick> = fits.collect();
    weigh_versions(&mut picks, |id| unasked_kind(by_id[&id]));
    picks.truncate(limit);
    picks
}

/// The song and its artist, whatever the version.
fn song_key(song: &Song) -> (Option<i64>, String, String) {
    let artist = canonical_artist_key(&song.credit);
    (song.artist, artist, base_song_title_key(&song.title))
}

/// What tells a version from the others of the same song. Empty for the plain studio one,
/// remastered or not.
fn version_key(song: &Song) -> String {
    let note = fold_search_text(song.note.as_deref().unwrap_or_default());
    let note = Some(note).filter(|note| !note.is_empty() && !is_edition_only_qualifier(note));
    let title = beyond(
        &canonical_title_key(&song.title),
        &base_song_title_key(&song.title),
    );
    match song.variant {
        TrackVariantKind::Studio => format!("{title}|{}", note.unwrap_or_default()),
        // Two concerts can have the same note, or none.
        kind => format!(
            "{kind:?}|{title}|{}|{:?}",
            note.unwrap_or_default(),
            song.album
        ),
    }
    .trim_matches('|')
    .to_string()
}

/// The best row of each version of each song. Further versions of a song that nobody asked for
/// follow after all the songs.
pub fn select_songs(asked: &Asked, songs: &[Song], limit: usize) -> Vec<Pick> {
    let by_id: HashMap<i64, &Song> = songs.iter().map(|song| (song.id, song)).collect();
    let fits = by_id.values().filter_map(|song| {
        Some(Pick {
            id: song.id,
            fit: fit_song(asked, song)?,
        })
    });
    let mut picks: Vec<Pick> = fits.collect();
    weigh_versions(&mut picks, |id| unasked(by_id[&id].variant));

    // However well known, a concert or a demo stays below its own studio version.
    let mut studio: HashMap<_, f64> = HashMap::new();
    for pick in &picks {
        let song = by_id[&pick.id];
        if song.variant == TrackVariantKind::Studio {
            studio.entry(song_key(song)).or_insert(pick.fit.score);
        }
    }
    for pick in &mut picks {
        let song = by_id[&pick.id];
        let may_lead = matches!(
            song.variant,
            TrackVariantKind::Studio | TrackVariantKind::Remix
        ) || pick.fit.version == Version::Found;
        if let Some(best) = studio.get(&song_key(song)).filter(|_| !may_lead) {
            pick.fit.score = pick.fit.score.min(best - 0.1);
        }
    }
    best_first(&mut picks);
    let rows = picks.into_iter().map(|pick| {
        let is_asked_for = pick.fit.version == Version::Found;
        (by_id[&pick.id], is_asked_for, pick)
    });
    fold(rows, limit)
}

/// The best known songs, for a list that nobody typed words for.
pub fn top_songs(songs: &[Song], limit: usize) -> Vec<i64> {
    fold(songs.iter().map(|song| (song, false, song.id)), limit)
}

/// `rows` come best first, each with whether its version was asked for.
fn fold<'a, T>(rows: impl Iterator<Item = (&'a Song, bool, T)>, limit: usize) -> Vec<T> {
    let mut seen_songs = HashSet::new();
    let mut seen_versions = HashSet::new();
    let (mut first, mut further) = (Vec::new(), Vec::new());
    for (song, is_asked_for, row) in rows {
        let key = song_key(song);
        if !seen_versions.insert((key.clone(), version_key(song))) {
            continue;
        }
        if seen_songs.insert(key) || is_asked_for {
            first.push(row);
        } else {
            further.push(row);
        }
    }
    first.extend(further);
    first.truncate(limit);
    first
}
