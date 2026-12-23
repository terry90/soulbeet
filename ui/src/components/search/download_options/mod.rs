//! The Download options page: the sources a search found, the songs to take from them, and one bar
//! that sends them and says what became of each.
//!
//! The view around it gives its own padding in `--page-side` and `--page-end`, so that the bar of a
//! narrow page can go from edge to edge and down to the player.

use dioxus::prelude::*;
use shared::source_pick::{LeftOut, Missing, NoAnswer, PickView, Service};
use soulbeet_i18n::{use_i18n, Translator};

mod bar;
mod card;
mod controller;
mod filters;
pub(super) mod focus;
mod notice;
#[cfg(test)]
mod tests;
mod words;

pub use controller::{
    use_pick_session, use_source_pick, Pending, PickHandle, PickMessage, PickServer, PickSession,
};
pub use notice::{use_pick_notice, OneSongRefusal, PickNotice, PickNoticeCard};
pub use words::one_song_message;

use super::{use_focus_after_press, NoticeButton, NoticeCard, NOTICE_TITLE_ID};
use crate::components::downloads::{DetailsDialog, RowDetails};
use crate::{ChangingWords, IconChevronDown, IconChevronLeft, IconChevronUp, IconLoader};
use bar::Bar;
use card::SourceCard;
use filters::{FilterButton, FilterLine};

/// From this width of the page on, the filters and the bar have a line of their own.
const WIDE_PX: f64 = 700.0;

const TITLE_ID: &str = "download-options-title";
const RESULT_ID: &str = "download-options-result";
const COUNT_ID: &str = "download-options-count";
const BAR_ID: &str = "download-options-bar";
/// Text that is a button, as large as a finger.
const TEXT_BUTTON: &str = "min-h-[44px] shrink-0 inline-flex items-center text-[13px] font-medium whitespace-nowrap text-beet-text-secondary hover:text-beet-text-primary transition-colors cursor-pointer aria-disabled:opacity-50 aria-disabled:cursor-default";
/// The line under the title.
const LINE: &str =
    "w-full min-h-[44px] text-left text-[13px] leading-[20px] text-beet-text-secondary";

/// What gets the focus when the head of the page is another one.
#[derive(Clone, PartialEq)]
enum NextFocus {
    Title,
    /// The row of a song, by its key.
    Song(String),
    /// Nobody asked for the head, an answer took the other source away.
    Result,
}

/// From this width of the page on, the filters have a line of their own.
pub(super) fn is_wide(page: &Event<ResizeData>) -> bool {
    (page.get_border_box_size()).is_ok_and(|size| size.width >= WIDE_PX)
}

/// They are for the sources of the page, not for those of a missing song.
fn has_filters(view: &PickView) -> bool {
    view.other_source.is_none() && (!view.cards.is_empty() || view.filters.active > 0)
}

/// The filters of an embedded page, for the title of the page around it while that is narrow.
#[component]
pub(super) fn TitleFilters(pick: PickHandle, title: &'static str) -> Element {
    match pick.view().filter(has_filters) {
        Some(view) => rsx! {
            FilterButton { pick, filters: view.filters, title }
        },
        None => rsx! {},
    }
}

/// Shows the line of the count above the bar, on a page that is too low for both.
pub(super) fn bring_count_into_sight() {
    focus::into_sight(COUNT_ID, BAR_ID);
}

/// Why nothing can be searched for or sent now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickHeld {
    OfflineOnly,
    NoConnection,
}

impl PickHeld {
    /// `holds_requests` is what the list of transfers says of its connection.
    pub fn of(offline_only: bool, holds_requests: bool) -> Option<Self> {
        match (offline_only, holds_requests) {
            (true, _) => Some(Self::OfflineOnly),
            (false, true) => Some(Self::NoConnection),
            (false, false) => None,
        }
    }

    pub fn why(self, t: Translator) -> &'static str {
        match self {
            Self::OfflineOnly => t.modal_offline_refused(),
            Self::NoConnection => t.search_held_no_connection(),
        }
    }
}

pub fn use_pick_held(
    offline_only: impl Fn() -> bool + 'static,
    holds_requests: impl Fn() -> bool + 'static,
) -> Memo<Option<PickHeld>> {
    use_memo(move || PickHeld::of(offline_only(), holds_requests()))
}

