//! The filter, the order and the buttons above a list of songs, the line under them and the
//! place for more songs at the end.

use dioxus::prelude::*;
use shared::navidrome::LibrarySongSort;
use soulbeet_i18n::format::format_number;
use soulbeet_i18n::{use_i18n, Translator};

use super::focus::{focus_line, use_kept_focus, PassingButton};
use super::{SongListHandle, SongListLine, SongRow};
use crate::{
    ButtonVariant, ChangingWords, IconChevronDown, IconChevronUp, IconLoader, IconPlay,
    IconRefreshCw, IconSearch, IconShuffle, IconX, ListStatus, ListStatusText, ListStatusTone,
    SelectOption, StudioSelect,
};

const GAP: f64 = 8.0;
/// Round buttons on a phone, where Refresh never has its word.
const CIRCLE_ON_PHONE: f64 = 44.0;
/// From here on the buttons stand beside the filter.
const ONE_ROW: f64 = 960.0;
const NARROWEST_FILTER: f64 = 240.0;
const SORT_ON_WIDE: f64 = 192.0;

fn sort_label(sort: LibrarySongSort, t: Translator) -> &'static str {
    match sort {
        LibrarySongSort::Title => t.library_sort_title(),
        LibrarySongSort::Artist => t.library_sort_artist(),
        LibrarySongSort::Album => t.library_sort_album(),
        LibrarySongSort::RecentlyAdded => t.library_sort_recently_added(),
        LibrarySongSort::PlayCount => t.library_sort_frequent(),
        LibrarySongSort::Rating => t.library_sort_rating(),
        LibrarySongSort::Year => t.library_sort_year(),
        LibrarySongSort::Duration => t.library_sort_duration(),
    }
}

/// What the line above the songs says, in the listener's language.
fn line_text(line: &SongListLine, t: Translator) -> (ListStatusText, ListStatusTone) {
    use ListStatusTone::{Busy, Quiet, Warning};
    match line {
        SongListLine::Empty => (ListStatusText::default(), Quiet),
        SongListLine::Count { total, filtered } => {
            let count = format_number(t.0, *total);
            let text = if *filtered {
                t.library_matching_track_count(*total, count)
            } else {
                t.library_formatted_track_count(*total, count)
            };
            (text.into(), Quiet)
        }
        SongListLine::Searching(words) => (
            ListStatusText::quoting(words, |words| t.library_searching_for(words)),
            Busy,
        ),
        SongListLine::Sorting => (t.library_sorting_tracks().into(), Busy),
        SongListLine::LoadingAll => (t.library_loading_all_tracks().into(), Busy),
        SongListLine::SearchFailed(words) => (
            ListStatusText::quoting(words, |words| t.library_search_failed(words)),
            Warning,
        ),
        SongListLine::SortFailed => (t.library_sort_failed().into(), Warning),
        SongListLine::LoadFailed => (t.library_load_tracks_failed().into(), Warning),
        SongListLine::RefreshFailed { updated_at } => {
            (t.library_refresh_failed(updated_at).into(), Warning)
        }
        SongListLine::Offline => (t.modal_offline_only().into(), Quiet),
    }
}

/// Which buttons keep their word in a given room.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Words {
    play: bool,
    shuffle: bool,
    refresh: bool,
}

/// Widths of the buttons with their words.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct Widths {
    direction: f64,
    play: f64,
    shuffle: f64,
    refresh: f64,
}

impl Widths {
    /// Shuffle loses its word first, then Play All, so the buttons never take another row.
    fn words(self, room: f64, phone: bool) -> Words {
        // Sizes are rounded to fractions of a pixel.
        let room = room + 0.5;
        if phone {
            let play = self.play + GAP + CIRCLE_ON_PHONE + GAP + CIRCLE_ON_PHONE <= room;
            let shuffle = self.play + GAP + self.shuffle + GAP + CIRCLE_ON_PHONE <= room;
            return Words {
                play,
                shuffle: play && shuffle,
                refresh: false,
            };
        }
        let buttons = self.play + GAP + self.shuffle + GAP + self.refresh;
        let tools = NARROWEST_FILTER + GAP + SORT_ON_WIDE + GAP + self.direction + GAP;
        Words {
            play: true,
            shuffle: true,
            refresh: room < ONE_ROW || tools + buttons <= room,
        }
    }
}

