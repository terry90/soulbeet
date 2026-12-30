//! Which of the rows that hold the typed words come first, and which are the same song.
//!
//! The points add up on the scale of a natural logarithm: a row that is e times further down the
//! list of the best known has one point less. So 5 points for a title that was typed out put it
//! before a song that is up to 150 times better known and only has the words somewhere.

use std::collections::{HashMap, HashSet};

use itertools::Itertools;
use shared::search_norm::{
    base_song_title_key, canonical_artist_key, canonical_title_key, fold_search_text,
    is_edition_only_qualifier, is_karaoke_album_title, is_karaoke_or_tribute_artist, search_text,
    TrackVariantKind,
};

use super::asked::{is_version_word, names_version, Asked, Left, Typed};
use super::files::Id;
use super::schema::Mbid;
use crate::release_rules::PrimaryType;

const TITLE_AND_ARTIST: f64 = 10.0;
const TITLE_AND_PART_OF_ARTIST: f64 = 8.0;
/// One of them is all that was typed.
const JUST_ONE: f64 = 8.0;
const TITLE: f64 = 5.0;
const ARTIST: f64 = 5.0;
const ARTIST_AND_PART_OF_TITLE: f64 = 3.0;
/// For each word that only the name of the album has.
const ALBUM_WORD: f64 = -2.0;
/// For each word that neither of them has: one of an alias, of another album, or of nothing.
const OTHER_WORD: f64 = -3.0;
/// A "radio edit" or a "rough mix" that nobody asked for.
const OTHER_MIX: f64 = -1.0;
/// "Fire (In the Sky)" when "fire" was typed. One that is four times better known still leads.
const WITHOUT_ADDITION: f64 = -1.3;
/// "One Day" when "day one" was typed.
const OTHER_ORDER: f64 = -3.0;
/// The last word was taken for the start of a longer one.
const UNFINISHED: f64 = -3.0;
/// Nothing starts with the letter or two that were typed last. Such rows are found without them.
const NOT_STARTED: f64 = -6.0;
/// Puts the version that was asked for before better known ones.
const VERSION: f64 = 14.0;
const UNOFFICIAL: f64 = -2.0;

/// What a credited artist can be typed as, prepared by `search_text`: his own name, the one in
/// the credit, and an alias if that is what was typed.
#[derive(Debug, Clone, Default)]
pub struct Name(pub Vec<String>);

#[derive(Debug, Clone)]
pub struct Song {
    pub id: Id,
    pub mbid: Mbid,
    /// Its place among all songs, the best known first.
    pub place: i64,
    /// Of the artist who is named first, so that namesakes stay apart.
    pub artist: Option<Mbid>,
    pub names: Vec<Name>,
    pub credit: String,
    pub title: String,
    pub note: Option<String>,
    pub variant: TrackVariantKind,
    pub is_official: bool,
    /// The track of its file that it is shown with, None for one on no release.
    pub home: Option<i64>,
    /// The album of its home, None until that is looked up.
    pub album: Option<String>,
    pub edition: Option<String>,
}

impl Song {
    /// The standard studio recording, remastered or not, which is no "radio edit" and is on a
    /// release that is no bootleg.
    pub fn is_plain(&self) -> bool {
        self.variant == TrackVariantKind::Studio
            && self.is_official
            && self.home.is_some()
            && !Title::of_song(&self.title).has_other_mix()
    }

    /// Nobody plays on it who does not on `other`.
    fn has_only_artists_of(&self, other: &Song) -> bool {
        let is_on_other = |name: &Name| {
            let mut names = other.names.iter();
            names.any(|known| known.0.first() == name.0.first())
        };
        self.names.iter().all(is_on_other)
    }

    /// The words of its plain recording: the title without the version, and the first artist.
    pub fn plain_text(&self) -> String {
        let artist = self.names.first().and_then(|name| name.0.first());
        let title = search_text(&base_song_title_key(&self.title));
        std::iter::once(&title).chain(artist).join(" ")
    }

    /// The album was not looked up, and may be what the words are from that title and artist lack.
    fn is_unread(&self) -> bool {
        self.home.is_some() && self.album.is_none()
    }

    /// The words of its title and its artists.
    pub fn text(&self) -> String {
        text_of(&self.names, &self.title)
    }
}

