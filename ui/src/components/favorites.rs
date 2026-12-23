//! The favorites of a listener on web and desktop: the line above the songs, what stands in their
//! place while there are none, and what happens when a heart is taken off in the list.

use std::collections::HashSet;
use std::future::Future;
use std::rc::Rc;

use dioxus::core::{queue_effect, schedule_update};
use dioxus::prelude::*;
use soulbeet_i18n::format::format_number;
use soulbeet_i18n::{use_i18n, Translator};

use super::song_list::{focus_line, ToolButton, ONE_LINE, PILL, WORDED};
use crate::{
    current_translator, sleep_ms, ButtonVariant, IconAlertTriangle, IconCloudCheck, IconCloudOff,
    IconHeart, IconPlay, IconRefreshCw, IconSearch, IconSettings, IconShuffle, ListMessage,
    ListStatus, ListStatusTone, PlayerTrack, SongRowsLoading, UndoHost, UndoOffer, SONG_ROWS,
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
    /// The reason of a failure in two lines.
    reason: f64,
    reason_in_one: f64,
    retry: f64,
    play: f64,
    shuffle: f64,
}

/// Which buttons keep their word, and whether the reason needs both of its lines.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Words {
    play: bool,
    shuffle: bool,
    retry: bool,
    in_two_lines: bool,
}

impl Widths {
    /// The same with a count and with a failure, so that no button changes its shape or place.
    /// Shuffle loses its word first.
    fn words(self, room: f64) -> Words {
        // Sizes are rounded to fractions of a pixel.
        let room = room + 0.5 - GAP - GAP;
        let left = room - self.count.max(self.reason + GAP + CIRCLE);
        let play = self.play + CIRCLE <= left;
        let shuffle = self.play + self.shuffle <= left;
        let width = |worded, word| if worded { word } else { CIRCLE };
        let beside = room - width(play, self.play) - width(shuffle, self.shuffle);
        Words {
            play,
            shuffle,
            retry: self.reason_in_one + GAP + self.retry <= beside,
            in_two_lines: self.reason_in_one + GAP + CIRCLE > beside,
        }
    }
}

