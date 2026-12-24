use std::collections::{HashMap, HashSet};
use std::rc::Rc;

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
    pub waiting: WaitingSongs,
    choices: Rc<HashMap<String, RowChoices>>,
}

/// A row that holds the room for Drop and Keep as long as its page is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct RowChoices {
    /// Stays known after the song was kept, for the room of the words.
    pub days_left: Option<u32>,
    /// The row was there before its song was known to wait.
    pub late: bool,
}

/// Whether a page knows which of its songs wait for Drop or Keep.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WaitingSongs {
    /// The rows leave the place of the buttons empty until the answer is there.
    Asked,
    /// The list could not be read: a song may wait although nothing says so.
    Unread,
    #[default]
    Known,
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
            ..Default::default()
        }
    }

    /// Wide rows all hold the room for Drop and Keep, so that their columns stand in line.
    pub(super) fn has_choices(&self) -> bool {
        !self.choices.is_empty()
    }

    pub(super) fn choices_of(&self, ids: &[String]) -> Option<RowChoices> {
        ids.iter().find_map(|id| self.choices.get(id)).copied()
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
/// nothing moves after a decision.
pub fn use_album_facts() -> PageFacts {
    PageFacts(use_hook(|| CopyValue::new(Default::default())))
}

#[derive(Clone, Copy, PartialEq)]
pub struct PageFacts(CopyValue<PageMemory>);

#[derive(Default)]
struct PageMemory {
    album_id: String,
    knows: bool,
    choices: Rc<HashMap<String, RowChoices>>,
}

impl PageFacts {
    pub fn of(
        mut self,
        album_id: &str,
        artist: &str,
        songs: &[PlayerTrack],
        waiting: WaitingSongs,
    ) -> AlbumFacts {
        let mut page = self.0.write();
        if page.album_id != album_id {
            *page = PageMemory {
                album_id: album_id.to_string(),
                ..Default::default()
            };
        }
        // Rows that have their buttons do not lose them while the list is read again.
        page.knows |= waiting == WaitingSongs::Known;
        let waiting = if page.knows {
            WaitingSongs::Known
        } else {
            waiting
        };
        let unsure = waiting != WaitingSongs::Known;
        for song in songs.iter().filter(|song| song.waits_for_decision() || unsure) {
            let before = page.choices.get(&song.id).copied();
            let days_left = song.days_remaining.filter(|_| song.waits_for_decision());
            let now = RowChoices {
                days_left: days_left.or(before.and_then(|row| row.days_left)),
                late: before.map_or(!song.waits_for_decision(), |row| row.late),
            };
            if before != Some(now) {
                Rc::make_mut(&mut page.choices).insert(song.id.clone(), now);
            }
        }
        AlbumFacts {
            waiting,
            choices: page.choices.clone(),
            ..AlbumFacts::of(artist, songs)
        }
    }
}

/// The disc and the number that the file of a song says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FileNumber {
    pub disc: Option<u32>,
    pub number: Option<u32>,
}

/// The numbers of the songs of an album, by their ids: the ones of their files, if it has one disc
/// and every song a number of its own. Without them a song has the number of its place.
pub fn numbers_of_files(songs: &[(String, FileNumber)]) -> HashMap<String, u32> {
    let mut taken = HashSet::new();
    let disc = |file: &FileNumber| file.disc.filter(|disc| *disc > 0).unwrap_or(1);
    let one_disc = songs
        .windows(2)
        .all(|two| disc(&two[0].1) == disc(&two[1].1));
    songs
        .iter()
        .map(|(id, file)| {
            let number = file.number.filter(|number| *number > 0 && one_disc)?;
            taken.insert(number).then(|| (id.clone(), number))
        })
        .collect::<Option<_>>()
        .unwrap_or_default()
}

fn said(text: Option<&str>) -> Option<&str> {
    text.map(str::trim).filter(|text| !text.is_empty())
}

/// Facts in a row. No line begins or ends with a dot, and no fact is broken.
#[component]
pub fn FactLine(facts: Vec<String>, #[props(default)] class: String) -> Element {
    rsx! {
        p { class: "{FactGap::Wide.line()} flex-wrap tabular-nums-mono {class}",
            for (at , fact) in facts.into_iter().enumerate() {
                Fact { key: "{at}", gap: FactGap::Wide, "{fact}" }
            }
        }
    }
}

/// The room of the dot between two facts.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum FactGap {
    /// 23 px, in a header.
    Wide,
    /// 16 px, in a row.
    Row,
}

impl FactGap {
    /// The line of the facts. Every one has its dot in front, and the dot of the first one in a line
    /// is cut off with the edge.
    pub(super) fn line(self) -> &'static str {
        match self {
            Self::Wide => "flex -ml-[23px] [clip-path:inset(-4px_-4px_-4px_18px)]",
            Self::Row => "flex -ml-[16px] [clip-path:inset(-4px_-4px_-4px_11px)]",
        }
    }

    fn dot(self) -> &'static str {
        match self {
            Self::Wide => "w-[23px]",
            Self::Row => "w-[16px] text-beet-text-disabled",
        }
    }
}