fn text_of(names: &[Name], title: &str) -> String {
    let names = names.iter().flat_map(|name| name.0.iter().cloned());
    std::iter::once(search_text(title)).chain(names).join(" ")
}

#[derive(Debug, Clone)]
pub struct Album {
    pub id: Id,
    pub mbid: Mbid,
    pub names: Vec<Name>,
    pub credit: String,
    pub title: String,
    pub primary: PrimaryType,
    /// Its secondary types.
    pub kinds: Vec<String>,
    pub main_edition: Id,
    /// Whether the main edition is no bootleg, None until that is looked up.
    pub is_official: Option<bool>,
}

impl Album {
    /// The words of its title and its artists.
    pub fn text(&self) -> String {
        text_of(&self.names, &self.title)
    }
}

/// What the typed words are to a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reading {
    /// Only a part of its title or its artist, or more than both.
    Part,
    /// All of its title, perhaps with a part of the artist.
    Title,
    /// All of its artist.
    Artist,
    TitleAndArtist,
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
    pub reading: Reading,
    /// Typed words that are in neither of them.
    pub left: Vec<String>,
    pub version: Version,
    /// The last word was only the start of one of its own.
    pub is_completed: bool,
}

/// A row that is worth showing.
#[derive(Debug, Clone, PartialEq)]
pub struct Pick {
    pub id: Id,
    pub mbid: Mbid,
    pub fit: Fit,
}

impl Fit {
    /// Everything that was typed is the title, the artist or what tells the version.
    pub fn is_exact(&self) -> bool {
        self.reading != Reading::Part
    }
}

impl Pick {
    pub fn of_artist((id, mbid): (Id, Mbid), points: f64, reading: Reading) -> Self {
        let fit = Fit {
            score: points + prominence(id.row),
            reading,
            left: Vec::new(),
            version: Version::NotAsked,
            is_completed: false,
        };
        Self { id, mbid, fit }
    }
}

fn prominence(place: i64) -> f64 {
    -(place.max(1) as f64).ln()
}

/// A title in the words of `search_text`.
pub struct Title {
    /// "dont fear" of "(Don't Fear) The Reaper", which people leave out.
    lead: String,
    main: String,
    /// "a deal with god" of "Running Up That Hill (A Deal With God)", which people leave out too.
    addition: String,
    /// "remastered 2009".
    qualifier: String,
}

impl Title {
    /// `base` leaves out what tells the version or the edition.
    fn new(title: &str, base: fn(&str) -> String) -> Self {
        let in_brackets = title.trim_start().strip_prefix('(');
        let split = in_brackets.and_then(|rest| rest.split_once(')'));
        let (lead, main) = split
            .map(|(lead, main)| (search_text(lead), search_text(&base(main))))
            .filter(|(_, main)| !main.is_empty())
            .unwrap_or_else(|| (String::new(), search_text(&base(title))));
        let qualifier = beyond(&beyond(&search_text(title), &lead), &main);
        let short = before_brackets(split.map_or(title, |(_, main)| main));
        let short = short.map(|short| search_text(&base(short)));
        let parted = short.map(|short| (beyond(&main, &short), short));
        // "(long version)" and "(remixes)" are no part of the name.
        let is_version = |word: &str| is_version_word(word) || word.starts_with("remix");
        let is_name = |text: &str| !text.is_empty() && !text.split(' ').any(is_version);
        let parted = parted.filter(|(addition, short)| is_name(addition) && !short.is_empty());
        let (addition, main) = parted.unwrap_or_else(|| (String::new(), main));
        Self {
            lead,
            main,
            addition,
            qualifier,
        }
    }

    pub fn of_song(title: &str) -> Self {
        Self::new(title, base_song_title_key)
    }

    pub fn of_album(title: &str) -> Self {
        Self::new(title, canonical_title_key)
    }

    /// "(radio edit)" or "(original mix)".
    fn has_other_mix(&self) -> bool {
        self.qualifier.split(' ').any(names_version)
    }

    pub fn take(&self, left: &mut Left) -> Typed {
        let of_main = left.take(&self.main);
        let of_lead = left.take(&self.lead);
        let of_addition = left.take(&self.addition);
        of_main.max(of_lead.max(of_addition).min(Typed::Partly))
    }
}