/// `text` in two lines of about the same width.
fn in_two_lines(text: &str) -> (&str, &str) {
    let longer = |at: usize| {
        text[..at]
            .chars()
            .count()
            .max(text[at + 1..].chars().count())
    };
    let space = text
        .match_indices(' ')
        .map(|(at, _)| at)
        .min_by_key(|at| longer(*at));
    space.map_or((text, ""), |at| (&text[..at], &text[at + 1..]))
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
    /// They are asked for.
    #[props(default)]
    busy: bool,
    on_retry: EventHandler<()>,
    /// Plays all of them, shuffled or in their order.
    on_play: EventHandler<bool>,
) -> Element {
    let t = use_i18n();
    let mut room = use_signal(|| f64::INFINITY);
    let mut widths = use_signal(Widths::default);
    let words = use_memo(move || widths().words(room()));
    let width = crate::own_width;
    let counted = |count| t.library_starred_track_count(count, format_number(t.0, count));
    let reason = t.library_favorites_refresh_failed();
    let text = if refresh_failed {
        reason.to_string()
    } else {
        count.map(counted).unwrap_or_default()
    };
    let (first, second) = in_two_lines(reason);
    let samples = [
        ("text-[13px]".to_string(), counted(WIDEST_COUNT), None),
        ("text-[13px]".to_string(), first.to_string(), Some(second)),
        ("text-[13px]".to_string(), reason.to_string(), None),
        (
            format!("{PILL} {WORDED} font-semibold"),
            t.modal_retry().to_string(),
            None,
        ),
        (
            format!("{PILL} {WORDED} font-semibold"),
            t.share_play_all().to_string(),
            None,
        ),
        (
            format!("{PILL} {WORDED} font-medium"),
            t.player_shuffle().to_string(),
            None,
        ),
    ];
    let mut retry_has_focus = use_hook(|| CopyValue::new(false));
    // An effect runs outside of every component, and only a callback can reach the page from there.
    let go_to_line = use_callback(|()| focus_line());
    if !refresh_failed && *retry_has_focus.peek() {
        retry_has_focus.set(false);
        queue_effect(move || go_to_line.call(()));
    }
    // The box ends where the words end, for Retry.
    let two_lines = (refresh_failed && words().in_two_lines)
        .then(|| format!("max-width: {}px", widths().reason.ceil()));
    // Nothing to play has no main button, so that the one that helps stands out.
    let play_look = if held {
        ButtonVariant::Secondary.classes().to_string()
    } else {
        format!("border-transparent {}", ButtonVariant::Primary.classes())
    };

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
                    for (place, (look, word, below)) in samples.into_iter().enumerate() {
                        span {
                            key: "{place}",
                            class: "{ONE_LINE} {look}",
                            onresize: move |e: Event<ResizeData>| {
                                if let Ok(width) = width(&e) {
                                    let mut widths = widths.write();
                                    match place {
                                        0 => widths.count = width,
                                        1 => widths.reason = width,
                                        2 => widths.reason_in_one = width,
                                        3 => widths.retry = width,
                                        4 => widths.play = width,
                                        _ => widths.shuffle = width,
                                    }
                                }
                            },
                            if place > 2 {
                                span { class: "w-[16px]" }
                            }
                            "{word}"
                            if let Some(below) = below {
                                br {}
                                "{below}"
                            }
                        }
                    }
                }
            }
            div { class: "flex items-center gap-[8px] h-[44px]",
                div { class: "flex-1 min-w-0 flex items-center gap-[8px]",
                    div { class: "min-w-0", style: two_lines.clone(),
                        ListStatus {
                            text,
                            in_two_lines: two_lines.is_some(),
                            tone: if refresh_failed { ListStatusTone::Warning } else { ListStatusTone::Quiet },
                        }
                    }
                    if refresh_failed {
                        ToolButton {
                            word: t.modal_retry(),
                            title: t.modal_retry(),
                            worded: words().retry,
                            held: false,
                            working: busy,
                            turns: true,
                            class: "font-semibold border-transparent text-beet-text-primary hover:bg-beet-surface-high",
                            onclick: on_retry,
                            on_focus: move |here| retry_has_focus.set(here),
                            icon: rsx! { IconRefreshCw { size: 16 } },
                        }
                    }
                }
                ToolButton {
                    word: t.share_play_all(),
                    title: t.share_play_all(),
                    worded: words().play,
                    held,
                    working: false,
                    class: play_look,
                    onclick: move |()| on_play.call(false),
                    icon: rsx! { IconPlay { size: 16, filled: true } },
                }
                ToolButton {
                    word: t.player_shuffle(),
                    title: t.player_shuffle(),
                    worded: words().shuffle,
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

/// How long a row that slid to where another left cannot be pressed.
const SLID_MS: u32 = 500;
/// Pointer and finger pass over everything in the row. Keys do not.
const PASSED_OVER: &str = "[&_*]:pointer-events-none";

/// The rows that now stand where others were, in the order of the list.
fn slid(before: &[String], now: &[String]) -> Vec<String> {
    let there: HashSet<&String> = now.iter().collect();
    let (mut slid, mut free) = (Vec::new(), 0);
    for row in before {
        if !there.contains(row) {
            free += 1;
        } else if free > 0 {
            slid.push(row.clone());
            free -= 1;
        }
    }
    slid
}

/// The rows of a list that songs leave with their heart. The next row slides to where the last
/// press was, and the second press of a double click is not meant for that one.
#[derive(Clone, PartialEq)]
pub struct FavoriteRows {
    slid: Rc<HashSet<String>>,
    pressed: CopyValue<Option<String>>,
}

impl FavoriteRows {
    /// How the row of `song` looks now.
    pub fn class(&self, song: &str) -> &'static str {
        if self.slid.contains(song) {
            PASSED_OVER
        } else {
            ""
        }
    }

    /// The heart of `song` was taken off here. The focus stays in the list when the row leaves.
    pub fn press(&self, song: &str) {
        let mut pressed = self.pressed;
        pressed.set(Some(song.to_string()));
    }
}

/// `list` is the id of the element that holds the rows of `songs`.
pub fn use_favorite_rows(list: &'static str, songs: &[PlayerTrack]) -> FavoriteRows {
    let mut before = use_hook(|| CopyValue::new(Vec::<String>::new()));
    let mut holds = use_hook(|| CopyValue::new(Vec::<Rc<Vec<String>>>::new()));
    let mut pressed = use_hook(|| CopyValue::new(None::<String>));
    let draw_again = use_hook(schedule_update);
    let go_to = use_callback(move |place| focus_heart(list, place));

    let is_same = before.peek().iter().eq(songs.iter().map(|song| &song.id));
    if !is_same {
        let now: Vec<String> = songs.iter().map(|song| song.id.clone()).collect();
        let moved = Rc::new(slid(&before.peek(), &now));
        let left = (pressed.peek().as_ref())
            .filter(|song| !now.contains(song))
            .and_then(|song| before.peek().iter().position(|row| row == song));
        before.set(now);
        if !moved.is_empty() {
            holds.write().push(moved.clone());
            spawn(async move {
                sleep_ms(SLID_MS).await;
                holds.write().retain(|held| !Rc::ptr_eq(held, &moved));
                draw_again();
            });
        }
        if let Some(place) = left {
            pressed.set(None);
            queue_effect(move || go_to.call(place));
        }
    }
    let slid = holds
        .peek()
        .iter()
        .flat_map(|held| held.iter().cloned())
        .collect();
    FavoriteRows {
        slid: Rc::new(slid),
        pressed,
    }
}

/// To the heart that took the place, or to the line above a list that is empty now. Songs that
/// cannot play offline have a row and no heart, so the rows are counted.
fn focus_heart(list: &str, place: usize) {
    document::eval(&format!(
        r##"requestAnimationFrame(() => {{
            if (document.activeElement !== document.body) return;
            const rows = Array.from(document.querySelectorAll('#{list} [role="listitem"]'));
            const next = [...rows.slice({place}), ...rows.slice(0, {place}).reverse()];
            const hearts = next.map((row) => row.querySelector("[aria-pressed]"));
            (hearts.find(Boolean) ?? document.querySelector("[data-list-status]"))
                ?.focus({{ preventScroll: true }});
        }});"##
    ));
}

