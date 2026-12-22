//! The favorites of a listener on web and desktop: the line above the songs, and what stands in
//! their place while there are none.

use dioxus::core::ScopeId;
use dioxus::prelude::*;
use soulbeet_i18n::format::format_number;
use soulbeet_i18n::use_i18n;

use super::song_list::{ToolButton, ONE_LINE, PILL, WORDED};
use crate::{
    ButtonVariant, IconAlertTriangle, IconCloudOff, IconHeart, IconPlay, IconShuffle, ListMessage,
    ListStatus, ListStatusTone, SongRowsLoading, SONG_ROWS,
};

const GAP: f64 = 8.0;
/// Widest a round button gets.
const CIRCLE: f64 = 44.0;
/// Words are kept or left out for a count this long, so no button changes when songs come or go.
const WIDEST_COUNT: u64 = 9999;

/// Widths of what the line shows in words.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct Widths {
    count: f64,
    play: f64,
    shuffle: f64,
}

impl Widths {
    /// Whether Play All and Shuffle keep their word. Shuffle loses it first.
    fn words(self, room: f64) -> (bool, bool) {
        // Sizes are rounded to fractions of a pixel.
        let left = room + 0.5 - self.count - GAP - GAP;
        (self.play + CIRCLE <= left, self.play + self.shuffle <= left)
    }
}

/// How many favorites there are, Play All and Shuffle. Always there and always as high.
#[component]
pub fn FavoritesLine(
    /// None until it is known.
    count: Option<u64>,
    /// Nothing is there that can be played.
    held: bool,
    /// The songs shown are older than they should be.
    #[props(default)]
    refresh_failed: bool,
    on_retry: EventHandler<()>,
    /// Plays all of them, shuffled or in their order.
    on_play: EventHandler<bool>,
) -> Element {
    let t = use_i18n();
    let mut room = use_signal(|| f64::INFINITY);
    let mut widths = use_signal(Widths::default);
    let words = use_memo(move || widths().words(room()));
    let width = |e: &Event<ResizeData>| e.get_border_box_size().map(|size| size.width);
    let counted = |count| t.library_starred_track_count(count, format_number(t.0, count));
    let text = if refresh_failed {
        t.library_favorites_refresh_failed().to_string()
    } else {
        count.map(counted).unwrap_or_default()
    };
    let said = if refresh_failed {
        text.clone()
    } else {
        counted(WIDEST_COUNT)
    };
    let samples = [
        (said, "text-[13px]"),
        (t.share_play_all().to_string(), "font-semibold"),
        (t.player_shuffle().to_string(), "font-medium"),
    ];

    rsx! {
        div {
            class: "relative",
            onresize: move |e: Event<ResizeData>| {
                if let Ok(width) = width(&e) {
                    room.set(width);
                }
            },
            // The words, measured and never shown.
            div { class: "absolute inset-x-0 h-0 overflow-hidden invisible", aria_hidden: "true",
                div { class: "flex w-max",
                    for (place, (word, look)) in samples.into_iter().enumerate() {
                        span {
                            key: "{place}",
                            class: if place > 0 { "{PILL} {ONE_LINE} {WORDED}" },
                            class: "shrink-0 whitespace-nowrap {look}",
                            onresize: move |e: Event<ResizeData>| {
                                if let Ok(width) = width(&e) {
                                    let mut widths = widths.write();
                                    match place {
                                        0 => widths.count = width,
                                        1 => widths.play = width,
                                        _ => widths.shuffle = width,
                                    }
                                }
                            },
                            if place > 0 {
                                span { class: "w-[16px]" }
                            }
                            "{word}"
                            if place == 0 && refresh_failed {
                                // Retry and its distance from the words.
                                span { class: "inline-block w-[52px]" }
                            }
                        }
                    }
                }
            }
            div { class: "flex items-center gap-[8px] h-[44px]",
                div {
                    class: "flex-1 min-w-0",
                    // Room for the button of the line, whose target reaches past its word.
                    class: if refresh_failed { "pr-[14px]" },
                    ListStatus {
                        text,
                        tone: if refresh_failed { ListStatusTone::Warning } else { ListStatusTone::Quiet },
                        on_retry: refresh_failed.then_some(on_retry),
                    }
                }
                ToolButton {
                    word: t.share_play_all(),
                    title: t.share_play_all(),
                    worded: words().0,
                    held,
                    working: false,
                    class: format!("border-transparent {}", ButtonVariant::Primary.classes()),
                    onclick: move |()| on_play.call(false),
                    icon: rsx! { IconPlay { size: 16, filled: true } },
                }
                ToolButton {
                    word: t.player_shuffle(),
                    title: t.player_shuffle(),
                    worded: words().1,
                    held,
                    working: false,
                    class: ButtonVariant::Secondary.classes(),
                    onclick: move |()| on_play.call(true),
                    icon: rsx! { IconShuffle { size: 16 } },
                }
            }
        }
    }
}