/// "Fire" of "Fire (In the Sky) [live]". None when it ends without brackets.
fn before_brackets(title: &str) -> Option<&str> {
    let (short, mut rest) = title.split_at(title.find(['(', '['])?);
    while !rest.is_empty() {
        let end = if rest.starts_with('(') { ')' } else { ']' };
        let in_brackets = rest.strip_prefix(['(', '['])?;
        rest = in_brackets.split_once(end)?.1.trim_start();
    }
    Some(short)
}

fn take_names(left: &mut Left, names: &[Name]) -> Typed {
    let mut best = Typed::None;
    for Name(forms) in names {
        let taken = forms.iter().map(|form| {
            let mut left = left.clone();
            (left.take(form), left)
        });
        // The first of equals.
        if let Some((typed, after)) = taken.rev().max_by_key(|(typed, _)| *typed) {
            *left = after;
            best = best.max(typed);
        }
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

/// Whether one of `names`, or all of them together, is the artist who is wanted.
fn is_wanted(asked: &Asked, names: &[Name], credit: &str) -> bool {
    let mut names = names.iter().flat_map(|name| &name.0);
    names.any(|name| asked.may_be_by(name)) || asked.may_be_by(&search_text(credit))
}

fn word_points(title: Typed, artist: Typed, reading: Reading) -> f64 {
    match (title, artist) {
        (Typed::Whole, Typed::Whole) => TITLE_AND_ARTIST,
        (Typed::Whole, Typed::Partly) => TITLE_AND_PART_OF_ARTIST,
        _ if reading != Reading::Part => JUST_ONE,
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
    title: &Title,
    names: &[Name],
    rest: impl Fn(Left<'a>, Typed, Typed) -> Option<Fit>,
) -> Option<Fit> {
    let mut left = asked.left();
    let of_title = title.take(&mut left);
    let of_artist = take_names(&mut left, names);
    let title_first = rest(left, of_title, of_artist);

    let mut left = asked.left();
    let of_artist = take_names(&mut left, names);
    let of_title = title.take(&mut left);
    let artist_first = rest(left, of_title, of_artist);
    match (title_first, artist_first) {
        (Some(one), Some(other)) if other.score > one.score => Some(other),
        (one, other) => one.or(other),
    }
}

/// What the last word and the order of the title count for.
fn typing_points(asked: &Asked, title: &Title, of_title: Typed, left: &Left) -> f64 {
    let is_reordered = of_title == Typed::Whole && !asked.has_in_order(&title.main);
    let of_order = if is_reordered { OTHER_ORDER } else { 0.0 };
    let lacks_addition = !title.addition.is_empty() && !asked.has_in_order(&title.addition);
    let is_short = of_title == Typed::Whole && lacks_addition;
    let of_addition = if is_short { WITHOUT_ADDITION } else { 0.0 };
    let of_last_word = match (left.is_completed, left.has_short_open()) {
        (true, _) => UNFINISHED,
        (false, true) => NOT_STARTED,
        _ => 0.0,
    };
    of_order + of_addition + of_last_word
}

fn reading(left: &Left, title: Typed, artist: Typed) -> Reading {
    match (title, artist) {
        _ if left.count() > 0 => Reading::Part,
        (Typed::Whole, Typed::Whole) => Reading::TitleAndArtist,
        (Typed::Whole, _) => Reading::Title,
        (Typed::None, Typed::Whole) => Reading::Artist,
        _ => Reading::Part,
    }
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
        TrackVariantKind::Live | TrackVariantKind::Acoustic => -4.5,
        TrackVariantKind::Demo | TrackVariantKind::Instrumental | TrackVariantKind::Karaoke => -6.0,
    }
}

/// None for one by another artist than was asked for, and for a karaoke or tribute recording that
/// nobody asked for.
pub fn fit_song(asked: &Asked, song: &Song) -> Option<Fit> {
    if !is_wanted(asked, &song.names, &song.credit) {
        return None;
    }
    let title = Title::of_song(&song.title);
    let note = search_text(song.note.as_deref().unwrap_or_default());
    let albums = [&song.album, &song.edition].map(|title| title.as_deref().map(search_text));
    let is_studio = song.variant == TrackVariantKind::Studio;
    let is_karaoke = song.variant == TrackVariantKind::Karaoke;
    let is_other_mix = is_studio && title.has_other_mix();

    best_reading(
        asked,
        &title,
        &song.names,
        |mut left, of_title, of_artist| {
            // The act may have the word in its name.
            let is_asked_karaoke = is_karaoke && asked.left().intent().karaoke;
            let is_asked_kind =
                !is_studio && (left.intent().allows(song.variant) || is_asked_karaoke);
            if is_karaoke && !is_asked_kind && of_artist != Typed::Whole {
                return None;
            }
            let asks = left.asks_for_version() || is_asked_karaoke;
            if is_asked_kind {
                left.take_version();
            }
            left.take(&title.qualifier);
            left.take(&note);
            let reading = reading(&left, of_title, of_artist);
            let mut after_album = left.clone();
            albums.iter().flatten().for_each(|album| {
                after_album.take(album);
            });
            if song.is_unread() {
                after_album.take_all();
            }
            let others = after_album.count();
            let score = word_points(of_title, of_artist, reading)
                + ALBUM_WORD * (left.count() - others) as f64
                + OTHER_WORD * others as f64
                + if is_other_mix && !asks {
                    OTHER_MIX
                } else {
                    0.0
                }
                + typing_points(asked, &title, of_title, &after_album)
                + if song.is_official { 0.0 } else { UNOFFICIAL }
                + prominence(song.place);
            Some(Fit {
                score,
                reading,
                version: version(asks, &left),
                is_completed: left.is_completed,
                left: owned(left),
            })
        },
    )
}

/// None for one by another artist than was asked for, and for a karaoke or tribute album that
/// nobody asked for.
pub fn fit_album(asked: &Asked, album: &Album) -> Option<Fit> {
    if !is_wanted(asked, &album.names, &album.credit) {
        return None;
    }
    let title = Title::of_album(&album.title);
    let is = |kind: &str| album.kinds.iter().any(|own| own == kind);
    let is_karaoke = is_karaoke_or_tribute_artist(&album.credit)
        || is_karaoke_album_title(&fold_search_text(&album.title));

    best_reading(
        asked,
        &title,
        &album.names,
        |mut left, of_title, of_artist| {
            let intent = left.intent();
            let is_asked_karaoke = is_karaoke && asked.left().intent().karaoke;
            let is_asked_kind = intent.live && is("Live")
                || intent.remix && is("Remix")
                || intent.demo && is("Demo")
                || is_asked_karaoke;
            if is_karaoke && !is_asked_kind && of_artist != Typed::Whole {
                return None;
            }
            let asks = left.asks_for_version() || is_asked_karaoke;
            if is_asked_kind {
                left.take_version();
            }
            left.take(&title.qualifier);
            let reading = reading(&left, of_title, of_artist);
            let score = word_points(of_title, of_artist, reading)
                + OTHER_WORD * left.count() as f64
                + typing_points(asked, &title, of_title, &left)
                + if album.is_official == Some(false) {
                    UNOFFICIAL
                } else {
                    0.0
                }
                + prominence(album.id.row);
            Some(Fit {
                score,
                reading,
                version: version(asks, &left),
                is_completed: left.is_completed,
                left: owned(left),
            })
        },
    )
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
fn weigh_versions(picks: &mut [Pick], unasked: impl Fn(Id) -> f64) {
    let best = |is_wanted: &dyn Fn(&Fit) -> bool| {
        let scores = picks.iter().filter(|pick| is_wanted(&pick.fit));
        scores.map(|pick| pick.fit.score).max_by(f64::total_cmp)
    };
    let as_name = best(&|fit| fit.version == Version::NotAsked && fit.is_exact());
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

pub fn best_first(picks: &mut [Pick]) {
    picks.sort_by(|a, b| b.fit.score.total_cmp(&a.fit.score).then(a.id.cmp(&b.id)));
}

pub fn select_albums(asked: &Asked, albums: &[Album], limit: usize) -> Vec<Pick> {
    let by_id: HashMap<Id, &Album> = albums.iter().map(|album| (album.id, album)).collect();
    let fits = by_id.values().filter_map(|album| {
        Some(Pick {
            id: album.id,
            mbid: album.mbid,
            fit: fit_album(asked, album)?,
        })
    });
    let mut picks: Vec<Pick> = fits.collect();
    weigh_versions(&mut picks, |id| unasked_kind(by_id[&id]));
    picks.truncate(limit);
    picks
}

/// The song and its artist, whatever the version.
fn song_key(song: &Song) -> (Option<Mbid>, String, String) {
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
            "{kind:?}|{title}|{}|{:?}|{:?}",
            note.unwrap_or_default(),
            song.album,
            song.is_unread().then_some(song.id)
        ),
    }
    .trim_matches('|')
    .to_string()
}

/// The best row of each version of each song. Further versions of a song that nobody asked for
/// follow after all the songs.
pub fn select_songs(asked: &Asked, songs: &[Song], limit: usize) -> Vec<Pick> {
    let by_id: HashMap<Id, &Song> = songs.iter().map(|song| (song.id, song)).collect();
    let fits = by_id.values().filter_map(|song| {
        Some(Pick {
            id: song.id,
            mbid: song.mbid,
            fit: fit_song(asked, song)?,
        })
    });
    let mut picks: Vec<Pick> = fits.collect();
    weigh_versions(&mut picks, |id| unasked(by_id[&id].variant));

    let overtaken = plain_first(&mut picks, &by_id);
    let rows = picks.into_iter().map(|pick| {
        let due = match pick.fit.version {
            _ if overtaken.contains(&pick.id) => Due::Always,
            Version::Found => Due::EachVersion,
            _ => Due::OnePerSong,
        };
        (by_id[&pick.id], due, pick)
    });
    fold(rows, limit)
}

/// The songs of `picks` whose album has to be looked up to tell how good they are, or which of
/// two concerts it is.
pub fn unread_songs(picks: &[Pick], songs: &[Song]) -> Vec<Id> {
    let left: HashMap<Id, bool> = (picks.iter())
        .map(|pick| (pick.id, !pick.fit.left.is_empty()))
        .collect();
    let matters = |song: &&Song| {
        let has_left = left.get(&song.id);
        has_left.is_some_and(|has_left| *has_left || song.variant != TrackVariantKind::Studio)
    };
    let unread = songs.iter().filter(|song| song.is_unread());
    unread.filter(matters).map(|song| song.id).collect()
}

/// Puts the plain recording of a song right before the version that would lead, however much
/// better known that is, unless it was asked for or has more of the typed words. Returns the
/// versions that were overtaken.
fn plain_first(picks: &mut [Pick], by_id: &HashMap<Id, &Song>) -> HashSet<Id> {
    // `picks` are best first, so that is the first of each song. None once its place is settled.
    let mut leaders: HashMap<_, Option<Pick>> = HashMap::new();
    let mut overtaken = HashSet::new();
    for pick in picks.iter_mut() {
        let song = by_id[&pick.id];
        let is_plain = song.is_plain();
        let leader = leaders
            .entry((song.artist, base_song_title_key(&song.title)))
            .or_insert_with(|| {
                let may_be_overtaken = !is_plain && pick.fit.version != Version::Found;
                may_be_overtaken.then(|| pick.clone())
            });
        let first = leader.take_if(|leader| {
            is_plain
                && song.has_only_artists_of(by_id[&leader.id])
                && pick.fit.left.len() <= leader.fit.left.len()
        });
        if let Some(first) = first {
            pick.fit.score = first.fit.score.next_up();
            overtaken.insert(first.id);
        }
    }
    best_first(picks);
    overtaken
}

/// The best known songs, for a list that nobody typed words for.
pub fn top_songs(songs: &[Song], limit: usize) -> Vec<Id> {
    let rows = songs.iter().map(|song| (song, Due::OnePerSong, song.id));
    fold(rows, limit)
}

/// Whether a row is shown when better ones of the same song are.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Due {
    /// After all the songs, if it is another version.
    OnePerSong,
    /// Where it stands, if it is another version.
    EachVersion,
    Always,
}

/// `rows` come best first.
fn fold<'a, T>(rows: impl Iterator<Item = (&'a Song, Due, T)>, limit: usize) -> Vec<T> {
    let mut seen_songs = HashSet::new();
    let mut seen_versions = HashSet::new();
    let (mut first, mut further) = (Vec::new(), Vec::new());
    for (song, due, row) in rows {
        if first.len() == limit {
            break;
        }
        let key = song_key(song);
        let is_other = seen_versions.insert((key.clone(), version_key(song)));
        if !is_other && due != Due::Always {
            continue;
        }
        if seen_songs.insert(key) || due != Due::OnePerSong {
            first.push(row);
        } else {
            further.push(row);
        }
    }
    first.extend(further);
    first.truncate(limit);
    first
}