/// The id of the list in Library.
pub const FAVORITE_SONGS: &str = "favorite-songs";

/// The list of the favorites. Its rows leave when their heart is taken off.
#[component]
pub fn FavoriteSongs(children: Element) -> Element {
    let t = use_i18n();
    rsx! {
        div {
            id: FAVORITE_SONGS,
            class: SONG_ROWS,
            role: "list",
            aria_label: t.library_starred_tracks_aria(),
            {children}
        }
    }
}

/// Hearts lose their meaning together when the account changes.
pub(crate) const UNDO_HEARTS: &str = "hearts";

/// The Undo of a heart that was taken off in a list of favorites.
pub fn heart_undo_key(song: &str) -> String {
    format!("heart:{song}")
}

/// Gives five seconds to put the heart of `song` on again. One of `undone`, `commit` and `leave`
/// runs, once.
pub fn offer_heart_back<F: Future<Output = ()> + 'static>(
    undo: UndoHost,
    song: &str,
    title: &str,
    undone: impl FnOnce() + 'static,
    commit: impl FnOnce() -> F + 'static,
    leave: impl FnOnce() + 'static,
) {
    let notice = current_translator().undo_unfavorited(title);
    undo.offer(
        UndoOffer::new(heart_undo_key(song), notice)
            .group(UNDO_HEARTS)
            .on_undo(undone)
            .on_commit(commit)
            .on_leave(leave),
    );
}

/// Why a heart is as it was before.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeartReason {
    /// The server does not have the song any more.
    Gone,
    /// The server did not accept the change.
    Refused,
    /// The server could not be reached for so long that it was given up.
    Unsent,
    /// It could not be written down here.
    Unsaved,
}

/// A heart that went back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeartBack {
    pub title: String,
    /// What the listener asked for.
    pub starred: bool,
    pub reason: HeartReason,
}

