use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;

use crate::{
    format_duration, AlbumFacts, IconCheck, IconClock, IconCloudOff, IconHeart, IconPause,
    IconStar, IconThumbsDown, TrackIndex, TrackRowState,
};

/// A song on the page of its album: from edge to edge of the card above it, with its number where
/// the cover of the card starts and its dots where the inside of the card ends.
const ROW: &str = "@container relative rounded-[8px] border";
const INSIDE: &str = "flex items-center min-h-[54px] px-[14px] md:px-[24px] py-[6px]";
/// A row narrower than 480 px has a second line for what a wide one shows in columns.
const COLUMN: &str = "hidden @min-[480px]:flex items-center justify-end shrink-0 mr-[24px]";

/// The heart and the dots. In a narrow row their icons stand 8 px from the right end of the target.
pub(super) const ALBUM_ROW_BUTTON: &str = "w-[44px] h-[44px] pl-[20px] pr-[8px] @min-[480px]:w-[32px] @min-[480px]:h-[32px] @min-[480px]:px-0 rounded-[8px]";

fn length_width(has_hours: bool) -> &'static str {
    if has_hours { "w-[52px]" } else { "w-[44px]" }
}

#[component]
pub(super) fn AlbumRow(
    facts: AlbumFacts,
    number: Option<u32>,
    title: String,
    artist: String,
    format: Option<String>,
    duration_secs: Option<u32>,
    rating: u8,
    is_playing: bool,
    /// The song of the player, also while it is paused.
    is_current: bool,
    is_offline_cached: bool,
    is_unavailable: bool,
    /// A Discovery song that leaves soon.
    leaves: Option<String>,
    can_play: bool,
    on_play: EventHandler<()>,
    on_artist_click: Option<EventHandler<String>>,
    /// What the listener decides about the song: its heart, or Drop and Keep.
    choice: Element,
    menu: Element,
) -> Element {
    let t = use_i18n();
    let is_current = is_current || is_playing;
    let guest = facts.guest(&artist).map(String::from);
    let format = facts.own_format(format.as_deref()).map(String::from);
    let length = duration_secs.filter(|secs| *secs > 0).map(format_duration);
    let number = number.unwrap_or_default();

    let label = if is_unavailable {
        t.track_row_not_cached_number_aria(number, &title, &artist)
    } else if is_playing {
        t.track_row_now_playing_number_aria(number, &title, &artist)
    } else if is_current {
        t.track_row_paused_number_aria(number, &title, &artist)
    } else {
        t.track_row_play_number_aria(number, &title, &artist)
    };
    let surface = if is_unavailable {
        "opacity-50 border-transparent"
    } else if is_current {
        "bg-beet-surface-low border-beet-leaf-solid/25 hover:bg-beet-surface-high/60"
    } else {
        "border-transparent hover:bg-beet-surface-low"
    };
    let has_line_when_wide = guest.is_some() || format.is_some() || leaves.is_some();
    let facts_below = [length.is_some(), rating > 0 || is_unavailable, leaves.is_some(), format.is_some(), guest.is_some()];
    let dot_after = |at: usize| facts_below[at + 1..].contains(&true);

    rsx! {
        div {
            role: "listitem",
            aria_current: is_current.then_some("true"),
            aria_disabled: if is_unavailable { "true" } else { "false" },
            class: "{ROW} {surface} transition-[background-color,border-color,opacity] duration-150",
            div { class: INSIDE,
                div { class: "relative flex items-center gap-[12px] flex-1 min-w-0 self-stretch mr-[12px] @min-[480px]:mr-[24px]",
                    button {
                        r#type: "button",
                        disabled: !can_play,
                        aria_label: "{label}",
                        title: if is_unavailable { t.track_row_not_cached_offline().to_string() } else { title.clone() },
                        class: "absolute inset-0 -left-[6px] rounded-[6px]",
                        class: if can_play { "cursor-pointer" } else { "cursor-not-allowed" },
                        onclick: move |_| on_play.call(()),
                    }
                    span { class: "relative pointer-events-none w-[24px] shrink-0 flex items-center", aria_hidden: "true",
                        if is_playing {
                            PlayingBars {}
                        } else if is_current {
                            IconPause { size: 14, filled: true, class: "text-beet-leaf-text" }
                        } else {
                            TrackIndex { number, on_margin: true }
                        }
                    }
                    div { class: "relative pointer-events-none flex-1 min-w-0",
                        div { class: "flex items-center gap-[6px] min-w-0",
                            span {
                                aria_hidden: "true",
                                class: "min-w-0 text-[15px] leading-[20px] font-semibold truncate",
                                class: if !has_line_when_wide { "@min-[480px]:whitespace-normal @min-[480px]:line-clamp-2" },
                                class: if is_current { "text-beet-leaf-text" } else { "text-beet-text-primary" },
                                "{title}"
                            }
                            if is_offline_cached {
                                span {
                                    role: "img",
                                    title: t.player_available_offline(),
                                    aria_label: t.player_available_offline(),
                                    class: "pointer-events-auto w-[6px] h-[6px] rounded-full bg-beet-leaf-glow shrink-0",
                                }
                            }
                        }
                        div {
                            class: "flex flex-wrap @min-[480px]:flex-nowrap gap-x-[6px] mt-[2px] text-[13px] leading-[18px] text-beet-text-secondary",
                            class: if !has_line_when_wide { "@min-[480px]:hidden" },
                            if let Some(length) = &length {
                                Fact { only_narrow: true, dot: dot_after(0),
                                    span { class: "tabular-nums-mono text-[12px] text-beet-text-tertiary", "{length}" }
                                }
                            }
                            if is_unavailable {
                                Fact { only_narrow: true, dot: dot_after(1),
                                    IconCloudOff { size: 16 }
                                }
                            } else if rating > 0 {
                                Fact { only_narrow: true, dot: dot_after(1),
                                    span {
                                        role: "img",
                                        aria_label: t.track_row_rated_stars_title(rating),
                                        class: "inline-flex items-center gap-[4px] tabular-nums-mono text-[12px] font-semibold text-beet-gold",
                                        IconStar { size: 11, filled: true }
                                        "{rating}"
                                    }
                                }
                            }
                            if let Some(leaves) = &leaves {
                                Fact { dot: dot_after(2),
                                    span {
                                        title: t.track_row_temp_discovery_tooltip(leaves),
                                        class: "inline-flex items-center gap-[4px] tabular-nums-mono text-[12px] font-semibold text-beet-gold",
                                        IconClock { size: 11 }
                                        "{leaves}"
                                    }
                                }
                            }
                            if let Some(format) = &format {
                                Fact { dot: dot_after(3),
                                    span { class: "tabular-nums-mono text-[12px] text-beet-text-tertiary", "{format}" }
                                }
                            }
                            if let Some(guest) = guest {
                                // Last, because a long name takes lines of its own in a narrow row.
                                Fact { shrinks: true,
                                    if let Some(on_artist_click) = on_artist_click {
                                        button {
                                            r#type: "button",
                                            title: "{guest}",
                                            // In a narrow row the whole line plays the song.
                                            class: "min-w-0 text-left break-words @min-[480px]:truncate @min-[480px]:pointer-events-auto hover:text-beet-text-primary hover:underline cursor-pointer",
                                            onclick: {
                                                let guest = guest.clone();
                                                move |_| on_artist_click.call(guest.clone())
                                            },
                                            "{guest}"
                                        }
                                    } else {
                                        span { title: "{guest}", class: "min-w-0 break-words @min-[480px]:truncate", "{guest}" }
                                    }
                                }
                            }
                        }
                    }
                }
                div { class: "{COLUMN} w-[40px]",
                    if is_unavailable {
                        span { role: "img", aria_label: t.track_row_not_cached_offline(), class: "text-beet-text-tertiary",
                            IconCloudOff { size: 16 }
                        }
                    } else if rating > 0 {
                        span {
                            title: t.track_row_rated_stars_title(rating),
                            class: "inline-flex items-center gap-[2px] px-[6px] py-[2px] rounded-[6px] bg-beet-gold-surface border border-beet-gold/30 text-beet-gold tabular-nums-mono text-[11px] font-semibold",
                            IconStar { size: 10, filled: true }
                            "{rating}"
                        }
                    }
                }
                div { class: "{COLUMN} {length_width(facts.has_hours)} tabular-nums-mono text-[12px] text-beet-text-tertiary",
                    if let Some(length) = length { "{length}" }
                }
                div {
                    class: "flex items-center justify-end shrink-0 min-w-[44px] @min-[480px]:mr-[16px]",
                    class: if facts.has_choices { "@min-[480px]:min-w-[80px] pointer-coarse:@min-[480px]:min-w-[96px]" } else { "@min-[480px]:min-w-[32px]" },
                    {choice}
                }
                {menu}
            }
        }
    }
}