#[cfg(test)]
mod tests {
    use shared::search_norm::classify_track_variant;

    use super::*;

    fn names(credit: &str) -> Vec<Name> {
        let name = |name: &str| Name(vec![search_text(name)]);
        credit.split(" & ").map(name).collect()
    }

    fn full(row: i64) -> Id {
        Id { row, file: 0 }
    }

    /// Known by `id`, on the album `album`.
    fn song(id: i64, credit: &str, title: &str, album: &str) -> Song {
        Song {
            id: full(id),
            mbid: (id as u128).to_be_bytes(),
            place: id,
            artist: Some(credit.bytes().map(u128::from).sum::<u128>().to_be_bytes()),
            names: names(credit),
            credit: credit.to_string(),
            title: title.to_string(),
            note: None,
            variant: classify_track_variant(credit, title, Some(album), None, false),
            is_official: true,
            home: Some(id),
            album: Some(album.to_string()),
            edition: None,
        }
    }

    fn album(id: i64, credit: &str, title: &str, primary: PrimaryType) -> Album {
        Album {
            id: full(id),
            mbid: (id as u128).to_be_bytes(),
            names: names(credit),
            credit: credit.to_string(),
            title: title.to_string(),
            primary,
            kinds: Vec::new(),
            main_edition: full(id),
            is_official: Some(true),
        }
    }