pub(crate) const PILL: &str = "inline-flex items-center justify-center gap-[8px] h-[44px] sm:h-[40px] rounded-full border text-[14px] leading-[20px] transition-[color,background-color,border-color,filter]";
pub(crate) const ONE_LINE: &str = "shrink-0 whitespace-nowrap";
const CIRCLE: &str = "w-[44px] sm:w-[40px]";
pub(crate) const WORDED: &str = "px-[16px]";

fn cursor(held: bool, working: bool) -> &'static str {
    match (held, working) {
        (true, _) => "opacity-50 cursor-default",
        (false, true) => "cursor-default",
        (false, false) => "cursor-pointer",
    }
}

/// A round button with an icon, and with its word where there is room for it.
#[component]
pub(crate) fn ToolButton(
    word: String,
    title: String,
    worded: bool,
    /// Not usable now. It keeps its size and its place in the order of the keys.
    held: bool,
    working: bool,
    /// Its own icon turns while it works.
    #[props(default)]
    turns: bool,
    /// Another button does the same now. Only its place stays.
    #[props(default)]
    left_out: bool,
    class: String,
    onclick: EventHandler<()>,
    #[props(default)] on_focus: Option<EventHandler<bool>>,
    icon: Element,
) -> Element {
    let size = if worded { WORDED } else { CIRCLE };
    let cursor = cursor(held, working);
    rsx! {
        button {
            r#type: "button",
            title,
            aria_label: (!worded).then(|| word.clone()),
            aria_disabled: (held || working).then_some("true"),
            aria_busy: working.then_some("true"),
            class: "{PILL} {ONE_LINE} {size} {cursor} {class}",
            class: if left_out { "invisible" },
            onclick: move |_| {
                if !held && !working {
                    onclick.call(());
                }
            },
            onfocus: move |_| {
                if let Some(focus) = on_focus {
                    focus.call(true);
                }
            },
            onblur: move |_| {
                if let Some(focus) = on_focus {
                    focus.call(false);
                }
            },
            if working && turns {
                span { class: "inline-flex animate-spin motion-reduce:animate-none", {icon} }
            } else if working {
                IconLoader { size: 16 }
            } else {
                {icon}
            }
            if worded {
                span { "{word}" }
            }
        }
    }
}