/// Shows what `pick` opened, and nothing while it is closed.
#[component]
pub fn DownloadOptions(
    pick: PickHandle,
    /// Part of a page that has its own head and its own width.
    #[props(default)]
    embedded: bool,
    /// What becomes of the songs that are picked here.
    #[props(default)]
    footer_note: Option<String>,
    #[props(default)] held: Option<PickHeld>,
    /// Where services are switched on, for a listener who can do that here.
    #[props(default)]
    on_settings: Option<Callback>,
    on_view_transfers: EventHandler,
) -> Element {
    let t = use_i18n();
    let mut wide = use_signal(|| false);
    let mut unavailable_open = use_signal(|| false);
    let mut details = use_signal(|| None::<RowDetails>);
    let mut next_focus = use_hook(|| CopyValue::new(NextFocus::Title));

    use_hook(|| pick.came_into_sight());
    use_drop(move || pick.went_out_of_sight());

    let mut seen = use_hook(|| CopyValue::new(pick.answers()));
    use_effect(move || {
        let answers = pick.answers();
        let is_new = seen() != answers;
        seen.set(answers);
        if is_new && answers > 0 {
            focus::on_id(RESULT_ID);
        }
    });

    let view = pick.view();
    let buttons = view.as_ref().map(|view| {
        let count_opens = !view.searching && !view.unavailable.is_empty();
        (view.no_answer, view.nothing_found, count_opens)
    });
    let is_other = view
        .as_ref()
        .is_some_and(|view| view.other_source.is_some());
    let is_missed = view.as_ref().is_some_and(|view| view.no_answer.is_some());
    let heading = match (is_other, is_missed) {
        (true, _) => TITLE_ID,
        (false, true) => NOTICE_TITLE_ID,
        (false, false) => COUNT_ID,
    };
    let pressed = use_focus_after_press(pick.round(), buttons, heading);
    // Asks one service or all of them.
    let on_again = use_callback(move |service: Option<String>| {
        pressed.call(());
        match service {
            Some(service) => pick.ask_again(service),
            None => pick.search_again(),
        }
    });

    let Some(view) = view else {
        return rsx! {};
    };
    let is_wide = wide();
    let back = move |()| match is_other {
        true => {
            let song = pick.leave_other_source();
            match song {
                Some(song) if embedded => focus::on_song(&song),
                song => next_focus.set(song.map_or(NextFocus::Title, NextFocus::Song)),
            }
        }
        false => pick.go_back(),
    };
    let title = match is_other {
        true => t.search_choose_other_source(),
        false => t.search_download_options(),
    };
    let has_filters = has_filters(&view);
    let is_empty = view.nothing_found || is_missed;
    let why_hidden = view.left_out == Some(LeftOut::Lossy)
        && !view.searching
        && (is_other || !is_empty)
        && !is_missed;

    rsx! {
        div {
            class: "grow flex flex-col w-full",
            class: if !embedded { "max-w-[768px] mx-auto" },
            "data-testid": "download-options",
            onresize: move |e: Event<ResizeData>| {
                let now = self::is_wide(&e);
                if *wide.peek() != now {
                    wide.set(now);
                }
            },
            if !embedded || is_other {
                Head { key: "{title}", title,
                    on_back: back,
                    on_shown: move |()| {
                        let next = match is_other {
                            true => NextFocus::Title,
                            false => next_focus.peek().clone(),
                        };
                        match next {
                            NextFocus::Title => focus::on_id(TITLE_ID),
                            NextFocus::Song(song) => focus::on_song(&song),
                            NextFocus::Result => focus::on_id(RESULT_ID),
                        }
                        next_focus.set(NextFocus::Result);
                    },
                    if has_filters && !is_wide {
                        FilterButton { pick, filters: view.filters.clone(), title }
                    }
                }
            }
            if let Some(missing) = &view.other_source {
                ForSongs { missing: missing.clone() }
            } else if !is_missed {
                SourcesLine {
                    view: view.clone(),
                    open: unavailable_open(),
                    embedded,
                    on_toggle: move |()| unavailable_open.toggle(),
                }
                if unavailable_open() && !view.searching && !view.unavailable.is_empty() {
                    div { class: "mb-[16px]",
                        Unavailable { services: view.unavailable.clone(), wide: is_wide, held, on_again }
                    }
                }
            }
            if has_filters && is_wide {
                FilterLine { pick, filters: view.filters.clone() }
            }
            div { class: "grid gap-[12px]", class: if embedded && is_wide && !has_filters { "mt-[4px]" },
                for card in view.cards.clone() {
                    div { key: "{card.key}", class: "contents",
                        if card.starts_lossy {
                            p { class: "text-[13px] leading-[19.5px] text-beet-text-secondary",
                                "{t.search_lossy_from(&card.service.name)}"
                            }
                        }
                        SourceCard {
                            pick,
                            card,
                            wide: is_wide,
                            sending: view.sending,
                            on_details: move |shown| details.set(Some(shown)),
                        }
                    }
                }
                if is_missed {
                    NobodyAnswered { view: view.clone(), held, on_settings, on_again }
                } else if is_empty {
                    NothingFound { view: view.clone(), held, on_again }
                }
                // Below the sources, so that none of them moves when a search ends.
                if is_other && view.searching {
                    div { class: "min-h-[28px] flex items-center", Searching {} }
                } else if is_other && !view.unavailable.is_empty() {
                    Unavailable { services: view.unavailable.clone(), wide: is_wide, held, on_again }
                }
            }
            if why_hidden {
                p { class: "mt-[12px] text-[13px] leading-[19.5px] text-beet-text-secondary",
                    "{t.search_lossy_hidden_note()}"
                }
            }
            if let Some(note) = footer_note.filter(|_| !is_empty) {
                p { class: "mt-[12px] text-[12px] leading-[18px] text-beet-text-tertiary", "{note}" }
            }
            p { class: "sr-only", role: "status", "{words::announced(t, &view, on_settings.is_some())}" }
            div { class: "h-[16px] shrink-0" }
            if is_other || !is_empty {
                Bar {
                    pick,
                    view,
                    wide: is_wide,
                    held,
                    on_back: back,
                    on_view_transfers,
                }
            }
        }
        if let Some(shown) = details() {
            DetailsDialog { details: shown, on_close: move |_| details.set(None) }
        }
    }
}