/// The heart of a song of the library, or Drop and Keep of a Discovery song. All of them end on one
/// line.
#[component]
pub(super) fn AlbumChoice(
    title: String,
    state: TrackRowState,
    on_star: Option<EventHandler<bool>>,
    on_keep: Option<EventHandler<()>>,
    on_drop: Option<EventHandler<()>>,
) -> Element {
    const CIRCLE: &str = "inline-flex items-center justify-center size-[40px] @min-[480px]:size-[32px] pointer-coarse:@min-[480px]:size-[40px] rounded-full border cursor-pointer transition-colors duration-150";
    let t = use_i18n();
    match state {
        TrackRowState::Owned { starred, .. } => rsx! {
            if let Some(on_star) = on_star {
                button {
                    r#type: "button",
                    aria_pressed: if starred { "true" } else { "false" },
                    aria_label: if starred { t.track_row_unfavorite_track_aria(&title) } else { t.track_row_favorite_track_aria(&title) },
                    title: if starred { t.player_unfavorite_track() } else { t.player_favorite_track() },
                    class: "{ALBUM_ROW_BUTTON} inline-flex items-center justify-center transition-colors duration-150 cursor-pointer",
                    class: if starred {
                        "text-beet-accent-text hover:bg-beet-accent-surface"
                    } else {
                        "text-beet-text-tertiary hover:text-beet-accent-text hover:bg-beet-surface-high"
                    },
                    onclick: move |_| on_star.call(!starred),
                    IconHeart { size: 16, filled: starred }
                }
            }
        },
        TrackRowState::PendingDiscovery { .. } => rsx! {
            div { class: "flex gap-[8px] mr-[8px]",
                if let Some(on_drop) = on_drop {
                    button {
                        r#type: "button",
                        aria_label: t.track_row_drop_track_aria(&title),
                        title: t.player_drop_from_discovery(),
                        class: "{CIRCLE} bg-beet-crimson-surface border-beet-crimson-text/35 text-beet-crimson-text hover:bg-beet-crimson-text hover:text-beet-canvas",
                        onclick: move |_| on_drop.call(()),
                        IconThumbsDown { size: 16 }
                    }
                }
                if let Some(on_keep) = on_keep {
                    button {
                        r#type: "button",
                        aria_label: t.track_row_keep_track_aria(&title),
                        title: t.track_row_keep_permanent_title(),
                        class: "{CIRCLE} bg-beet-leaf-surface border-beet-leaf-solid/35 text-beet-leaf-text hover:bg-beet-leaf-solid hover:text-beet-leaf-ink",
                        onclick: move |_| on_keep.call(()),
                        IconCheck { size: 16 }
                    }
                }
            }
        },
        TrackRowState::UnownedCatalog { .. } | TrackRowState::OfflineUnavailable => rsx! {},
    }
}