/// How long the place of a song that left takes no press on the heart that moved there.
const SECOND_PRESS_MS: i64 = 500;

/// A song leaves the favorites with its heart, and the next one stands where it was. The second
/// press of a double click is not meant for that one.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct LeavingSongs(Signal<Option<(ScopeId, i64)>>);

impl LeavingSongs {
    /// Whether a press on the heart of the row `song` counts at `now`.
    pub(crate) fn takes(mut self, song: ScopeId, now: i64) -> bool {
        let too_soon = |(left, at)| left != song && (0..SECOND_PRESS_MS).contains(&(now - at));
        if self.0.peek().is_some_and(too_soon) {
            return false;
        }
        self.0.set(Some((song, now)));
        true
    }
}

/// The list of the favorites. Its rows leave when their heart is taken off.
#[component]
pub fn FavoriteSongs(children: Element) -> Element {
    let t = use_i18n();
    let pressed = use_signal(|| None);
    use_context_provider(|| LeavingSongs(pressed));
    rsx! {
        div { class: SONG_ROWS, role: "list", aria_label: t.library_starred_tracks_aria(), {children} }
    }
}

/// Why no favorite is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoFavorites {
    /// The connection or the songs are not known yet.
    Loading,
    /// No music server is linked, so there is nothing to ask.
    Unlinked,
    /// They cannot be asked for in this mode, and none are saved here.
    Offline,
    /// They could not be fetched. `busy` while they are asked for again.
    Failed { busy: bool },
    /// The server said that there are none.
    None,
}

impl NoFavorites {
    /// `linked` is None until the connection was checked, `known` once the server gave a list.
    pub fn why(linked: Option<bool>, offline: bool, known: bool, failed: bool, busy: bool) -> Self {
        match linked {
            Some(false) => Self::Unlinked,
            _ if offline => Self::Offline,
            _ if failed => Self::Failed { busy },
            Some(true) if known => Self::None,
            _ => Self::Loading,
        }
    }
}

