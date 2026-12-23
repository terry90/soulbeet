use dioxus::prelude::*;
use soulbeet_i18n::{use_i18n, Translator};

use crate::{format_duration, PlayerTrack};

/// What the songs of an album have in common. It stands above them once, and their rows show only
/// what differs.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AlbumFacts {
    pub artist: String,
    /// Only if it is known for every song and the same for all.
    pub format: Option<String>,
    /// All songs together, only if the length of each is known.
    pub total_secs: Option<u32>,
    /// One song has an hour or more.
    pub has_hours: bool,
    /// A song waits for Drop or Keep, so every row holds the room for these buttons.
    pub has_choices: bool,
}

impl AlbumFacts {
    pub fn of(artist: &str, songs: &[PlayerTrack]) -> Self {
        let format = songs.first().and_then(|song| said(song.codec_badge.as_deref()));
        let lengths = || songs.iter().map(|song| song.duration_secs.filter(|secs| *secs > 0));
        Self {
            artist: artist.trim().to_string(),
            format: format
                .filter(|_| songs.iter().all(|song| said(song.codec_badge.as_deref()) == format))
                .map(String::from),
            total_secs: lengths().sum::<Option<u32>>().filter(|secs| *secs > 0),
            has_hours: lengths().flatten().any(|secs| secs >= 3600),
            has_choices: songs.iter().any(|song| song.is_discovery),
        }
    }

    /// The artist of a song, if it is not the one of the album.
    pub fn guest<'a>(&self, artist: &'a str) -> Option<&'a str> {
        said(Some(artist)).filter(|artist| artist.to_lowercase() != self.artist.to_lowercase())
    }

    /// The format of a song, if the songs do not have one in common.
    pub fn own_format<'a>(&self, format: Option<&'a str>) -> Option<&'a str> {
        said(format).filter(|_| self.format.is_none())
    }
}

/// [`AlbumFacts`] on a page. The room for Drop and Keep stays until another album is shown, so that
/// the columns do not move after the last decision.
pub fn use_album_facts() -> PageFacts {
    PageFacts(use_hook(|| CopyValue::new(None)))
}

#[derive(Clone, Copy, PartialEq)]
pub struct PageFacts(CopyValue<Option<String>>);

impl PageFacts {
    pub fn of(mut self, album_id: &str, artist: &str, songs: &[PlayerTrack]) -> AlbumFacts {
        let mut facts = AlbumFacts::of(artist, songs);
        if facts.has_choices {
            self.0.set(Some(album_id.to_string()));
        }
        facts.has_choices = self.0.peek().as_deref() == Some(album_id);
        facts
    }
}

fn said(text: Option<&str>) -> Option<&str> {
    text.map(str::trim).filter(|text| !text.is_empty())
}

/// Facts in a row. No line begins or ends with a dot, and no fact is broken.
#[component]
pub fn FactLine(facts: Vec<String>, #[props(default)] class: String) -> Element {
    rsx! {
        p { class: "{FACTS} tabular-nums-mono {class}",
            for (at , fact) in facts.into_iter().enumerate() {
                span { key: "{at}", class: "inline-flex whitespace-nowrap",
                    Dot {}
                    "{fact}"
                }
            }
        }
    }
}

/// Every fact has its dot in front. The dot of the first one in a line is cut off with the edge.
const FACTS: &str = "flex flex-wrap -ml-[23px] [clip-path:inset(-4px_-4px_-4px_18px)]";

#[component]
fn Dot() -> Element {
    rsx! {
        span { aria_hidden: "true", class: "w-[23px] shrink-0 text-center", "·" }
    }
}

