use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;

use super::album_facts::{Fact, FactGap, RowChoices};
use crate::{
    format_duration, format_urgent_discovery_expiry_localized, AlbumFacts, DecisionOff, Decisions, IconClock,
    IconCloudOff, IconHeart, IconPause, IconStar, PlayingBars, TrackIndex, TrackRowState,
    WaitingSongs,
};

/// A song on the page of its album: from edge to edge of the card above it, with its number where
/// the cover of the card starts and its dots where the inside of the card ends.
const ROW: &str = "@container/row relative rounded-[8px] border";
const INSIDE: &str = "flex items-center min-h-[54px] px-[14px] md:px-[24px] py-[5px]";
/// A row narrower than 480 px has a second line for what a wide one shows in columns, and two lines
/// for its title: nothing tells a finger the rest of a cut one.
const COLUMN: &str = "hidden @min-[480px]:flex items-center justify-end shrink-0 mr-[24px]";

/// A fact that has a column of its own in a wide row.
const ONLY_NARROW: &str = "items-center @min-[480px]:hidden";

/// The facts of a narrow row that was there before its song was known to wait: the days it has left
/// stand at the end of the last line, or are cut off below it.
const LATE_LINE: &str = "flex -ml-[16px] [clip-path:inset(-4px_-4px_0_11px)] @min-[480px]:[clip-path:inset(-4px_-4px_-4px_11px)]";

/// Room for the buttons of a Discovery song: two of them, and three in a row from 560 px.
const CHOICES: &str = "@min-[480px]:min-w-[96px] @min-[560px]:min-w-[120px] pointer-coarse:@min-[560px]:min-w-[144px]";

/// The heart and the dots. In a narrow row their icons stand 8 px from the right end of the target.
pub(super) const ALBUM_ROW_BUTTON: &str = "w-[44px] h-[44px] pl-[20px] pr-[8px] @min-[480px]:w-[32px] @min-[480px]:h-[32px] @min-[480px]:px-0 rounded-[8px]";

/// The presses on a row, or on the buttons above the songs. After a decision the songs move, and the
/// second tap of a double tap would land on something else: until the lock opens only keys count, which
/// stay with their button.
#[derive(Clone, Copy, PartialEq)]
pub struct RowPresses {
    decisions: Option<Decisions>,
    by_pointer: CopyValue<bool>,
}

pub(super) fn use_row_presses() -> RowPresses {
    use_hook(|| RowPresses {
        decisions: try_consume_context(),
        by_pointer: CopyValue::new(false),
    })
}

impl RowPresses {
    pub(super) fn began(mut self, by_pointer: bool) {
        self.by_pointer.set(by_pointer);
    }