/// Everything above the songs of a list, the line that is always there included.
#[component]
pub fn SongListTools<R: SongRow>(
    list: SongListHandle<R>,
    /// The songs cannot be asked for now.
    #[props(default)]
    disabled: bool,
    /// Where nothing else brings new songs in.
    #[props(default)]
    with_refresh: bool,
) -> Element {
    let t = use_i18n();
    let mut room = use_signal(|| f64::INFINITY);
    let mut phone = use_signal(|| false);
    let mut widths = use_signal(Widths::default);
    let words = use_memo(move || widths().words(room(), phone()));
    let width = |e: &Event<ResizeData>| e.get_border_box_size().map(|size| size.width);

    let typed = list.typed();
    let songs = list.read();
    let query = songs.query().clone();
    let preparing = songs.preparing();
    let playable = songs.playable().is_some();
    // Nothing to play has no main button, so that the one that helps stands out.
    let play_look = if songs.songs().is_empty() {
        ButtonVariant::Secondary.classes().to_string()
    } else {
        format!("border-transparent {}", ButtonVariant::Primary.classes())
    };
    let pending = songs.pending();
    let refreshing = songs.refreshing();
    let retries_elsewhere = songs.offers_retry();
    let most = list.queue_limit().max(songs.songs().len());
    let all_fit = songs.total().is_none_or(|total| total <= most as u64);
    drop(songs);
    let (play_title, shuffle_title) = if all_fit {
        (
            t.library_play_all_matching().to_string(),
            t.library_shuffle_all_matching().to_string(),
        )
    } else {
        let most = format_number(t.0, most as u64);
        (
            t.library_play_up_to_matching(&most),
            t.library_shuffle_up_to_matching(&most),
        )
    };
    let options: Vec<SelectOption> = LibrarySongSort::ALL
        .iter()
        .map(|s| SelectOption::new(s.as_navidrome_sort(), sort_label(*s, t)))
        .collect();
    let directions = [t.library_sort_asc_short(), t.library_sort_desc_short()];
    let direction = if query.ascending {
        rsx! { IconChevronUp { size: 16 } }
    } else {
        rsx! { IconChevronDown { size: 16 } }
    };

    rsx! {
        div {
            // Older browsers draw a container as a layer, and the open list of orders with it.
            class: "relative z-10 @container",
            onresize: move |e: Event<ResizeData>| {
                if let Ok(width) = width(&e) {
                    room.set(width);
                }
            },
            // The buttons with their words, measured and never shown.
            div { class: "absolute inset-x-0 h-0 overflow-hidden invisible", aria_hidden: "true",
                span {
                    class: "block w-[1px] sm:w-0",
                    onresize: move |e: Event<ResizeData>| {
                        if let Ok(width) = width(&e) {
                            phone.set(width > 0.0);
                        }
                    },
                }
                div { class: "flex w-max",
                    for (place, word) in [t.share_play_all(), t.player_shuffle(), t.modal_refresh()].into_iter().enumerate() {
                        span {
                            key: "{place}",
                            class: "{PILL} {ONE_LINE} {WORDED}",
                            class: if place == 0 { "font-semibold" } else { "font-medium" },
                            onresize: move |e: Event<ResizeData>| {
                                if let Ok(width) = width(&e) {
                                    let mut widths = widths.write();
                                    match place {
                                        0 => widths.play = width,
                                        1 => widths.shuffle = width,
                                        _ => widths.refresh = width,
                                    }
                                }
                            },
                            span { class: "w-[16px]" }
                            "{word}"
                        }
                    }
                }
            }
            div { class: "flex flex-wrap items-center gap-[8px]",
                div { class: "relative basis-full sm:basis-[240px] sm:grow min-w-0",
                    span { class: "pointer-events-none absolute left-[12px] top-1/2 -translate-y-1/2 text-beet-text-tertiary inline-flex",
                        IconSearch { size: 16 }
                    }
                    input {
                        r#type: "search",
                        "data-search-input": "true",
                        value: "{typed}",
                        disabled,
                        placeholder: t.library_filter_tracks_placeholder(),
                        aria_label: t.library_filter_tracks_aria(),
                        class: "w-full h-[44px] sm:h-[40px] pl-[36px] pr-[44px] rounded-[8px] bg-beet-surface border border-beet-border-default focus:border-beet-leaf-solid/60 focus:outline-none text-[14px] text-beet-text-primary placeholder:text-beet-text-tertiary text-ellipsis [&::-webkit-search-cancel-button]:hidden disabled:opacity-50 transition-colors",
                        onmounted: move |evt| list.field_mounted(evt.data()),
                        oninput: move |evt| list.type_filter(evt.value()),
                        onkeydown: move |evt: KeyboardEvent| match evt.key() {
                            Key::Enter => list.submit(),
                            Key::Escape if !list.peek().query().text.is_empty() || !list.typed().is_empty() => {
                                evt.prevent_default();
                                evt.stop_propagation();
                                list.clear_filter();
                            }
                            _ => {}
                        },
                    }
                    if !typed.is_empty() && !disabled {
                        button {
                            r#type: "button",
                            aria_label: t.library_clear_track_filter(),
                            title: t.library_clear_filter(),
                            class: "absolute right-0 top-0 w-[44px] h-[44px] sm:w-[40px] sm:h-[40px] rounded-[8px] inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-text-primary cursor-pointer transition-colors",
                            onclick: move |_| {
                                list.clear_filter();
                                list.focus_field();
                            },
                            IconX { size: 16 }
                        }
                    }
                }
                div { class: "flex basis-full sm:basis-auto items-center gap-[8px] min-w-0",
                    // A long name ends in dots here and is whole in the open list.
                    div { class: "flex-1 min-w-0 sm:flex-none sm:w-[192px]", title: sort_label(query.sort, t),
                        StudioSelect {
                            value: query.sort.as_navidrome_sort(),
                            options,
                            aria_label: t.library_sort_tracks_aria(),
                            disabled,
                            on_change: move |value: String| {
                                if let Some(sort) = LibrarySongSort::from_navidrome_sort(&value) {
                                    list.sort_by(sort);
                                }
                            },
                        }
                    }
                    button {
                        r#type: "button",
                        disabled,
                        aria_label: if query.ascending { t.library_sort_asc_aria() } else { t.library_sort_desc_aria() },
                        title: if query.ascending { t.library_sort_asc_title() } else { t.library_sort_desc_title() },
                        class: "inline-flex items-center shrink-0 h-[44px] sm:h-[40px] px-[12px] rounded-[8px] border text-[13px] font-medium whitespace-nowrap bg-beet-surface border-beet-border-default hover:border-beet-border-strong text-beet-text-secondary hover:text-beet-text-primary cursor-pointer disabled:opacity-50 disabled:cursor-default transition-colors",
                        onresize: move |e: Event<ResizeData>| {
                            if let Ok(width) = width(&e) {
                                widths.write().direction = width;
                            }
                        },
                        onclick: move |_| list.reverse(),
                        ChangingWords {
                            words: directions.map(str::to_string).to_vec(),
                            showing: directions[usize::from(!query.ascending)],
                            icon: direction,
                            // The arrow and the start of the word stay where they are.
                            align: "items-center justify-items-start",
                        }
                    }
                }
                div { class: "flex basis-full @[960px]:basis-auto items-center gap-[8px]",
                    ToolButton {
                        word: t.share_play_all(),
                        title: play_title,
                        worded: words().play,
                        held: disabled || !playable || preparing == Some(true),
                        working: preparing == Some(false),
                        class: play_look,
                        onclick: move |_| list.play(false),
                        icon: rsx! { IconPlay { size: 16, filled: true } },
                    }
                    ToolButton {
                        word: t.player_shuffle(),
                        title: shuffle_title,
                        worded: words().shuffle,
                        held: disabled || !playable || preparing == Some(false),
                        working: preparing == Some(true),
                        class: ButtonVariant::Secondary.classes(),
                        onclick: move |_| list.play(true),
                        icon: rsx! { IconShuffle { size: 16 } },
                    }
                    if with_refresh {
                        ToolButton {
                            word: t.modal_refresh(),
                            title: t.library_refresh_tracks(),
                            worded: !phone() && words().refresh,
                            held: disabled || pending,
                            working: refreshing,
                            left_out: retries_elsewhere,
                            class: "ml-auto sm:ml-0 font-medium bg-beet-surface border-beet-border-default hover:border-beet-border-strong text-beet-text-secondary hover:text-beet-text-primary",
                            onclick: move |_| list.submit(),
                            on_focus: move |here| list.focus_on(PassingButton::Refresh, here),
                            icon: rsx! { IconRefreshCw { size: 16 } },
                        }
                    }
                }
            }
        }
        SongListStatus { list }
    }
}