fn facts_in_words(t: Translator, year: Option<String>, songs: usize, facts: &AlbumFacts) -> Vec<String> {
    [
        year,
        Some(t.library_track_count_upper(songs as u64)),
        facts.total_secs.map(format_duration),
        facts.format.clone(),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The line under the title of an album: who made it, and what all its songs share. On a phone the
/// artist has a line of its own.
#[component]
pub fn AlbumFactLine(
    year: Option<String>,
    songs: usize,
    facts: AlbumFacts,
    #[props(default)] on_open_artist: Option<EventHandler<()>>,
) -> Element {
    let t = use_i18n();
    let artist = facts.artist.clone();
    rsx! {
        p { class: "{FACTS} items-baseline text-[14px] leading-[20px] text-beet-text-tertiary",
            span { class: "flex w-full md:w-auto max-w-full",
                Dot {}
                if let Some(on_open_artist) = on_open_artist {
                    button {
                        r#type: "button",
                        class: "min-w-0 break-words text-left font-semibold text-beet-text-primary hover:text-beet-leaf-text hover:underline cursor-pointer",
                        onclick: move |_| on_open_artist.call(()),
                        "{artist}"
                    }
                } else {
                    span { class: "min-w-0 break-words font-semibold text-beet-text-primary", "{artist}" }
                }
            }
            for (at , fact) in facts_in_words(t, year, songs, &facts).into_iter().enumerate() {
                span { key: "{at}", class: "inline-flex whitespace-nowrap tabular-nums-mono text-[12px] leading-[18px]",
                    Dot {}
                    "{fact}"
                }
            }
        }
    }
}

/// [`AlbumFactLine`] before the album is there: grey bars in the place of its words.
#[component]
pub fn AlbumFactLineLoading() -> Element {
    const BAR: &str = "w-max max-w-full truncate rounded-[4px] bg-beet-surface-high text-transparent select-none";
    let t = use_i18n();
    let facts = AlbumFacts {
        total_secs: Some(2520),
        format: Some("FLAC 16/44.1".into()),
        ..Default::default()
    };
    let words = facts_in_words(t, Some("2016".into()), 12, &facts).join(" · ");
    rsx! {
        div {
            aria_hidden: "true",
            class: "flex flex-col md:flex-row md:items-baseline gap-x-[8px] text-[14px] leading-[20px]",
            span { class: "font-semibold {BAR}", "{t.library_album_actions()}" }
            span { class: "tabular-nums-mono text-[12px] leading-[18px] {BAR}", "{words}" }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(artist: &str, format: Option<&str>, secs: Option<u32>) -> PlayerTrack {
        PlayerTrack {
            artist: artist.into(),
            codec_badge: format.map(String::from),
            duration_secs: secs,
            ..Default::default()
        }
    }

    #[test]
    fn a_format_is_shared_only_when_every_song_is_known_to_have_it() {
        let format = |formats: &[Option<&str>]| {
            let songs: Vec<_> = formats.iter().map(|f| song("Hollow Pines", *f, Some(60))).collect();
            AlbumFacts::of("Hollow Pines", &songs).format
        };
        assert_eq!(format(&[Some("FLAC 24/96"), Some("FLAC 24/96")]).as_deref(), Some("FLAC 24/96"));
        assert_eq!(format(&[Some("FLAC 24/96"), Some("FLAC 16/44.1")]), None);
        // The file name says FLAC, nobody says how precise it is.
        assert_eq!(format(&[Some("FLAC 24/96"), Some("FLAC")]), None);
        assert_eq!(format(&[Some("FLAC 24/96"), None]), None);
        assert_eq!(format(&[None, Some("FLAC 24/96")]), None);
        assert_eq!(format(&[Some(" "), Some(" ")]), None);
        assert_eq!(format(&[]), None);
    }

    #[test]
    fn a_row_shows_its_format_only_when_the_header_does_not() {
        let uniform = AlbumFacts::of("A", &[song("A", Some("FLAC"), None), song("A", Some("FLAC"), None)]);
        assert_eq!(uniform.own_format(Some("FLAC")), None);
        let partial = AlbumFacts::of("A", &[song("A", Some("FLAC"), None), song("A", None, None)]);
        assert_eq!(partial.own_format(Some("FLAC")), Some("FLAC"));
        assert_eq!(partial.own_format(None), None);
    }

    #[test]
    fn only_another_artist_is_named_beside_a_song() {
        let facts = AlbumFacts::of(" Hollow Pines ", &[]);
        assert_eq!(facts.guest("Hollow Pines"), None);
        assert_eq!(facts.guest("hollow pines "), None);
        assert_eq!(facts.guest("  "), None);
        assert_eq!(facts.guest("Hollow Pines feat. Ada Wren"), Some("Hollow Pines feat. Ada Wren"));
        assert_eq!(AlbumFacts::of("Various Artists", &[]).guest("Hollow Pines"), Some("Hollow Pines"));
    }

    #[test]
    fn the_length_of_an_album_is_said_only_when_no_song_is_missing_in_it() {
        let facts = |lengths: &[Option<u32>]| {
            let songs: Vec<_> = lengths.iter().map(|secs| song("A", None, *secs)).collect();
            AlbumFacts::of("A", &songs)
        };
        assert_eq!(facts(&[Some(252), Some(227)]).total_secs, Some(479));
        assert_eq!(facts(&[Some(252), None]).total_secs, None);
        assert_eq!(facts(&[Some(252), Some(0)]).total_secs, None);
        assert_eq!(facts(&[]).total_secs, None);
        assert!(!facts(&[Some(3599)]).has_hours);
        assert!(facts(&[Some(3600), None]).has_hours);
    }

    #[test]
    fn a_missing_fact_leaves_no_dot_and_every_line_cuts_its_first_one_off() {
        let html = dioxus_ssr::render_element(rsx! {
            AlbumFactLine {
                songs: 4,
                facts: AlbumFacts::of("Hollow Pines", &[song("Hollow Pines", Some("FLAC 24/96"), None)]),
            }
        });
        let text: String = html.split('<').filter_map(|part| part.split_once('>')).map(|(_, text)| text).collect();
        assert_eq!(text, "·Hollow Pines·4 TRACKS·FLAC 24/96", "{html}");
        assert_eq!(html.matches("w-[23px]").count(), 3, "{html}");
        assert!(html.contains("-ml-[23px] [clip-path:"), "{html}");
    }
}