#[component]
pub(super) fn Fact(
    gap: FactGap,
    /// Is cut short or takes more lines when its line is full.
    #[props(default)]
    shrinks: bool,
    #[props(default)] class: String,
    children: Element,
) -> Element {
    rsx! {
        span {
            class: "inline-flex max-w-full {class}",
            class: if shrinks { "min-w-0" } else { "shrink-0 whitespace-nowrap" },
            span {
                aria_hidden: "true",
                class: "shrink-0 text-center {gap.dot()}",
                "·"
            }
            {children}
        }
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
        p { class: "{FactGap::Wide.line()} flex-wrap items-baseline text-[14px] leading-[20px] text-beet-text-tertiary",
            Fact { gap: FactGap::Wide, shrinks: true, class: "w-full md:w-auto",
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
                Fact { key: "{at}", gap: FactGap::Wide, class: "tabular-nums-mono text-[12px] leading-[18px]", "{fact}" }
            }
        }
    }
}

/// A line of text before its words are there: a grey bar, lower than the line whose place it holds.
pub const LOADING_LINE: &str = "relative w-max max-w-full truncate text-transparent select-none before:content-[''] before:absolute before:inset-x-0 before:inset-y-[3px] before:rounded-[4px] before:bg-beet-surface-high";

/// [`AlbumFactLine`] before the album is there: grey bars in the place of its words.
#[component]
pub fn AlbumFactLineLoading() -> Element {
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
            span { class: "font-semibold {LOADING_LINE}", "{t.library_album_actions()}" }
            span { class: "tabular-nums-mono text-[12px] leading-[18px] {LOADING_LINE}", "{words}" }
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
    fn a_song_has_the_number_of_its_file_only_if_that_is_clear_for_the_whole_album() {
        let numbers = |files: &[(Option<u32>, Option<u32>)]| {
            let songs: Vec<_> = (files.iter().enumerate())
                .map(|(at, (disc, number))| {
                    (
                        at.to_string(),
                        FileNumber {
                            disc: *disc,
                            number: *number,
                        },
                    )
                })
                .collect();
            let numbers = numbers_of_files(&songs);
            (0..files.len())
                .map(|at| numbers.get(&at.to_string()).copied())
                .collect::<Option<Vec<_>>>()
        };
        assert_eq!(
            numbers(&[(Some(1), Some(1)), (None, Some(3)), (Some(0), Some(12))]),
            Some(vec![1, 3, 12])
        );
        assert_eq!(numbers(&[(Some(2), Some(5))]), Some(vec![5]));
        for unclear in [
            [(Some(1), Some(1)), (Some(2), Some(2))],
            [(None, Some(1)), (Some(2), Some(2))],
            [(None, Some(1)), (None, Some(1))],
            [(None, Some(1)), (None, None)],
            [(None, Some(1)), (None, Some(0))],
        ] {
            assert_eq!(numbers(&unclear), None, "{unclear:?}");
        }
        assert!(numbers_of_files(&[]).is_empty());
    }

    #[test]
    fn a_page_remembers_which_rows_had_choices_until_another_album_is_shown() {
        fn page() -> Element {
            let facts = use_album_facts();
            use_context_provider(|| facts);
            rsx! {}
        }
        let mut dom = VirtualDom::new(page);
        dom.rebuild_in_place();
        let facts = |album: &str, waits: &[(&str, Option<u32>)], waiting| {
            let songs: Vec<_> = ["fern", "moth", "ivy"]
                .map(|id| PlayerTrack {
                    id: id.into(),
                    is_discovery: waits.iter().any(|(waits, _)| *waits == id),
                    days_remaining: waits
                        .iter()
                        .find(|(waits, _)| *waits == id)
                        .and_then(|(_, days)| *days),
                    ..Default::default()
                })
                .into();
            dom.in_scope(ScopeId::APP, || {
                consume_context::<PageFacts>().of(album, "Hollow Pines", &songs, waiting)
            })
        };
        let of = |facts: &AlbumFacts, id: &str| facts.choices_of(&[id.to_string()]);
        let row = |days_left, late| Some(RowChoices { days_left, late });

        // Known at once: only the song that waits, and it keeps its room and its words after Keep.
        let known = facts("night", &[("moth", Some(2))], WaitingSongs::Known);
        assert_eq!(
            (of(&known, "moth"), of(&known, "fern")),
            (row(Some(2), false), None)
        );
        let kept = facts("night", &[], WaitingSongs::Known);
        assert!(kept.has_choices());
        assert_eq!(of(&kept, "moth"), row(Some(2), false));
        // The rows do not lose their buttons while the list is read again.
        let again = facts("night", &[], WaitingSongs::Asked);
        assert_eq!(
            (again.waiting, of(&again, "fern")),
            (WaitingSongs::Known, None)
        );

        let other = facts("day", &[], WaitingSongs::Known);
        assert!(!other.has_choices());

        // Known late: every row holds the room from the start.
        let asked = facts("dusk", &[], WaitingSongs::Asked);
        assert_eq!(
            (asked.waiting, of(&asked, "fern")),
            (WaitingSongs::Asked, row(None, true))
        );
        let answered = facts("dusk", &[("moth", Some(1))], WaitingSongs::Known);
        assert_eq!(
            (of(&answered, "moth"), of(&answered, "fern")),
            (row(Some(1), true), row(None, true))
        );

        let unread = facts("dawn", &[("ivy", None)], WaitingSongs::Unread);
        assert_eq!(
            (unread.waiting, of(&unread, "ivy")),
            (WaitingSongs::Unread, row(None, false))
        );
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