/// `children` stand at its right end.
#[component]
fn Head(
    title: &'static str,
    on_back: EventHandler,
    on_shown: EventHandler,
    children: Element,
) -> Element {
    let t = use_i18n();
    rsx! {
        div { class: "relative flex items-center min-h-[44px]",
            button {
                r#type: "button",
                class: "-ml-[14px] -mr-[10px] w-[44px] h-[44px] shrink-0 rounded-full inline-flex items-center justify-center text-beet-text-primary cursor-pointer",
                aria_label: t.modal_back(),
                onclick: move |_| on_back.call(()),
                IconChevronLeft { size: 20, class: "-translate-x-[5px]" }
            }
            h1 {
                id: TITLE_ID,
                tabindex: "-1",
                class: "min-w-0 flex-1 outline-none text-[20px] font-bold font-display leading-[1.2] tracking-[-0.015em] text-beet-text-primary [overflow-wrap:anywhere]",
                onmounted: move |_| on_shown.call(()),
                "{title}"
            }
            {children}
        }
    }
}

#[component]
fn Searching() -> Element {
    let t = use_i18n();
    rsx! {
        span { class: "min-h-[20px] flex items-center gap-[8px] text-[13px] leading-[20px] text-beet-text-secondary",
            IconLoader { size: 16 }
            "{t.search_searching_sources()}"
        }
    }
}