    fn order(query: &str, songs: &[Song]) -> Vec<i64> {
        let picks = select_songs(&Asked::new(query).unwrap(), songs, 20);
        picks.into_iter().map(|pick| pick.id.row).collect()
    }

    fn album_order(query: &str, albums: &[Album]) -> Vec<i64> {
        let picks = select_albums(&Asked::new(query).unwrap(), albums, 20);
        picks.into_iter().map(|pick| pick.id.row).collect()
    }

    #[test]
    fn a_title_counts_as_typed_without_what_stands_in_brackets_before_it() {
        let songs = [
            song(
                300,
                "Blue Öyster Cult",
                "(Don’t Fear) The Reaper",
                "Agents of Fortune",
            ),
            song(
                30_000,
                "The Chainsmokers & Amy Shark",
                "The Reaper",
                "World War Joy",
            ),
        ];
        assert_eq!(order("the reaper", &songs), [300, 30_000]);
        assert_eq!(order("dont fear the reaper", &songs)[0], 300);
        assert_eq!(order("chainsmokers the reaper", &songs)[0], 30_000);
    }

    #[test]
    fn a_title_counts_as_typed_without_what_stands_in_brackets_after_it() {
        let songs = [
            song(
                100,
                "Kate Bush",
                "Running Up That Hill (A Deal With God)",
                "Hounds of Love",
            ),
            song(
                26_000,
                "Placebo",
                "Running Up That Hill",
                "Sleeping With Ghosts",
            ),
        ];
        assert_eq!(order("running up that hill", &songs), [100, 26_000]);
        assert_eq!(
            order("running up that hill a deal with god", &songs)[0],
            100
        );
        assert_eq!(order("placebo running up that hill", &songs)[0], 26_000);
        // The title itself comes first among songs that are about as well known.
        let songs = [
            song(1_000, "One", "Fire (In the Sky) (live)", "Album"),
            song(1_100, "Two", "Fire (In the Sky)", "Album"),
            song(1_500, "Three", "Fire", "Album"),
        ];
        assert_eq!(order("fire", &songs), [1_500, 1_100, 1_000]);
        let albums = [
            album(100, "One", "Fire (In the Sky)", PrimaryType::Album),
            album(1_000, "Two", "Fire", PrimaryType::Album),
        ];
        assert_eq!(album_order("fire", &albums), [100, 1_000]);
        // Remixes are no part of the name either.
        let albums = [
            album(
                100,
                "OMI",
                "Cheerleader (Felix Jaehn remix)",
                PrimaryType::SingleOrEp,
            ),
            album(200, "OMI", "Cheerleader (Remixes)", PrimaryType::SingleOrEp),
        ];
        assert_eq!(album_order("omi cheerleader", &albums), [100, 200]);
    }