#[component]
fn SongListStatus<R: SongRow>(list: SongListHandle<R>) -> Element {
    let t = use_i18n();
    use_kept_focus(list);
    let line = list.read().line();
    let (text, tone) = line_text(&line, t);
    let failed = tone == ListStatusTone::Warning;
    rsx! {
        ListStatus {
            text,
            tone,
            said_below: matches!(line, SongListLine::Count { total: 0, .. }),
            on_retry: failed.then(|| EventHandler::new(move |()| {
                focus_line();
                if list.peek().settled() {
                    list.refresh();
                } else {
                    list.retry();
                }
            })),
        }
    }
}

/// The place under the last song: more of them, or trying again. Nothing once all are there.
#[component]
pub fn SongListMore<R: SongRow>(list: SongListHandle<R>, #[props(default)] disabled: bool) -> Element {
    let t = use_i18n();
    let songs = list.read();
    let (loading, failed) = (songs.loading_more(), songs.more_failed());
    if !songs.has_more() {
        return rsx! {};
    }
    let shown = format_number(t.0, songs.songs().len() as u64);
    let total = format_number(t.0, songs.total().unwrap_or_default());
    drop(songs);
    let more = t.library_load_more_tracks_of(shown, total);
    let working = t.modal_loading_more().to_string();
    let showing = if loading {
        working.clone()
    } else if failed {
        t.modal_retry().to_string()
    } else {
        more.clone()
    };
    let cursor = cursor(disabled, loading);
    rsx! {
        div { class: "flex items-center justify-center h-[48px]",
            button {
                r#type: "button",
                title: failed.then(|| t.library_load_more_failed()),
                aria_disabled: (disabled || loading).then_some("true"),
                aria_busy: loading.then_some("true"),
                class: "{PILL} max-w-full {WORDED} {cursor} font-medium {ButtonVariant::Secondary.classes()}",
                onclick: move |_| {
                    if !disabled && !loading {
                        list.load_more();
                    }
                },
                onfocus: move |_| list.focus_on(PassingButton::More, true),
                onblur: move |_| list.focus_on(PassingButton::More, false),
                ChangingWords { words: vec![more, t.modal_retry().to_string()], showing, working }
            }
            span { class: "sr-only", role: "status", aria_live: "polite",
                if failed && !loading {
                    "{t.library_load_more_failed()}"
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::song_list::{
        use_song_list, SongListEmpty, SongListLimits, SongListPlace, SongPage, SongPageRequest,
        SongSource,
    };
    use crate::{opening_tag, settle, LocalPlayerProvider};
    use shared::navidrome::LibrarySongItem;
    use soulbeet_i18n::Locale;
    use std::cell::{Cell, RefCell};

    type Handle = SongListHandle<LibrarySongItem>;

    thread_local! {
        static LIST: RefCell<Option<Handle>> = const { RefCell::new(None) };
        static WHOLE_LIBRARY: Cell<Answer> = const { Cell::new(Answer::Songs) };
    }

    #[derive(Clone, Copy)]
    enum Answer {
        Songs,
        NoSongs,
        Failure,
        Never,
    }

    /// 150 songs, four of them for "moth", none for "adagio". Nobody ever answers "slow", and
    /// "lost" and every second page fail.
    async fn library(request: SongPageRequest) -> Option<SongPage<LibrarySongItem>> {
        let (songs, total) = match request.query.text.as_str() {
            "" if request.offset == 0 && !request.query.ascending => std::future::pending().await,
            "" if request.offset == 0 => match WHOLE_LIBRARY.get() {
                Answer::Songs => (100, 150),
                Answer::NoSongs => (0, 0),
                Answer::Failure => return None,
                Answer::Never => std::future::pending().await,
            },
            "moth" => (4, 4),
            "adagio" => (0, 0),
            "slow" => std::future::pending().await,
            _ => return None,
        };
        let song = |n: u32| {
            serde_json::from_value(serde_json::json!({
                "id": format!("song-{n}"), "title": "Moth Lantern",
                "artist": "Hollow Pines", "album": "Night Garden"
            }))
            .unwrap()
        };
        Some(SongPage {
            songs: (0..songs).map(song).collect(),
            total,
        })
    }

    #[component]
    fn Library() -> Element {
        let limits = SongListLimits {
            request: 200,
            queue: 500,
            pause_ms: 0,
        };
        let place = || SongListPlace {
            source: Some(SongSource::default()),
            open: true,
            online: true,
            ..SongListPlace::default()
        };
        let list = use_song_list(limits, place, library, |_| {});
        use_hook(|| LIST.set(Some(list)));
        rsx! {
            SongListTools { list, with_refresh: true }
            if list.read().songs().is_empty() {
                SongListEmpty { list, "No music yet" }
            }
            SongListMore { list }
        }
    }

    fn open() -> VirtualDom {
        let mut dom = VirtualDom::new(|| rsx! { LocalPlayerProvider { Library {} } });
        dom.rebuild_in_place();
        settle(&mut dom);
        dom
    }

    fn act(dom: &mut VirtualDom, act: impl FnOnce(&mut Handle)) -> String {
        let mut list = LIST.with_borrow(|list| *list).unwrap();
        dom.in_scope(ScopeId::ROOT, || act(&mut list));
        settle(dom);
        dioxus_ssr::render(dom)
    }

    fn held(html: &str, title: &str) -> bool {
        opening_tag(html, &format!("title=\"{title}\"")).contains("aria-disabled=\"true\"")
    }

    /// Keeps its place without being there.
    fn left_out(html: &str, title: &str) -> bool {
        opening_tag(html, &format!("title=\"{title}\"")).contains("invisible")
    }

    /// What the line above the songs says to a screen reader.
    fn spoken(html: &str) -> &str {
        let line = html.split("data-list-status").nth(1).expect("the line");
        let words = line.split("aria-live=\"polite\">").nth(1).unwrap();
        words.split("</span>").next().unwrap()
    }

    const REFRESH: &str = "Refresh tracks";
    const PLAY: &str = "Play all matching tracks";
    const SHUFFLE: &str = "Shuffle all matching tracks";

    #[test]
    fn typing_holds_the_buttons_back_at_once_and_an_answer_frees_them() {
        let mut dom = open();
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("150 tracks"), "{html}");
        assert!(!held(&html, PLAY) && !held(&html, SHUFFLE), "{html}");

        let html = act(&mut dom, |list| list.type_filter("slow".into()));
        assert!(html.contains("Searching for “slow”…"), "{html}");
        assert!(held(&html, PLAY) && held(&html, SHUFFLE), "{html}");
        assert!(held(&html, REFRESH) && !left_out(&html, REFRESH), "{html}");
        assert!(!html.contains("Load More"), "{html}");

        let html = act(&mut dom, |list| {
            list.type_filter("moth".into());
            list.submit();
        });
        assert!(html.contains("4 matching tracks"), "{html}");
        assert!(!held(&html, PLAY) && !held(&html, SHUFFLE), "{html}");
        let html = act(&mut dom, SongListHandle::reverse);
        assert!(!held(&html, PLAY), "{html}");
    }

    #[test]
    fn no_match_is_a_count_and_plays_nothing() {
        let mut dom = open();
        let html = act(&mut dom, |list| {
            list.type_filter("adagio".into());
            list.submit();
        });
        assert!(html.contains("0 matching tracks"), "{html}");
        assert!(held(&html, PLAY) && !held(&html, REFRESH), "{html}");
        assert!(html.contains("No tracks match “adagio”"), "{html}");
        assert!(html.contains(">Clear filter</button>"), "{html}");
        assert_eq!(spoken(&html), "", "the words in the place of the songs are read already");

        let html = act(&mut dom, |list| {
            list.type_filter("lost".into());
            list.submit();
        });
        assert!(!html.contains("No tracks match"), "{html}");
        // Once to read, and once unseen to keep its room.
        assert_eq!(html.matches("search for “lost”").count(), 2, "{html}");
    }

    #[test]
    fn a_first_load_that_fails_is_no_empty_library() {
        WHOLE_LIBRARY.set(Answer::Failure);
        let mut dom = open();
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("load your tracks") && html.contains("Retry"), "{html}");
        assert!(left_out(&html, REFRESH), "{html}");
        assert!(!html.contains("0 tracks") && !html.contains("No music yet"), "{html}");
        assert!(held(&html, PLAY) && !html.contains("aria-busy"), "{html}");

        WHOLE_LIBRARY.set(Answer::Never);
        let html = act(&mut dom, SongListHandle::retry);
        assert!(html.contains("load your tracks") && html.contains("aria-busy"), "{html}");
    }

    #[test]
    fn an_empty_library_is_no_failed_search() {
        WHOLE_LIBRARY.set(Answer::NoSongs);
        let html = dioxus_ssr::render(&open());
        assert!(html.contains("No music yet"), "{html}");
        assert!(html.contains("0 tracks") && held(&html, PLAY), "{html}");
        assert!(!html.contains("Clear filter"), "{html}");
    }

    #[test]
    fn a_failed_search_has_one_button_for_each_way_out() {
        let mut dom = open();
        let html = act(&mut dom, |list| {
            list.type_filter("lost".into());
            list.submit();
        });
        assert!(html.contains("search for “lost”") && html.contains("text-beet-gold"), "{html}");
        assert_eq!(html.matches(">Retry</button>").count(), 1, "{html}");
        assert!(left_out(&html, REFRESH) && held(&html, PLAY), "{html}");
        assert_eq!(html.matches("title=\"Clear filter\"").count(), 1, "the X in the field: {html}");
        assert!(!html.contains(">Clear filter<"), "{html}");
        let html = act(&mut dom, SongListHandle::clear_filter);
        assert!(html.contains("150 tracks") && !held(&html, PLAY), "{html}");
        assert!(!left_out(&html, REFRESH), "{html}");
    }

    #[test]
    fn the_arrow_and_the_start_of_its_word_stay_where_they_are() {
        let html = dioxus_ssr::render(&open());
        let words = opening_tag(&html, "class=\"grid min-w-0");
        assert!(words.contains("justify-items-start"), "{words}");
        assert!(html.contains("placeholder=\"Title, artist, album\""), "{html}");
    }

    #[test]
    fn a_new_order_says_sorting_and_a_failed_page_offers_itself_again() {
        let mut dom = open();
        assert!(dioxus_ssr::render(&dom).contains("Load More Tracks (100 of 150)"));
        let html = act(&mut dom, |list| list.load_more());
        assert!(html.contains("load more tracks</span>"), "{html}");
        assert!(html.contains("150 tracks") && !held(&html, PLAY), "{html}");
        let html = act(&mut dom, SongListHandle::reverse);
        assert!(html.contains("Sorting…") && held(&html, PLAY), "{html}");
    }

    #[test]
    fn a_failed_refresh_leaves_the_songs_and_their_buttons_alone() {
        let mut dom = open();
        WHOLE_LIBRARY.set(Answer::Failure);
        let html = act(&mut dom, SongListHandle::submit);
        assert!(html.contains("refresh. Last updated "), "{html}");
        assert!(html.contains(">Retry</button>") && left_out(&html, REFRESH), "{html}");
        assert!(!held(&html, PLAY) && !held(&html, SHUFFLE), "{html}");
    }

    #[test]
    fn the_buttons_give_up_words_before_they_take_another_row() {
        let widths = |play, shuffle, refresh, direction| Widths {
            direction,
            play,
            shuffle,
            refresh,
        };
        let words = |play, shuffle, refresh| Words {
            play,
            shuffle,
            refresh,
        };
        let english = widths(108.0, 105.0, 101.0, 69.0);
        let german = widths(151.0, 105.0, 134.0, 67.0);
        let russian = widths(192.0, 146.0, 134.0, 87.0);
        assert_eq!(english.words(292.0, true), words(true, true, false));
        assert_eq!(german.words(292.0, true), words(true, false, false));
        assert_eq!(russian.words(292.0, true), words(false, false, false));
        assert_eq!(russian.words(362.0, true), words(true, false, false));
        assert_eq!(russian.words(720.0, false), words(true, true, true), "two rows");
        assert_eq!(russian.words(960.0, false), words(true, true, false));
        assert_eq!(russian.words(1_100.0, false), words(true, true, true));
        assert_eq!(english.words(960.0, false), words(true, true, true));
    }

    #[test]
    fn every_line_has_its_words_in_every_language() {
        let failed = SongListLine::RefreshFailed {
            updated_at: "14:32".into(),
        };
        for locale in Locale::ALL {
            let t = Translator(*locale);
            for line in [
                SongListLine::Searching("adagio".into()),
                SongListLine::SearchFailed("adagio".into()),
            ] {
                let text = format!("{:?}", line_text(&line, t).0);
                assert!(text.contains("adagio"), "{locale:?}: {text}");
            }
            let text = format!("{:?}", line_text(&failed, t).0);
            assert!(text.contains("14:32"), "{locale:?}: {text}");
        }
    }
}