/// How many sources there are. It is as high as its longest words from the start, so that the
/// sources do not move when the search ends. Inside another page the words always stand 12 px above
/// the sources.
#[component]
fn SourcesLine(view: PickView, open: bool, embedded: bool, on_toggle: EventHandler) -> Element {
    let t = use_i18n();
    let can_open = !view.searching && !view.unavailable.is_empty();
    let place = match embedded {
        true => "grid items-end pt-[8px] pb-[12px]",
        false => "grid items-center py-[8px]",
    };
    let line = rsx! {
        span { class: "col-start-1 row-start-1 min-w-0 pr-[18px]",
            ChangingWords { words: words::sources_lines(t, &view), showing: "" }
        }
        if view.searching {
            span { class: "col-start-1 row-start-1", Searching {} }
        } else {
            span { class: "col-start-1 row-start-1 min-w-0 flex items-center gap-[4px]",
                span { class: "min-w-0 [overflow-wrap:anywhere]", "{words::sources_line(t, &view)}" }
                if can_open && open {
                    IconChevronUp { size: 14 }
                } else if can_open {
                    IconChevronDown { size: 14 }
                }
            }
        }
    };
    rsx! {
        if can_open {
            button {
                id: COUNT_ID,
                r#type: "button",
                class: "{LINE} {place} cursor-pointer",
                aria_expanded: open,
                onclick: move |_| on_toggle.call(()),
                {line}
            }
        } else {
            div { id: COUNT_ID, tabindex: "-1", class: "{LINE} {place} outline-none", {line} }
        }
    }
}

/// The songs another source is looked for.
#[component]
fn ForSongs(missing: Missing) -> Element {
    let t = use_i18n();
    let (before, song, after) = words::for_songs(t, &missing);
    rsx! {
        p { class: "{LINE} py-[8px] flex items-center !text-[14px]",
            span { class: "min-w-0 [overflow-wrap:anywhere]",
                "{before}"
                span { class: "font-semibold text-beet-text-primary", "{song}" }
                "{after}"
            }
        }
    }
}

/// The services that did not answer.
#[component]
fn Unavailable(
    services: Vec<Service>,
    wide: bool,
    held: Option<PickHeld>,
    on_again: Callback<Option<String>>,
) -> Element {
    let t = use_i18n();
    rsx! {
        ul { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle divide-y divide-beet-border-subtle",
            for service in services {
                li {
                    key: "{service.id}",
                    class: "flex items-center gap-[12px] min-h-[44px] text-[13px] leading-[19px] text-beet-text-secondary",
                    class: if wide { "px-[16px]" } else { "px-[14px]" },
                    span { class: "min-w-0 flex-1 [overflow-wrap:anywhere]",
                        span { class: "font-medium text-beet-text-primary", "{service.name}" }
                        " · {t.search_source_no_answer()}"
                    }
                    button {
                        r#type: "button",
                        class: TEXT_BUTTON,
                        aria_label: "{t.downloads_try_again()}: {service.name}",
                        aria_disabled: held.is_some(),
                        onclick: move |_| {
                            if held.is_none() {
                                on_again.call(Some(service.id.clone()));
                            }
                        },
                        "{t.downloads_try_again()}"
                    }
                }
            }
        }
    }
}

/// Nobody could say whether there are sources, which is not the same as none.
#[component]
fn NobodyAnswered(
    view: PickView,
    held: Option<PickHeld>,
    on_settings: Option<Callback>,
    on_again: Callback<Option<String>>,
) -> Element {
    let t = use_i18n();
    let try_again = use_callback(move |()| on_again.call(None));
    let Some((title, detail)) = words::no_answer(t, &view, on_settings.is_some()) else {
        return rsx! {};
    };
    let button = match (view.no_answer, on_settings) {
        // With another source to choose the button is in the bar.
        _ if view.other_source.is_some() => None,
        (Some(NoAnswer::NoneOn), Some(on_settings)) => {
            Some(NoticeButton::OpenSettings(on_settings))
        }
        _ => Some(NoticeButton::TryAgain {
            working: view.searching,
            onclick: try_again,
        }),
    };
    let held = held
        .filter(|_| button.is_some())
        .map(|held| held.why(t));
    rsx! {
        NoticeCard { title, detail, away: true, button, held }
    }
}

#[component]
fn NothingFound(
    view: PickView,
    held: Option<PickHeld>,
    on_again: Callback<Option<String>>,
) -> Element {
    let t = use_i18n();
    let try_again = use_callback(move |()| on_again.call(None));
    let (title, detail) = words::nothing_found(t, &view);
    // With another source to choose the button is in the bar.
    let button = (view.other_source.is_none()).then_some(NoticeButton::TryAgain {
        working: false,
        onclick: try_again,
    });
    let held = held
        .filter(|_| button.is_some())
        .map(|held| held.why(t));
    rsx! {
        NoticeCard { title, detail, button, held }
    }
}