    #[test]
    fn brackets_inside_a_title_are_a_part_of_it() {
        let songs = [
            song(100, "One", "Fire (and) Rain", "Album"),
            song(150, "Two", "Fire (Walk) (With) Me", "Album"),
            song(20_000, "Three", "Fire", "Album"),
        ];
        assert_eq!(order("fire", &songs)[0], 20_000);
    }

    #[test]
    fn another_version_in_brackets_stays_behind_the_songs_of_that_name() {
        let songs = [
            song(10, "One", "Fire", "Album"),
            song(20, "One", "Fire (long version)", "Album"),
            song(20_000, "Two", "Fire", "Album"),
        ];
        assert_eq!(order("fire", &songs), [10, 20_000, 20]);
    }

    #[test]
    fn a_title_that_was_typed_out_comes_before_one_that_needs_the_album() {
        let songs = [
            song(200_000, "Danheim & Gealdýr", "Ragnarök", "Eptir Ragnarök"),
            song(500_000, "Gealdýr", "Eptir Ragnarök", "Eptir Ragnarök"),
        ];
        assert_eq!(order("gealdyr eptir ragnarok", &songs), [500_000, 200_000]);
        let songs = [
            song(5, "Nirvana", "Come as You Are", "Nevermind"),
            song(400, "Dennis Lloyd", "Nevermind", "Nevermind"),
        ];
        assert_eq!(order("nevermind", &songs)[0], 400);
        assert_eq!(order("come as you are nevermind", &songs)[0], 5);
    }

