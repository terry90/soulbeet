use crate::Translator;

impl Translator {
    /// In what a match differs from the files, as one sentence, from the names the importer has
    /// for it. Names without a word of their own are left out.
    pub fn match_difference<N: AsRef<str>>(self, names: &[N]) -> Option<String> {
        let words: Vec<&str> = [
            (
                self.downloads_match_field_title(),
                &["title", "track_title"][..],
            ),
            (
                self.downloads_match_field_artist(),
                &["artist", "track_artist"],
            ),
            (self.downloads_match_field_album(), &["album"]),
            (self.downloads_match_field_year(), &["year"]),
            (
                self.downloads_match_field_track_list(),
                &["tracks", "missing tracks", "unmatched tracks"],
            ),
            (
                self.downloads_match_field_length(),
                &["length", "track_length"],
            ),
            (
                self.downloads_match_field_track_number(),
                &["index", "track_index"],
            ),
            (self.downloads_match_field_format(), &["media"]),
        ]
        .into_iter()
        .filter(|(_, known)| names.iter().any(|name| known.contains(&name.as_ref())))
        .map(|(word, _)| word)
        .collect();
        let fields = match words[..] {
            [] => return None,
            [only] => only.to_string(),
            [ref first @ .., last] => self.downloads_match_fields(first.join(", "), last),
        };
        Some(capitalized(
            &self.downloads_match_differs(words.len() as u64, fields),
        ))
    }
}

fn capitalized(sentence: &str) -> String {
    let mut rest = sentence.chars();
    match rest.next() {
        Some(first) => first.to_uppercase().chain(rest).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Locale;

    fn said(locale: Locale, names: &[&str]) -> Option<String> {
        Translator(locale).match_difference(names)
    }

    #[test]
    fn what_differs_is_one_sentence_in_a_fixed_order() {
        let en = |names: &[&str]| said(Locale::En, names);
        assert_eq!(en(&["year"]).as_deref(), Some("Year differs"));
        assert_eq!(
            en(&["missing tracks", "album"]).as_deref(),
            Some("Album and track list differ")
        );
        assert_eq!(
            en(&["media", "index", "length", "tracks", "year", "album", "artist", "title"])
                .as_deref(),
            Some("Title, artist, album, year, track list, length, track number and format differ")
        );
    }

    #[test]
    fn extra_and_missing_tracks_are_the_track_list_and_said_once() {
        assert_eq!(
            said(
                Locale::En,
                &["tracks", "unmatched tracks", "missing tracks"]
            )
            .as_deref(),
            Some("Track list differs")
        );
        assert_eq!(
            said(Locale::En, &["length", "track_length"]).as_deref(),
            Some("Length differs")
        );
    }

    #[test]
    fn names_without_a_word_of_their_own_are_left_out() {
        assert_eq!(said(Locale::En, &["source", "id", "mediums"]), None);
        assert_eq!(said(Locale::En, &[]), None);
        assert_eq!(
            said(Locale::En, &["label", "artist"]).as_deref(),
            Some("Artist differs")
        );
    }

    #[test]
    fn every_language_says_it_its_own_way() {
        let names = ["missing tracks", "year"];
        for (locale, sentence) in [
            (Locale::De, "Abweichend: Jahr und Titelliste"),
            (Locale::Fr, "Différences : année et liste des titres"),
            (Locale::Es, "Diferencias: año y lista de canciones"),
            (Locale::Ru, "Отличаются: год и список треков"),
        ] {
            assert_eq!(said(locale, &names).as_deref(), Some(sentence));
        }
        assert_eq!(
            said(Locale::Ru, &["year"]).as_deref(),
            Some("Отличается: год")
        );
    }
}
