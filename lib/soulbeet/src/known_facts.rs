//! What somebody kept of a song, an album or an artist, to tell whether a row of the catalog can
//! be it.

use shared::metadata::{Album, CatalogAlbum, CatalogArtist, CatalogTrack, Track};
use shared::search_norm::{
    canonical_album_key, canonical_artist_key, canonical_title_key, classify_track_variant,
};

use crate::edition_words::{edition_tokens_match, query_edition_tokens};

/// Catalogs round the length of a song differently.
const DURATION_SLACK_S: u32 = 3;

/// None stands for "not known". A row has to agree with everything that is.
#[derive(Debug, Clone, Copy, Default)]
pub struct KnownFacts<'a> {
    pub artist: Option<&'a str>,
    /// Of the song or the album.
    pub title: Option<&'a str>,
    /// That the song is on.
    pub album: Option<&'a str>,
    pub duration_s: Option<u32>,
}

impl<'a> KnownFacts<'a> {
    pub fn named(artist: Option<&'a str>, title: Option<&'a str>) -> Self {
        let given = |text: Option<&'a str>| text.filter(|text| !text.trim().is_empty());
        Self {
            artist: given(artist),
            title: given(title),
            ..Self::default()
        }
    }

    pub fn of_album(album: &'a Album) -> Self {
        Self::named(Some(&album.artist), Some(&album.title))
    }

    pub fn of_track(track: &'a Track) -> Self {
        Self {
            album: track.album_title.as_deref().filter(|a| !a.trim().is_empty()),
            duration_s: track.duration_secs(),
            ..Self::named(Some(&track.artist), Some(&track.title))
        }
    }

    pub fn fit_artist(&self, artist: &CatalogArtist) -> bool {
        self.fit_credit(&artist.name)
    }

    pub fn fit_album(&self, album: &CatalogAlbum) -> bool {
        self.fit_credit(&album.artist)
            && self
                .title
                .is_none_or(|title| is_same_edition(title, &album.title, album.edition.as_deref()))
    }

    pub fn fit_track(&self, track: &CatalogTrack) -> bool {
        let has_title = self.title.is_none_or(|title| {
            let artist = self.artist.unwrap_or(&track.artist);
            let version = classify_track_variant(artist, title, self.album, None, false);
            canonical_title_key(title) == canonical_title_key(&track.title)
                && version.label() == track.variant_label.as_deref()
        });
        let is_on_album = (self.album.zip(track.album_title.as_deref()))
            .is_none_or(|(known, album)| is_same_edition(known, album, None));
        let is_as_long = (self.duration_s.zip(track.duration_secs))
            .is_none_or(|(known, length)| known.abs_diff(length) <= DURATION_SLACK_S);
        self.fit_credit(&track.artist) && has_title && is_on_album && is_as_long
    }

    fn fit_credit(&self, credit: &str) -> bool {
        self.artist
            .is_none_or(|artist| canonical_artist_key(artist) == canonical_artist_key(credit))
    }
}

/// Whether the album kept as `known` can be the edition called `title`, which `note` tells from
/// the others. The note may say more than the kept title does, but not the title itself.
fn is_same_edition(known: &str, title: &str, note: Option<&str>) -> bool {
    let words = query_edition_tokens(known);
    let own_words = query_edition_tokens(title);
    let note_words = query_edition_tokens(note.unwrap_or_default());
    let has = |words: &[String], word: &String| words.iter().any(|w| edition_tokens_match(w, word));
    canonical_album_key(known) == canonical_album_key(title)
        && words.iter().all(|word| has(&own_words, word) || has(&note_words, word))
        && own_words.iter().all(|word| has(&words, word))
}

#[cfg(test)]
mod tests {
    use super::*;
    use shared::metadata::CatalogProvider;

    fn album(title: &str, edition: Option<&str>) -> CatalogAlbum {
        serde_json::from_value(serde_json::json!({
            "id": "r1", "title": title, "artist": "Nirvana", "edition": edition,
            "provider": CatalogProvider::Musicbrainz,
        }))
        .unwrap()
    }

    fn song(version: Option<&str>, seconds: Option<u32>) -> CatalogTrack {
        serde_json::from_value(serde_json::json!({
            "id": "t1", "title": "One More Time", "artist": "Daft Punk", "album_title": "Discovery",
            "duration_secs": seconds, "variant_label": version,
            "provider": CatalogProvider::Musicbrainz,
        }))
        .unwrap()
    }

    #[test]
    fn an_album_fits_only_as_the_edition_that_was_kept() {
        let kept = |title| KnownFacts::named(Some("NIRVANA"), Some(title));
        assert!(kept("Nevermind").fit_album(&album("Nevermind", None)));
        assert!(kept("Nevermind").fit_album(&album("Nevermind", Some("club edition"))));
        assert!(kept("Nevermind (Deluxe Edition)")
            .fit_album(&album("Nevermind", Some("deluxe edition"))));
        assert!(!kept("Nevermind (Deluxe Edition)").fit_album(&album("Nevermind", None)));
        assert!(!kept("Nevermind").fit_album(&album("Nevermind (Deluxe Edition)", None)));
        assert!(!kept("Bleach").fit_album(&album("Nevermind", None)));
        let other = KnownFacts::named(Some("Tavares"), Some("Nevermind"));
        assert!(!other.fit_album(&album("Nevermind", None)));
        assert!(KnownFacts::default().fit_album(&album("Nevermind", None)));
    }

    #[test]
    fn a_song_fits_only_with_its_version_length_and_album() {
        let kept = KnownFacts {
            album: Some("Discovery"),
            duration_s: Some(320),
            ..KnownFacts::named(Some("Daft Punk"), Some("One More Time"))
        };
        assert!(kept.fit_track(&song(None, Some(321))));
        assert!(kept.fit_track(&song(None, None)));
        assert!(!kept.fit_track(&song(None, Some(480))));
        assert!(!kept.fit_track(&song(Some("Live"), Some(320))));
        let elsewhere = KnownFacts {
            album: Some("Musique Vol. 1"),
            ..kept
        };
        assert!(!elsewhere.fit_track(&song(None, Some(320))));
    }
}