    #[test]
    fn a_word_of_a_title_is_no_version_and_no_artist() {
        let songs = [
            song(900, "Oasis", "Live Forever", "Definitely Maybe"),
            song(20_000, "Forever", "Live", "Live"),
            song(3_000, "KRS-One", "Forever (live)", "Live Album"),
        ];
        let found = select_songs(&Asked::new("live forever").unwrap(), &songs, 5);
        assert_eq!(found[0].id, full(900));
        assert_eq!(found[0].fit.version, Version::NotAsked);
        let songs = [
            song(90, "Sam Smith", "Stay With Me", "In the Lonely Hour"),
            song(4_000, "Me", "Stay With", "Stay"),
        ];
        assert_eq!(order("stay with me", &songs), [90, 4_000]);
    }

    #[test]
    fn the_plain_recording_comes_before_its_other_mixes_unless_they_are_asked_for() {
        let songs = [
            song(1_000, "Metallica", "Enter Sandman (rough mix)", "Metallica"),
            song(1_500, "Metallica", "Enter Sandman", "Metallica"),
            song(400, "Metallica", "Enter Sandman (live)", "S&M"),
        ];
        assert_eq!(order("enter sandman", &songs), [1_500, 1_000, 400]);
        assert_eq!(order("enter sandman live", &songs)[0], 400);
        assert_eq!(order("metallica enter sandman rough mix", &songs)[0], 1_000);
    }

    #[test]
    fn the_plain_recording_leads_and_the_version_everybody_knows_comes_right_after() {
        let songs = [
            song(2, "Imany", "Don’t Be So Shy (Filatov remix)", "Megahits"),
            song(3, "Imany", "Don’t Be So Shy (Other remix)", "Megahits"),
            song(9_000, "Somebody", "Don’t Be So Shy", "Album"),
            song(90_000, "Imany", "Don’t Be So Shy", "The Wrong Kind of War"),
        ];
        assert_eq!(order("dont be so shy", &songs), [90_000, 2, 9_000, 3]);
        assert_eq!(order("imany dont be so shy remix", &songs)[..2], [2, 3]);
        assert_eq!(order("dont be so shy filatov", &songs)[0], 2);
        let songs = [
            song(10, "Faithless", "Insomnia (radio edit)", "Insomnia"),
            song(4_000, "Faithless", "Insomnia", "Reverence"),
        ];
        assert_eq!(order("insomnia", &songs), [4_000, 10]);
        assert_eq!(order("insomnia radio edit", &songs)[0], 10);
        let mut with_guest = song(400, "Mike", "Ibiza", "Ibiza (The Remixes)");
        with_guest.names.extend(names("Bonnie"));
        let songs = [
            song(5, "Mike", "Ibiza (SeeB remix)", "At Night, Alone."),
            with_guest,
            song(500, "Mike", "Ibiza (radio edit)", "Ibiza (The Remixes)"),
            song(600, "Mike", "Ibiza", "Chillax"),
        ];
        assert_eq!(order("mike ibiza", &songs)[..2], [600, 5]);
    }