    pub fn count(self) -> bool {
        !(*self.by_pointer.peek() && self.decisions.is_some_and(Decisions::is_locked))
    }
}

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
    /// The song waits for Drop or Keep.
    is_waiting: bool,
    /// It waits or did so on this page.
    choices: Option<RowChoices>,
    can_play: bool,
    presses: RowPresses,
    on_play: EventHandler<()>,
    on_artist_click: Option<EventHandler<String>>,
    /// What the listener decides about the song: its heart, or the buttons of a Discovery song.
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
    // The right side stays empty until it is known whether the song waits for a decision.
    let asked = facts.waiting == WaitingSongs::Asked;
    let has_line_when_wide = guest.is_some() || format.is_some();
    // Once the song is kept these words stay in their place without being seen, so that nothing moves.
    let leaves = choices.and_then(|row| format_urgent_discovery_expiry_localized(row.days_left, t)).map(|leaves| {
        rsx! {
            span {
                title: t.track_row_temp_discovery_tooltip(&leaves),
                class: "inline-flex items-center gap-[4px] tabular-nums-mono text-[12px] leading-[18px] font-semibold text-beet-gold",
                IconClock { size: 11 }
                "{leaves}"
            }
        }
    });
    let unseen = if is_waiting { "" } else { "invisible" };
    let is_late = choices.is_some_and(|row| row.late);
    let (facts_line, leaves_at) = if is_late {
        (LATE_LINE, "h-0 items-start")
    } else {
        (FactGap::Row.line(), "items-center")
    };

    rsx! {
        div {
            role: "listitem",
            aria_current: is_current.then_some("true"),
            aria_disabled: if is_unavailable { "true" } else { "false" },
            class: "{ROW} {surface} transition-[background-color,border-color,opacity] duration-150",
            onpointerdown: move |_| presses.began(true),
            onkeydown: move |_| presses.began(false),
            div { class: INSIDE,
                div { class: "relative flex items-center gap-[12px] flex-1 min-w-0 self-stretch mr-[12px] @min-[480px]:mr-[24px]",
                    button {
                        r#type: "button",
                        disabled: !can_play,
                        aria_label: "{label}",
                        title: if is_unavailable { t.track_row_not_cached_offline().to_string() } else { title.clone() },
                        class: "absolute inset-0 -left-[6px] rounded-[6px]",
                        class: if can_play { "cursor-pointer" } else { "cursor-not-allowed" },
                        onclick: move |_| {
                            if presses.count() {
                                on_play.call(());
                            }
                        },
                    }
                    span { class: "relative pointer-events-none w-[24px] shrink-0 flex items-center", aria_hidden: "true",
                        if is_playing {
                            PlayingBars { bar: "w-[3px]", class: "gap-[2.5px] h-[14px]" }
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
                                class: "min-w-0 text-[15px] leading-[20px] font-semibold line-clamp-2 break-words",
                                class: if has_line_when_wide { "@min-[480px]:line-clamp-1" },
                                class: if is_current { "text-beet-leaf-text" } else { "text-beet-text-primary" },
                                "{title}"
                            }
                            if let Some(leaves) = &leaves {
                                span { class: "hidden @min-[480px]:inline-flex shrink-0 ml-[4px] {unseen}", {leaves.clone()} }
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
                            class: "{facts_line}",
                            class: "flex-wrap @min-[480px]:flex-nowrap mt-[2px] text-[13px] leading-[18px] text-beet-text-secondary",
                            class: if !has_line_when_wide { "@min-[480px]:hidden" },
                            if let Some(length) = &length {
                                Fact { gap: FactGap::Row, class: ONLY_NARROW,
                                    span { class: "tabular-nums-mono text-[12px] text-beet-text-tertiary", "{length}" }
                                }
                            }
                            if is_unavailable {
                                Fact { gap: FactGap::Row, class: ONLY_NARROW,
                                    IconCloudOff { size: 16 }
                                }
                            } else if rating > 0 {
                                Fact { gap: FactGap::Row, class: ONLY_NARROW,
                                    span {
                                        role: "img",
                                        aria_label: t.track_row_rated_stars_title(rating),
                                        class: "inline-flex items-center gap-[4px] tabular-nums-mono text-[12px] font-semibold text-beet-gold",
                                        IconStar { size: 11, filled: true }
                                        "{rating}"
                                    }
                                }
                            }
                            if let Some(format) = &format {
                                Fact { gap: FactGap::Row, class: "items-center",
                                    span { class: "tabular-nums-mono text-[12px] text-beet-text-tertiary", "{format}" }
                                }
                            }
                            if let Some(guest) = guest {
                                // After the short ones, because a long name takes lines of its own in a narrow row.
                                Fact { gap: FactGap::Row, shrinks: true, class: "items-center",
                                    if let Some(on_artist_click) = on_artist_click {
                                        button {
                                            r#type: "button",
                                            title: "{guest}",
                                            // In a narrow row the whole line plays the song.
                                            class: "min-w-0 text-left break-words @min-[480px]:truncate @min-[480px]:pointer-events-auto hover:text-beet-text-primary hover:underline cursor-pointer",
                                            onclick: {
                                                let guest = guest.clone();
                                                move |_| {
                                                    if presses.count() {
                                                        on_artist_click.call(guest.clone());
                                                    }
                                                }
                                            },
                                            "{guest}"
                                        }
                                    } else {
                                        span { title: "{guest}", class: "min-w-0 break-words @min-[480px]:truncate", "{guest}" }
                                    }
                                }
                            }
                            if let Some(leaves) = leaves {
                                // Last, so that it leaves no gap when the song is kept.
                                Fact { gap: FactGap::Row, class: "@min-[480px]:hidden {leaves_at} {unseen}", {leaves} }
                            }
                        }
                    }
                }
                div { class: "{COLUMN} w-[40px]",
                    if is_unavailable && !asked {
                        span { role: "img", aria_label: t.track_row_not_cached_offline(), class: "text-beet-text-tertiary",
                            IconCloudOff { size: 16 }
                        }
                    } else if rating > 0 && !asked {
                        span {
                            title: t.track_row_rated_stars_title(rating),
                            class: "inline-flex items-center gap-[2px] px-[6px] py-[2px] rounded-[6px] bg-beet-gold-surface border border-beet-gold/30 text-beet-gold tabular-nums-mono text-[11px] font-semibold",
                            IconStar { size: 10, filled: true }
                            "{rating}"
                        }
                    }
                }
                div { class: "{COLUMN} {length_width(facts.has_hours)} tabular-nums-mono text-[12px] text-beet-text-tertiary",
                    if let Some(length) = length.filter(|_| !asked) { "{length}" }
                }
                div {
                    class: "flex items-center justify-end shrink-0 @min-[480px]:mr-[16px]",
                    class: if choices.is_some() { "min-w-[96px]" } else { "min-w-[44px]" },
                    class: if facts.has_choices() { "{CHOICES}" } else { "@min-[480px]:min-w-[32px]" },
                    if !asked { {choice} }
                }
                {menu}
            }
        }
    }
}