/// One fact of the second line, with the dot to the next one behind it.
#[component]
fn Fact(
    #[props(default)] only_narrow: bool,
    /// Gives way with dots when the line is full.
    #[props(default)]
    shrinks: bool,
    #[props(default)] dot: bool,
    children: Element,
) -> Element {
    rsx! {
        span {
            class: "inline-flex items-center gap-[6px] max-w-full",
            class: if shrinks { "min-w-0" } else { "shrink-0 whitespace-nowrap" },
            class: if only_narrow { "@min-[480px]:hidden" },
            {children}
            if dot {
                span { aria_hidden: "true", class: "text-beet-text-disabled", "·" }
            }
        }
    }
}

#[component]
fn PlayingBars() -> Element {
    rsx! {
        span { class: "inline-flex items-end justify-between w-[14px] h-[14px]",
            for delay in [0, 180, 360] {
                span {
                    key: "{delay}",
                    class: "w-[3px] h-full rounded-full bg-beet-leaf-glow beet-eq-bar",
                    style: "animation-delay: {delay}ms;",
                }
            }
        }
    }
}

/// Rows without songs, on the lines of the rows that come.
#[component]
pub fn AlbumRowsLoading() -> Element {
    const BAR: &str = "rounded-[4px] bg-beet-surface-high";
    rsx! {
        div { aria_hidden: "true", class: "space-y-[4px] animate-pulse motion-reduce:animate-none",
            for (at , width) in ["w-2/5", "w-1/2", "w-1/3", "w-3/5", "w-2/5", "w-1/2"].into_iter().enumerate() {
                div { key: "{at}", class: "{ROW} border-transparent",
                    div { class: INSIDE,
                        div { class: "w-[8px] h-[10px] mr-[28px] shrink-0 {BAR}" }
                        div { class: "flex-1 min-w-0",
                            div { class: "h-[14px] {width} {BAR}" }
                            div { class: "@min-[480px]:hidden mt-[8px] w-[72px] h-[10px] {BAR}" }
                        }
                        div { class: "hidden @min-[480px]:block w-[36px] h-[10px] {BAR}" }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{click, element_with};
    use crate::{PlayerTrack, TrackRow};

    const OWN: TrackRowState =
        TrackRowState::Owned { is_offline_cached: false, starred: false, rating: 0 };

    fn song(artist: &str, format: Option<&str>) -> PlayerTrack {
        PlayerTrack {
            artist: artist.into(),
            codec_badge: format.map(String::from),
            duration_secs: Some(303),
            ..Default::default()
        }
    }

    /// The row of "Wisteria" beside one more song of Hollow Pines in FLAC 24/96.
    #[component]
    fn Row(song: PlayerTrack, state: TrackRowState, playing: Option<bool>) -> Element {
        let facts = AlbumFacts::of(
            "Hollow Pines",
            &[self::song("Hollow Pines", Some("FLAC 24/96")), song.clone()],
        );
        rsx! {
            TrackRow {
                in_album: facts,
                track_number: 3,
                title: "Wisteria",
                artist: song.artist,
                album: "Night Garden",
                cover_art_url: "/cover.jpg",
                codec_badge: song.codec_badge,
                duration_secs: song.duration_secs,
                state,
                is_playing: playing == Some(true),
                is_current: playing.is_some(),
                on_play: |_| {},
                on_star: |_| {},
                on_keep: |_| {},
                on_drop: |_| {},
                on_rate: |_| {},
            }
        }
    }

    fn row(song: PlayerTrack, state: TrackRowState, playing: Option<bool>) -> String {
        dioxus_ssr::render_element(rsx! { Row { song, state, playing } })
    }

    /// What the eye reads, without the names for screen readers.
    fn text(html: &str) -> String {
        html.split('<').filter_map(|part| part.split_once('>')).map(|(_, text)| text).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn a_row_repeats_nothing_that_stands_above_the_album() {
        let html = row(song("Hollow Pines", Some("FLAC 24/96")), OWN, None);
        assert!(!html.contains("<img"), "{html}");
        let text = text(&html);
        for repeated in ["Hollow Pines", "Night Garden", "FLAC"] {
            assert!(!text.contains(repeated), "{repeated}: {text}");
        }
        assert!(html.contains("@min-[480px]:hidden"), "no second line in a wide row: {html}");
    }

    #[test]
    fn a_guest_and_another_format_stay_in_their_row() {
        let html = row(song("Ada Wren", Some("FLAC 16/44.1")), OWN, None);
        let text = text(&html);
        assert!(text.contains("Ada Wren") && text.contains("FLAC 16/44.1"), "{text}");
        let unknown = row(song("Hollow Pines", None), OWN, None);
        assert!(!self::text(&unknown).contains("FLAC"), "{unknown}");
    }

    #[test]
    fn number_title_artist_and_state_are_in_the_name_of_the_play_button() {
        let own = || song("Hollow Pines", Some("FLAC 24/96"));
        for (playing, name) in [
            (None, "Play track 3, Wisteria by Hollow Pines"),
            (Some(true), "Now playing track 3, Wisteria by Hollow Pines"),
            (Some(false), "Paused, track 3, Wisteria by Hollow Pines"),
        ] {
            let html = row(own(), OWN, playing);
            assert!(html.contains(&format!("aria-label=\"{name}\"")), "{name}: {html}");
            assert_eq!(html.contains("beet-eq-bar"), playing == Some(true), "{html}");
            assert_eq!(html.contains("aria-current=\"true\""), playing.is_some(), "{html}");
            assert_eq!(html.contains(">3<"), playing.is_none(), "a mark instead of the number: {html}");
        }
        let html = row(own(), TrackRowState::OfflineUnavailable, None);
        assert!(html.contains("Track 3, Wisteria by Hollow Pines is not cached offline"), "{html}");
        assert!(html.contains("disabled=true"), "{html}");
    }

    #[test]
    fn the_columns_keep_their_width_without_a_rating_and_without_a_length() {
        let rated = TrackRowState::Owned { is_offline_cached: false, starred: true, rating: 4 };
        let mut nameless = song("Hollow Pines", None);
        nameless.duration_secs = None;
        for html in [row(song("Hollow Pines", None), rated, None), row(nameless, OWN, None)] {
            assert!(html.contains("mr-[24px] w-[40px]") && html.contains("mr-[24px] w-[44px]"), "{html}");
        }
    }

    #[test]
    fn a_discovery_song_has_drop_and_keep_and_is_never_deleted_from_the_library() {
        fn page() -> Element {
            let waiting = TrackRowState::PendingDiscovery {
                days_remaining: Some(2),
                reason_label: None,
                rating: 0,
            };
            rsx! {
                for (title , state) in [("Aurora Drift", waiting), ("Wisteria", OWN)] {
                    TrackRow {
                        key: "{title}",
                        in_album: AlbumFacts::default(),
                        title,
                        artist: "Hollow Pines",
                        state,
                        on_play: |_| {},
                        on_star: |_| {},
                        on_keep: |_| {},
                        on_drop: |_| {},
                        on_add_to_queue: |_| {},
                    }
                }
            }
        }
        let mut dom = VirtualDom::new(page);
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        let (discovery, own) = html.split_at(html.rfind("role=\"listitem\"").unwrap());
        assert!(discovery.contains("Drop Aurora Drift from discovery") && discovery.contains("Keep Aurora Drift in library"), "{discovery}");
        assert!(discovery.contains("2d left") && !discovery.contains("Favorite Aurora"), "{discovery}");
        assert!(own.contains("Favorite Wisteria") && !own.contains("Drop Wisteria"), "{own}");

        let menu_of = |title: &str| {
            let mut dom = VirtualDom::new(page);
            let dots = element_with(&mut dom, "aria-label", &format!("More actions for {title}"));
            click(&mut dom, dots);
            dioxus_ssr::render(&dom)
        };
        let menu = menu_of("Aurora Drift");
        assert!(menu.contains("Add to Queue") && !menu.contains("Delete from Library"), "{menu}");
        assert!(menu_of("Wisteria").contains("Delete from Library"));
    }

    #[test]
    fn rows_outside_of_an_album_keep_cover_artist_album_and_format() {
        // As a playlist, a search result, the page of an artist and a mix draw them.
        fn lists() -> Element {
            let mix = TrackRowState::PendingDiscovery { days_remaining: None, reason_label: None, rating: 3 };
            rsx! {
                TrackRow { title: "In a playlist", artist: "Hollow Pines", album: "Night Garden", cover_art_url: "/c", codec_badge: "FLAC 24/96", duration_secs: 303, track_number: 1, state: OWN, on_play: |_| {}, on_move_up: |_| {} }
                TrackRow { title: "In a search", artist: "Hollow Pines", album: "Night Garden", cover_art_url: "/c", codec_badge: "FLAC 24/96", duration_secs: 303, state: OWN, on_play: |_| {} }
                TrackRow { title: "At an artist", artist: "Hollow Pines", album: "Night Garden", cover_art_url: "/c", codec_badge: "FLAC 24/96", duration_secs: 303, state: OWN, on_play: |_| {}, is_playing: true }
                TrackRow { title: "In a mix", artist: "Hollow Pines", album: "Night Garden", cover_art_url: "/c", codec_badge: "FLAC 24/96", duration_secs: 303, state: mix, on_play: |_| {}, on_keep: |_| {}, on_drop: |_| {} }
            }
        }
        let mut dom = VirtualDom::new(lists);
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        let rows: Vec<&str> = html.split("role=\"listitem\"").skip(1).collect();
        assert_eq!(rows.len(), 4);
        for row in rows {
            let words = text(row);
            for shown in ["Hollow Pines", "Night Garden", "FLAC 24/96", "05:03"] {
                assert!(words.contains(shown), "{shown}: {words}");
            }
            assert!(row.contains("<img") && !row.contains("@min-[480px]"), "{row}");
        }
    }
}