    #[test]
    fn a_live_version_a_hundred_times_better_known_comes_before_a_cover() {
        let songs = [
            song(600, "Prince", "Purple Rain (live)", "Purple Rain"),
            song(20_000, "Somebody", "Purple Rain", "Covers"),
            song(80_000, "An Orchestra", "Purple Rain", "Covers"),
        ];
        assert_eq!(order("purple rain", &songs), [20_000, 600, 80_000]);
    }

    #[test]
    fn a_bootleg_that_does_not_say_so_is_not_the_plain_recording() {
        let mut bootleg = song(700_000, "Nirvana", "Hurt", "Paradiso");
        bootleg.is_official = false;
        let songs = [song(50, "Nirvana", "Hurt (live)", "Unplugged"), bootleg];
        assert_eq!(order("hurt", &songs), [50, 700_000]);
    }

    #[test]
    fn one_song_is_listed_once_per_version_and_others_never_disappear() {
        let mut namesake = song(700, "Nirvana", "Lithium", "Other");
        namesake.artist = Some([1; 16]);
        let songs = [
            song(10, "Nirvana", "Lithium", "Nevermind"),
            song(500, "Nirvana", "Lithium (remastered 2011)", "Nevermind"),
            song(600, "Nirvana", "Lithium (live)", "One"),
            song(610, "Nirvana", "Lithium (live)", "Two"),
            song(620, "Nirvana", "Lithium (Butch remix)", "Three"),
            song(630, "Nirvana", "Lithium (Vig remix)", "Three"),
            song(800, "The Polyphonic Spree", "Lithium", "Wait"),
            namesake,
        ];
        assert_eq!(order("lithium", &songs), [10, 700, 800, 620, 630, 600, 610]);
    }

    #[test]
    fn a_word_as_it_was_typed_comes_before_a_longer_one() {
        let songs = [
            song(200, "Adele", "Hello", "25"),
            song(2_000, "The Haunted", "Hell", "Unseen"),
        ];
        assert_eq!(order("hell", &songs), [2_000, 200]);
        assert_eq!(order("hel", &songs), [200, 2_000]);
    }

    #[test]
    fn a_title_in_the_typed_order_comes_before_the_same_words_in_another() {
        let songs = [
            song(1_000, "Björk", "One Day", "Debut"),
            song(3_000, "Hans Zimmer", "Day One", "Interstellar"),
        ];
        assert_eq!(order("day one", &songs), [3_000, 1_000]);
        assert_eq!(order("day one hans zimmer", &songs)[0], 3_000);
        let songs = [
            song(5, "You & Me", "You & I", "One"),
            song(50, "Me", "You", "Two"),
        ];
        assert_eq!(order("you and i", &songs)[0], 5);
    }

    #[test]
    fn letters_that_start_nothing_in_a_row_count_against_it() {
        let songs = [
            song(300, "Can", "Vitamin C", "Ege Bamyası"),
            song(200_000, "Somebody", "Can Go", "Album"),
        ];
        assert_eq!(order("can go", &songs)[0], 200_000);
        assert_eq!(order("can vi", &songs)[0], 300);
    }

    #[test]
    fn an_alias_counts_as_the_name_of_an_artist() {
        let mut known_as = song(3_000, "P!nk", "So What", "Funhouse");
        known_as.names[0].0.push("pink".to_string());
        let songs = [song(700, "Pink Navel", "So What", "Track"), known_as];
        assert_eq!(order("pink so what", &songs)[0], 3_000);
    }

    #[test]
    fn karaoke_is_only_there_for_who_asks() {
        let songs = [
            song(10, "Queen", "Bohemian Rhapsody", "A Night at the Opera"),
            song(
                20,
                "ProSource Karaoke",
                "Bohemian Rhapsody (karaoke version)",
                "Karaoke",
            ),
        ];
        assert_eq!(order("bohemian rhapsody", &songs), [10]);
        assert_eq!(order("bohemian rhapsody karaoke", &songs)[0], 20);
    }

    #[test]
    fn a_number_that_is_a_title_beats_the_album_everyone_knows() {
        let albums = [
            album(
                40,
                "The Smashing Pumpkins",
                "Siamese Dream",
                PrimaryType::Album,
            ),
            album(
                2_000,
                "The Smashing Pumpkins",
                "1979",
                PrimaryType::SingleOrEp,
            ),
        ];
        assert_eq!(album_order("1979 smashing pumpkins", &albums)[0], 2_000);
        assert_eq!(album_order("smashing pumpkins", &albums)[0], 40);
    }
}
