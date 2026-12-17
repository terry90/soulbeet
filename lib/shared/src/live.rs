//! Evidence of a live performance for Discovery. An artist's name or a verb
//! in the song title ("Live Forever", "They Live in You") is not a version.

/// MusicBrainz release-group secondary types are exact, untranslated labels.
pub fn is_live_release_type(name: &str) -> bool {
    name.trim().eq_ignore_ascii_case("live")
}

pub fn is_live_recording(title: &str, album: Option<&str>, path: Option<&str>) -> bool {
    marked(title, false)
        || album.is_some_and(|name| marked(name, true))
        || path.is_some_and(|path| is_live_file(path, ""))
}

/// Soulseek paths can include disc subdirectories and use either separator.
/// Check the actual filename too, as the displayed title can be the query.
pub fn is_live_file(path: &str, artist: &str) -> bool {
    let mut parts = path.rsplit(['/', '\\']);
    let filename = parts.next().unwrap_or_default();
    let stem = filename.rsplit_once('.').map_or(filename, |(stem, _)| stem);
    marked(stem, false)
        || parts.any(|part| !part.trim().eq_ignore_ascii_case(artist.trim()) && marked(part, true))
}

fn marked(name: &str, album: bool) -> bool {
    // Keep word boundaries. In particular, "Alive", "Olive", and "Lively"
    // must not match, even when followed by a venue or date.
    let lower = name.to_lowercase();
    if !["live", "unplugged", "concert", "vivo"]
        .into_iter()
        .any(|key| lower.contains(key))
    {
        return false;
    }
    let words: Vec<_> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect();
    if words.contains(&"unplugged")
        || words.windows(2).any(|pair| {
            matches!(
                pair,
                ["recorded", "live"]
                    | [
                        "live",
                        "at" | "from" | "à" | "session" | "sessions" | "version" | "recording"
                    ]
                    | ["in", "concert"]
                    | ["en" | "ao", "vivo"]
            )
        })
    {
        return true;
    }

    let is_year = |w: &str| {
        w.len() == 4
            && w.bytes().all(|b| b.is_ascii_digit())
            && (w.starts_with("19") || w.starts_with("20"))
    };
    let live_label = |text: &str| {
        let mut words = text
            .split(|c: char| !c.is_alphanumeric())
            .filter(|s| !s.is_empty());
        words.next() == Some("live")
            && match words.next() {
                None | Some("in" | "on" | "acoustic" | "remastered" | "performance") => true,
                Some(date) => date.len() == 4 && date.bytes().all(|b| b.is_ascii_digit()),
            }
    };
    if (album && (live_label(&lower) || lower.trim_start().starts_with("live:")))
        || (words.starts_with(&["live", "in"]) && words[2..].iter().any(|w| is_year(w)))
    {
        return true;
    }
    // Album folders often include the artist or year before the release
    // name, with no punctuation separating it from "Live in ...".
    if album
        && words.windows(3).any(|w| {
            matches!(w, [prefix, "live", "in"] if !matches!(*prefix, "they" | "we" | "i" | "you" | "to"))
        })
    {
        return true;
    }
    // A standalone version label can be bracketed or follow a separator,
    // including punctuation in remote file names and Unicode album titles.
    for (i, ch) in lower.char_indices() {
        let rest = &lower[i + ch.len_utf8()..];
        match ch {
            '(' | '[' | '{' => {
                let qualifier = rest.split([')', ']', '}']).next().unwrap_or_default();
                if live_label(qualifier) || qualifier.split_whitespace().next_back() == Some("live")
                {
                    return true;
                }
            }
            '-' | '–' | '—' | '_' | ':' if live_label(rest) => return true,
            _ => {}
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn performance_labels_are_independent_of_case_and_audio_format() {
        for title in [
            "The Song (LIVE)",
            "The Song [live]",
            "The Song – Live",
            "The Song - Live in Paris",
            "The Song (Acoustic Live) - Remastered",
            "The Song (Live, 1982)",
            "The Song — Unplugged",
            "The Song (Ao Vivo)",
            "The Song (Live à l’Olympia)",
            "The Song (LIVE À L'OLYMPIA)",
            "The Song [Live on Radio 1]",
            "The Song - Live at Wembley",
            "Live in Tokyo (1975)",
            "The Song - Live (Remastered)",
        ] {
            assert!(is_live_recording(title, None, None), "{title}");
        }
        for album in [
            "Live at Leeds",
            "Live in Paris",
            "LIVE À L'OLYMPIA",
            "Band Live in New York",
            "MTV Unplugged",
            "In Concert",
            "Live 1994",
        ] {
            assert!(is_live_recording("Song", Some(album), None), "{album}");
        }
        for path in [
            r"Music\Band\Live in Tokyo\CD 2\Song.flac",
            "Artist/In Concert/Disc 2/Track.mp3",
            "Artist/Album/Track-Live.flac",
            "Music/Live/Band/Albums/Track.ogg",
            "Music/2007 Band Live in Tokyo/Track.ogg",
        ] {
            assert!(is_live_recording("Song", None, Some(path)), "{path}");
        }
        assert!(is_live_release_type(" Live "));
        assert!(!is_live_release_type("Remix"));
    }

    #[test]
    fn ordinary_names_are_not_performance_labels() {
        for title in [
            "Stayin' Alive",
            "Live Forever",
            "Live and Let Die",
            "They Live in You",
            "Alive at Last",
            "Lively",
            "Long Live",
            "A Song (Acoustic)",
            "A Song (Remix)",
            "A Song (Demo)",
            "A Song (Karaoke)",
            "The Unpluggedness",
            "A Song (Live and Let Die)",
            "Live Well",
            "I Live in the Moment",
        ] {
            assert!(!is_live_recording(title, Some(title), None), "{title}");
        }
        for title in [
            "Live in Peace",
            "Live in the Moment",
            "People Live in Houses",
            "Still Live in Me",
            "Can't Live in Fear",
            "Only Live in Dreams",
        ] {
            assert!(!is_live_recording(title, None, None), "{title}");
        }
        assert!(!is_live_file(
            r"Music\Live\Throwing Copper\03 - Live - I Alone.flac",
            "Live"
        ));
        assert!(!is_live_file(
            "Artist/Alive in the World/01 - Live Forever.flac",
            "Artist"
        ));
    }
}
