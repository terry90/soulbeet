use itertools::Itertools;

use crate::catalog_track::{CreditedArtist, TrackOccurrence};

/// Apple cuts what is longer.
const MAX_WORDS_CHARS: usize = 200;

/// One request.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ClipLookup {
    /// The songs of the releases with this barcode, leading zeroes and all.
    Barcode(String),
    Words(String),
}

impl ClipLookup {
    fn words(words: &str) -> Option<Self> {
        let words: String = words.split_whitespace().join(" ");
        let words: String = words.chars().take(MAX_WORDS_CHARS).collect();
        (!words.is_empty()).then_some(Self::Words(words))
    }
}

/// What to ask for `tracks`, seen together. The second one only when the first finds no song.
/// `typed` comes first: it serves the whole page of results, however few of its rows are new.
pub fn lookups(tracks: &[TrackOccurrence], typed: Option<&str>) -> Vec<ClipLookup> {
    let Some(first) = tracks.first() else {
        return Vec::new();
    };
    let artist = |credits: &[CreditedArtist]| {
        let first = credits.first();
        first.map(|artist| artist.name.clone()).unwrap_or_default()
    };
    let typed = typed.and_then(ClipLookup::words);
    if tracks.iter().any(|t| t.release_mbid != first.release_mbid) {
        let same_artist = || tracks.iter().map(|t| artist(&t.credits)).all_equal_value();
        let words = typed.or_else(|| ClipLookup::words(&same_artist().ok()?));
        return words.into_iter().collect();
    }
    let named = match tracks {
        [track] => format!("{} {}", artist(&track.credits), track.title),
        _ => format!("{} {}", artist(&first.release_credits), first.release_title),
    };
    let barcode = first.barcode.as_deref().map(str::trim);
    let barcode = barcode.filter(|code| {
        (8..=14).contains(&code.len()) && code.bytes().all(|digit| digit.is_ascii_digit())
    });
    let barcode = barcode.map(|code| ClipLookup::Barcode(code.to_string()));
    typed
        .into_iter()
        .chain(barcode)
        .chain(ClipLookup::words(&named))
        .take(2)
        .collect()
}