/// The heart of a song of the library.
#[component]
pub(super) fn AlbumHeart(
    title: String,
    state: TrackRowState,
    off: Option<DecisionOff>,
    on_star: Option<EventHandler<bool>>,
    presses: RowPresses,
) -> Element {
    let t = use_i18n();
    let (TrackRowState::Owned { starred, .. }, Some(on_star)) = (state, on_star) else {
        return rsx! {};
    };
    rsx! {
        button {
            r#type: "button",
            aria_pressed: if starred { "true" } else { "false" },
            aria_label: if starred { t.track_row_unfavorite_track_aria(&title) } else { t.track_row_favorite_track_aria(&title) },
            title: if starred { t.player_unfavorite_track() } else { t.player_favorite_track() },
            aria_disabled: off.map(|_| "true"),
            class: "{ALBUM_ROW_BUTTON} inline-flex items-center justify-center transition-colors duration-150 cursor-pointer",
            class: "aria-disabled:opacity-40 aria-disabled:cursor-default",
            class: if starred {
                "text-beet-accent-text hover:bg-beet-accent-surface"
            } else {
                "text-beet-text-tertiary hover:text-beet-accent-text hover:bg-beet-surface-high"
            },
            onclick: move |_| {
                if presses.count() && DecisionOff::takes_a_press(off) {
                    on_star.call(!starred);
                }
            },
            IconHeart { size: 16, filled: starred }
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
    use std::{cell::RefCell, rc::Rc};

    use super::*;
    use crate::components::simple::testing::{click, element_with, finger_down, key_down};
    use crate::{
        use_album_facts, use_decisions_provider, DecisionSong, PlayerTrack, SongDecision, TrackRow,
    };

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

    type Done = Rc<RefCell<Vec<&'static str>>>;

    #[derive(Clone, PartialEq, Props)]
    struct Album {
        /// Aurora Drift waits and leaves in two days.
        waits: bool,
        waiting: WaitingSongs,
        done: Done,
    }

    /// Aurora Drift and Wisteria, with everything a page offers.
    fn album(props: Album) -> Element {
        use_context_provider(|| props.done.clone());
        use_decisions_provider();
        let songs = [("Aurora Drift", props.waits), ("Wisteria", false)].map(|(title, waits)| {
            PlayerTrack {
                id: title.into(),
                title: title.into(),
                is_discovery: waits,
                days_remaining: waits.then_some(2),
                ..Default::default()
            }
        });
        let facts = use_album_facts().of("night", "Hollow Pines", &songs, props.waiting);
        let does = move |what: &'static str| consume_context::<Done>().borrow_mut().push(what);
        rsx! {
            for song in songs {
                TrackRow {
                    key: "{song.id}",
                    in_album: facts.clone(),
                    title: song.title.clone(),
                    artist: "Ada Wren",
                    state: TrackRowState::of(&song, false),
                    on_play: move |_| does("play"),
                    on_star: move |_| does("heart"),
                    on_artist_click: move |_| does("artist"),
                    song: DecisionSong::from(&song),
                    on_decide: |_| {},
                    on_drop: |_| {},
                    on_share: |_| {},
                    on_add_to_queue: |_| {},
                }
            }
        }
    }

    fn shown_album(waits: bool, waiting: WaitingSongs) -> VirtualDom {
        let mut dom = VirtualDom::new_with_props(
            album,
            Album {
                waits,
                waiting,
                done: Done::default(),
            },
        );
        dom.rebuild_in_place();
        dom
    }

    #[test]
    fn after_a_decision_no_row_takes_a_press_and_keys_are_not_held() {
        for (name, what) in [
            ("Play track", "play"),
            ("Add Wisteria to favorites", "heart"),
            ("More actions for Wisteria", "menu"),
        ] {
            for (is_locked, by_key, counts) in [
                (false, false, true),
                (true, false, false),
                (true, true, true),
            ] {
                let done = Done::default();
                let props = Album {
                    waits: false,
                    waiting: WaitingSongs::Known,
                    done: done.clone(),
                };
                let mut dom = VirtualDom::new_with_props(album, props);
                let button = element_with(&mut dom, "aria-label", name);
                if is_locked {
                    let dropped = [String::from("Moth Lantern")];
                    let decisions = dom.in_scope(ScopeId::APP, consume_context::<Decisions>);
                    assert!(dom.in_scope(ScopeId::APP, || decisions
                        .begin(&dropped, SongDecision::Drop)));
                }
                if by_key {
                    key_down(&mut dom, button, Key::Enter, Code::Enter, false);
                } else {
                    finger_down(&mut dom, button);
                }
                click(&mut dom, button);
                let opened = dioxus_ssr::render(&dom).contains("role=\"menu\"");
                let did = if opened { vec!["menu"] } else { done.take() };
                let expected = if counts { vec![what] } else { vec![] };
                assert_eq!(did, expected, "{name}, locked {is_locked}, key {by_key}");
            }
        }
    }

    #[test]
    fn the_right_side_is_empty_until_it_is_known_which_songs_wait() {
        let html = dioxus_ssr::render(&shown_album(false, WaitingSongs::Asked));
        assert_eq!(html.matches("aria-label=\"Play track").count(), 2, "{html}");
        for early in ["to favorites", "data-decision"] {
            assert!(!html.contains(early), "{early}: {html}");
        }
        assert_eq!(html.matches("min-w-[96px]").count(), 4, "{html}");
        let known = dioxus_ssr::render(&shown_album(false, WaitingSongs::Known));
        assert!(
            known.contains("Add Wisteria to favorites") && !known.contains("min-w-[96px]"),
            "{known}"
        );

        for (waiting, is_said) in [
            (WaitingSongs::Asked, false),
            (WaitingSongs::Unread, false),
            (WaitingSongs::Known, true),
        ] {
            let mut dom = shown_album(false, waiting);
            let dots = element_with(&mut dom, "aria-label", "More actions for Wisteria");
            click(&mut dom, dots);
            let menu = dioxus_ssr::render(&dom);
            assert!(menu.contains("Add to Queue"), "{menu}");
            for own in ["Delete from Library", "Share"] {
                assert_eq!(menu.contains(own), is_said, "{own}, {waiting:?}: {menu}");
            }
        }
        let unread = dioxus_ssr::render(&shown_album(true, WaitingSongs::Unread));
        assert!(
            unread.contains("Add Wisteria to favorites") && unread.contains("aria-label=\"Drop\""),
            "{unread}"
        );
    }

    #[test]
    fn a_discovery_song_has_drop_and_keep_and_is_never_deleted_from_the_library() {
        let html = dioxus_ssr::render(&shown_album(true, WaitingSongs::Known));
        let (discovery, own) = html.split_at(html.rfind("role=\"listitem\"").unwrap());
        for name in ["Drop", "Favorite &#38;\u{a0}keep", "Keep"] {
            assert!(discovery.contains(&format!("aria-label=\"{name}\"")), "{name}: {discovery}");
        }
        assert!(discovery.contains("2d left") && !discovery.contains("Add Aurora"), "{discovery}");
        assert!(own.contains("Add Wisteria to favorites") && !own.contains("data-decision"), "{own}");

        let menu_of = |title: &str| {
            let mut dom = shown_album(true, WaitingSongs::Known);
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
                TrackRow { title: "In a mix", artist: "Hollow Pines", album: "Night Garden", cover_art_url: "/c", codec_badge: "FLAC 24/96", duration_secs: 303, state: mix, on_play: |_| {}, on_drop: |_| {} }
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