/// Stands in the place of the favorites while there are none, with the one thing to do next.
#[component]
pub fn NoFavoritesMessage(
    why: NoFavorites,
    /// Opens the settings of the connection.
    on_connect: EventHandler<()>,
    on_retry: EventHandler<()>,
    /// Opens Search.
    on_find: EventHandler<()>,
    on_go_online: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    let (title, line, action, icon) = match why {
        NoFavorites::Loading => {
            return rsx! {
                SongRowsLoading { label: t.library_loading_starred_aria() }
            }
        }
        NoFavorites::Unlinked => (
            t.library_favorites_unlinked(),
            t.library_favorites_unlinked_hint(),
            t.library_favorites_connect(),
            rsx! { IconHeart { size: 28 } },
        ),
        NoFavorites::Offline => (
            t.modal_offline_only(),
            t.library_favorites_offline_hint(),
            t.player_go_online(),
            rsx! { IconCloudOff { size: 28 } },
        ),
        NoFavorites::Failed { .. } => (
            t.library_favorites_failed(),
            t.library_favorites_failed_hint(),
            t.modal_retry(),
            rsx! { IconAlertTriangle { size: 28 } },
        ),
        NoFavorites::None => (
            t.library_no_starred_yet(),
            t.library_favorites_none_hint(),
            t.library_favorites_find(),
            rsx! { IconHeart { size: 28 } },
        ),
    };
    rsx! {
        ListMessage {
            icon,
            title,
            line,
            action,
            busy: why == NoFavorites::Failed { busy: true },
            failed: matches!(why, NoFavorites::Failed { .. }),
            on_action: move |()| match why {
                NoFavorites::Unlinked => on_connect.call(()),
                NoFavorites::Offline => on_go_online.call(()),
                NoFavorites::Failed { .. } => on_retry.call(()),
                NoFavorites::None => on_find.call(()),
                NoFavorites::Loading => {}
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{click, listeners, resize};
    use std::cell::RefCell;

    #[test]
    fn shuffle_loses_its_word_before_play_all_and_the_count_never_moves_a_button() {
        let widths = Widths {
            count: 70.0,
            play: 100.0,
            shuffle: 104.0,
        };
        assert_eq!(widths.words(290.0), (true, true));
        assert_eq!(widths.words(289.0), (true, false));
        assert_eq!(widths.words(230.0), (true, false));
        assert_eq!(widths.words(229.0), (false, false));
    }

    #[test]
    fn no_song_is_called_missing_before_the_server_said_so() {
        let why = NoFavorites::why;
        assert_eq!(why(None, false, false, false, true), NoFavorites::Loading);
        assert_eq!(
            why(Some(true), false, false, false, true),
            NoFavorites::Loading
        );
        assert_eq!(
            why(Some(true), false, true, false, false),
            NoFavorites::None
        );
        assert_eq!(
            why(Some(false), true, false, true, false),
            NoFavorites::Unlinked
        );
        assert_eq!(
            why(Some(true), true, true, false, false),
            NoFavorites::Offline
        );
        assert_eq!(
            why(None, false, false, true, true),
            NoFavorites::Failed { busy: true }
        );
    }

    #[component]
    fn Line(count: Option<u64>, failed: bool) -> Element {
        rsx! {
            FavoritesLine {
                count,
                held: count.is_none(),
                refresh_failed: failed,
                on_retry: |()| {},
                on_play: |_| {},
            }
        }
    }

    #[test]
    fn the_line_is_there_before_the_songs_and_says_what_went_wrong_in_the_place_of_the_count() {
        let waiting = dioxus_ssr::render_element(rsx! { Line { failed: false } });
        assert_eq!(waiting.matches("aria-disabled").count(), 2, "{waiting}");
        assert!(waiting.contains("h-[44px]"), "{waiting}");
        let one = dioxus_ssr::render_element(rsx! { Line { count: 1, failed: false } });
        assert!(
            one.contains(">1 song<") && !one.contains("aria-disabled"),
            "{one}"
        );
        let failed = dioxus_ssr::render_element(rsx! { Line { count: 7, failed: true } });
        assert!(
            failed.contains("refresh<") && failed.contains("Retry"),
            "{failed}"
        );
        assert!(!failed.contains(">7 songs<"), "{failed}");
        // The words of the buttons make room for Retry too, not only for a long count.
        assert!(
            failed.contains("w-[52px]") && !failed.contains("9,999"),
            "{failed}"
        );
    }

    #[test]
    fn the_words_of_the_buttons_go_where_the_line_is_narrow() {
        let mut dom = VirtualDom::new(|| rsx! { Line { count: 7, failed: false } });
        let sizes = listeners(&mut dom, "resize");
        let [room, .., count, play, shuffle] = sizes[..] else {
            panic!("the line and what it shows in words")
        };
        for (part, width) in [
            (count, 70.0),
            (play, 100.0),
            (shuffle, 104.0),
            (room, 229.0),
        ] {
            resize(&mut dom, part, width);
        }
        let html = dioxus_ssr::render(&dom);
        assert!(
            html.contains(r#"aria-label="Play All""#) && html.contains(r#"aria-label="Shuffle""#),
            "{html}"
        );
        resize(&mut dom, room, 400.0);
        assert!(!dioxus_ssr::render(&dom).contains(r#"aria-label="Shuffle""#));
    }

    #[test]
    fn the_second_press_of_a_double_click_leaves_the_next_song_alone() {
        #[component]
        fn Songs() -> Element {
            let pressed = use_signal(|| None);
            let songs = LeavingSongs(pressed);
            let (first, next) = (ScopeId(1), ScopeId(2));
            assert!(songs.takes(first, 1_000));
            assert!(
                songs.takes(first, 1_010),
                "the same heart may change its mind"
            );
            assert!(!songs.takes(next, 1_509));
            assert!(songs.takes(next, 1_510));
            // The clock of the computer was set back.
            assert!(songs.takes(first, 1_000));
            rsx! {}
        }
        VirtualDom::new(Songs).rebuild_in_place();
    }

    thread_local! {
        static PRESSED: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
    }

    #[component]
    fn Message(why: NoFavorites) -> Element {
        let press =
            |what| EventHandler::new(move |()| PRESSED.with_borrow_mut(|all| all.push(what)));
        rsx! {
            NoFavoritesMessage {
                why,
                on_connect: press("connect"),
                on_retry: press("retry"),
                on_find: press("find"),
                on_go_online: press("online"),
            }
        }
    }

    #[test]
    fn each_reason_offers_the_one_thing_that_helps() {
        for (why, title, press) in [
            (
                NoFavorites::Unlinked,
                "Connect your music library",
                "connect",
            ),
            (NoFavorites::Offline, "Offline Only", "online"),
            (
                NoFavorites::Failed { busy: false },
                "load favorites",
                "retry",
            ),
            (NoFavorites::None, "Your favorite songs", "find"),
        ] {
            let mut dom = VirtualDom::new_with_props(Message, MessageProps { why });
            let buttons = listeners(&mut dom, "click");
            assert_eq!(buttons.len(), 1, "{why:?}");
            assert!(dioxus_ssr::render(&dom).contains(title), "{why:?}");
            click(&mut dom, buttons[0]);
            assert_eq!(PRESSED.with_borrow_mut(std::mem::take), [press]);
        }
    }

    #[test]
    fn retry_is_held_back_while_it_works_and_nothing_is_claimed_before_the_answer() {
        let mut dom = VirtualDom::new_with_props(
            Message,
            MessageProps {
                why: NoFavorites::Failed { busy: true },
            },
        );
        let buttons = listeners(&mut dom, "click");
        click(&mut dom, buttons[0]);
        assert!(PRESSED.with_borrow(Vec::is_empty));
        let html = dioxus_ssr::render_element(rsx! { Message { why: NoFavorites::Loading } });
        assert!(
            html.contains("Loading favorites") && !html.contains("<button"),
            "{html}"
        );
    }
}