/// One notice for all hearts that went back at the same time.
pub fn hearts_back_text(t: Translator, hearts: &[HeartBack]) -> Option<String> {
    let first = hearts.first()?;
    let is_common = hearts.iter().all(|heart| heart.reason == first.reason);
    let reason = match first.reason {
        // Holds for a song that is gone, too.
        _ if !is_common => t.player_heart_reason_refused(),
        HeartReason::Gone if hearts.len() > 1 => t.player_hearts_reason_gone(),
        HeartReason::Gone => t.player_heart_reason_gone(),
        HeartReason::Refused => t.player_heart_reason_refused(),
        HeartReason::Unsent => t.player_heart_reason_unsent(),
        HeartReason::Unsaved => t.player_heart_reason_unsaved(),
    };
    Some(match hearts {
        [heart] if heart.starred => t.player_heart_add_failed(&heart.title, reason),
        [heart] => t.player_heart_remove_failed(&heart.title, reason),
        _ => t.player_hearts_failed(hearts.len() as u64, reason),
    })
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
    let (title, line, action, icon, action_icon) = match why {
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
            rsx! { IconSettings { size: 16 } },
        ),
        NoFavorites::Offline => (
            t.modal_offline_only(),
            t.library_favorites_offline_hint(),
            t.player_go_online(),
            rsx! { IconCloudOff { size: 28 } },
            rsx! { IconCloudCheck { size: 16 } },
        ),
        NoFavorites::Failed { .. } => (
            t.library_favorites_failed(),
            t.library_favorites_failed_hint(),
            t.modal_retry(),
            rsx! { IconAlertTriangle { size: 28 } },
            rsx! { IconRefreshCw { size: 16 } },
        ),
        NoFavorites::None => (
            t.library_no_starred_yet(),
            t.library_favorites_none_hint(),
            t.library_favorites_find(),
            rsx! { IconHeart { size: 28 } },
            rsx! { IconSearch { size: 16 } },
        ),
    };
    rsx! {
        ListMessage {
            icon,
            title,
            line,
            action,
            action_icon,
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
    use crate::components::simple::element_with;
    use crate::undo::tests::with_host;
    use crate::{click, give_focus, listeners, resize, settle};
    use dioxus::core::{ElementId, Mutation};
    use dioxus::document::{Document, Eval, NoOpDocument};
    use soulbeet_i18n::Locale;
    use std::cell::RefCell;

    #[test]
    fn shuffle_loses_its_word_before_play_all_and_a_failure_moves_no_button() {
        let widths = Widths {
            count: 70.0,
            reason: 60.0,
            reason_in_one: 115.0,
            retry: 80.0,
            play: 100.0,
            shuffle: 104.0,
        };
        let buttons = |room| {
            let words = widths.words(room);
            (words.play, words.shuffle)
        };
        // Two lines of the reason and a round Retry take more than the longest count.
        assert_eq!(buttons(332.0), (true, true));
        assert_eq!(buttons(331.0), (true, false));
        assert_eq!(buttons(272.0), (true, false));
        assert_eq!(buttons(271.0), (false, false));

        let reason = |room| {
            let words = widths.words(room);
            (words.in_two_lines, words.retry)
        };
        assert_eq!(reason(332.0), (true, false));
        assert_eq!(reason(387.0), (false, false));
        assert_eq!(reason(423.0), (false, true));
    }

    #[test]
    fn the_reason_breaks_where_both_lines_are_about_as_wide() {
        assert_eq!(
            in_two_lines("Couldn’t refresh your favorites"),
            ("Couldn’t refresh", "your favorites")
        );
        assert_eq!(in_two_lines("Нет"), ("Нет", ""));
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
    fn Line(count: Option<u64>, failed: bool, #[props(default)] busy: bool) -> Element {
        rsx! {
            FavoritesLine {
                count,
                busy,
                held: count.is_none(),
                refresh_failed: failed,
                on_retry: |()| PRESSED.with_borrow_mut(|all| all.push("retry")),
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
        assert!(waiting.contains(">9,999 songs"), "{waiting}");
    }

    /// The line in `room` pixels, its buttons and what it looks like.
    fn line_in(room: f64, failed: bool, busy: bool) -> (VirtualDom, Vec<ElementId>, String) {
        #[component]
        fn Narrow(failed: bool, busy: bool) -> Element {
            rsx! { Line { count: 7, failed, busy } }
        }
        let mut dom = VirtualDom::new_with_props(Narrow, NarrowProps { failed, busy });
        let built = dom.rebuild_to_vec().edits;
        let listening = |event: &str| -> Vec<ElementId> {
            (built.iter())
                .filter_map(|edit| match edit {
                    Mutation::NewEventListener { name, id } if name == event => Some(*id),
                    _ => None,
                })
                .collect()
        };
        let sizes = listening("resize");
        let [line, words @ ..] = &sizes[..] else {
            panic!("the line and what it shows in words")
        };
        let widths = [70.0, 60.0, 115.0, 80.0, 100.0, 104.0];
        assert_eq!(words.len(), widths.len());
        // The app hears the outer size first, and the desktop app hands each one on.
        resize(&mut dom, *line, room);
        for (part, width) in words.iter().zip(widths) {
            resize(&mut dom, *part, width);
        }
        let html = dioxus_ssr::render(&dom);
        (dom, listening("click"), html)
    }

    #[test]
    fn a_failure_changes_neither_shape_nor_place_of_play_all_and_shuffle() {
        let buttons = |html: &str| {
            let play = html.rfind("Play All").unwrap();
            html[html[..play].rfind("<button").unwrap()..].to_string()
        };
        for room in [260.0, 300.0, 400.0] {
            let (_, _, count) = line_in(room, false, false);
            let (_, _, failed) = line_in(room, true, false);
            assert_eq!(buttons(&count), buttons(&failed), "{room}");
        }
        let (_, _, narrow) = line_in(260.0, true, false);
        for word in ["Play All", "Shuffle", "Retry"] {
            assert!(
                narrow.contains(&format!(r#"aria-label="{word}""#)),
                "{narrow}"
            );
        }
        assert!(narrow.contains("max-width: 60px"), "{narrow}");
        let (_, _, wide) = line_in(500.0, true, false);
        assert!(!wide.contains("aria-label"), "{wide}");
    }

    /// What was asked of the page.
    #[derive(Default)]
    struct Scripts(RefCell<Vec<String>>);

    impl Document for Scripts {
        fn eval(&self, js: String) -> Eval {
            self.0.borrow_mut().push(js.clone());
            NoOpDocument.eval(js)
        }
    }

    #[test]
    fn the_focus_of_retry_goes_to_the_line_that_says_the_number_again() {
        type Handle = Rc<RefCell<Option<Signal<bool>>>>;
        let (handle, scripts) = (Handle::default(), Rc::new(Scripts::default()));
        let mut dom = VirtualDom::new_with_props(
            |handle: Handle| {
                let failed = use_signal(|| true);
                *handle.borrow_mut() = Some(failed);
                rsx! { Line { count: 7, failed: failed() } }
            },
            handle.clone(),
        )
        .with_root_context(scripts.clone() as Rc<dyn Document>);
        let retry = element_with(&mut dom, "title", "Retry");
        give_focus(&mut dom, retry);
        assert!(scripts.0.borrow().is_empty());
        let mut failed = handle.borrow().unwrap();
        dom.in_scope(ScopeId::APP, || failed.set(false));
        settle(&mut dom);
        let asked = scripts.0.take();
        assert!(
            asked.len() == 1 && asked[0].contains("[data-list-status]"),
            "{asked:?}"
        );
    }

    #[test]
    fn retry_works_once_and_shows_that_it_does() {
        let press = |busy| {
            let (mut dom, buttons, html) = line_in(300.0, true, busy);
            assert_eq!(buttons.len(), 3);
            for button in buttons {
                click(&mut dom, button);
            }
            (PRESSED.with_borrow_mut(std::mem::take).len(), html)
        };
        let (pressed, html) = press(false);
        assert!(pressed == 1 && !html.contains("animate-spin"), "{html}");
        let (pressed, html) = press(true);
        assert!(pressed == 0 && html.contains("animate-spin"), "{html}");
    }

    fn ids(ids: &str) -> Vec<String> {
        ids.chars().map(String::from).collect()
    }

    #[test]
    fn only_the_row_that_slid_to_where_another_was_is_passed_over() {
        assert_eq!(slid(&ids("abcd"), &ids("acd")), ids("c"));
        assert_eq!(slid(&ids("abcd"), &ids("cd")), ids("cd"));
        assert_eq!(slid(&ids("abcd"), &ids("bd")), ids("bd"));
        assert_eq!(slid(&ids("abcd"), &ids("abc")), ids(""));
        // One that comes back, or in front of a list that shows the first few only.
        assert_eq!(slid(&ids("acd"), &ids("abcd")), ids(""));
        assert_eq!(slid(&ids("abc"), &ids("acd")), ids("c"));
    }

    #[tokio::test(start_paused = true)]
    async fn the_next_row_has_the_focus_and_can_be_pressed_half_a_second_after_it_slid() {
        #[component]
        fn Songs() -> Element {
            let mut songs = use_signal(|| "abc".to_string());
            let shown: Vec<PlayerTrack> = (ids(&songs()).into_iter())
                .map(|id| PlayerTrack {
                    id,
                    ..Default::default()
                })
                .collect();
            let rows = use_favorite_rows("songs", &shown);
            let off = rows.clone();
            rsx! {
                button {
                    onclick: move |_| {
                        off.press("b");
                        songs.set("ac".into());
                    },
                }
                for song in shown {
                    p { class: rows.class(&song.id), "{song.id}" }
                }
            }
        }
        let scripts = Rc::new(Scripts::default());
        let mut dom = VirtualDom::new(Songs).with_root_context(scripts.clone() as Rc<dyn Document>);
        let leave = listeners(&mut dom, "click")[0];
        click(&mut dom, leave);
        let asked = scripts.0.take();
        assert!(
            asked.len() == 1 && asked[0].contains("#songs") && asked[0].contains("rows.slice(1)"),
            "{asked:?}"
        );
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains(r#"<p class="">a"#), "{html}");
        assert!(html.contains(r#"pointer-events-none">c"#), "{html}");

        let settled = async {
            loop {
                dom.wait_for_work().await;
                dom.render_immediate(&mut dioxus::core::NoOpMutations);
            }
        };
        let _ = tokio::time::timeout(std::time::Duration::from_millis(520), settled).await;
        assert!(!dioxus_ssr::render(&dom).contains("pointer-events-none"));
    }

    #[test]
    fn a_heart_taken_off_in_the_list_waits_for_undo_with_the_name_of_the_song() {
        let log = with_host(|host, log, _| async move {
            let offer = |song: &str| {
                let (undone, sent, left) = (log.clone(), log.clone(), log.clone());
                offer_heart_back(
                    host,
                    song,
                    "Dead Air",
                    move || undone.borrow_mut().push("undone".into()),
                    move || async move { sent.borrow_mut().push("sent".into()) },
                    move || left.borrow_mut().push("left".into()),
                );
            };
            offer("s1");
            let notice = host.latest().unwrap();
            log.borrow_mut().push(notice.message);
            host.undo(&heart_undo_key("s1"));
            offer("s2");
            sleep_ms(4_900).await;
            assert!(host.is_open("heart:s2"));
            sleep_ms(200).await;
            offer("s3");
            host.leave();
            offer("s4");
            crate::withdraw_removals(host);
            sleep_ms(6_000).await;
        });
        assert_eq!(
            log,
            ["Removed from Favorites: Dead Air", "undone", "sent", "left"]
        );
    }

    #[test]
    fn hearts_that_go_back_together_are_one_notice() {
        let t = Translator(Locale::En);
        let back = |starred, reason| HeartBack {
            title: "Dead Air".into(),
            starred,
            reason,
        };
        let text = |hearts: &[HeartBack]| hearts_back_text(t, hearts).unwrap();
        assert_eq!(hearts_back_text(t, &[]), None);
        let (one, off) = (
            back(true, HeartReason::Gone),
            back(false, HeartReason::Refused),
        );
        assert_eq!(
            text(std::slice::from_ref(&one)),
            t.player_heart_add_failed("Dead Air", t.player_heart_reason_gone())
        );
        assert_eq!(
            text(std::slice::from_ref(&off)),
            t.player_heart_remove_failed("Dead Air", t.player_heart_reason_refused())
        );
        assert_eq!(
            text(&[one.clone(), one.clone()]),
            t.player_hearts_failed(2, t.player_hearts_reason_gone())
        );
        assert_eq!(
            text(&[one, off]),
            t.player_hearts_failed(2, t.player_heart_reason_refused())
        );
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
            // The one thing to do has the main look, with its picture.
            let html = dioxus_ssr::render(&dom);
            let button = &html[html.find("<button").unwrap()..];
            assert!(
                button.contains("bg-beet-leaf-solid") && button.contains("<svg"),
                "{why:?}: {button}"
            );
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
