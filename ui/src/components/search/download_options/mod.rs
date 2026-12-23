//! The Download options page: the sources a search found, the songs to take from them, and one bar
//! that sends them and says what became of each.
//!
//! The view around it gives its own padding in `--page-side` and `--page-end`, so that the bar of a
//! narrow page can go from edge to edge and down to the player.

use dioxus::prelude::*;
use shared::source_pick::{LeftOut, Missing, NoAnswer, PickView, Service};
use soulbeet_i18n::use_i18n;

mod bar;
mod card;
mod controller;
mod filters;
pub(super) mod focus;
mod notice;
#[cfg(test)]
mod tests;
mod words;

pub use controller::{use_source_pick, Pending, PickHandle, PickMessage, PickServer};
pub use notice::{use_pick_notice, OneSongRefusal, PickNotice, PickNoticeCard};
pub use words::one_song_message;

use super::{NoticeButton, NoticeCard};
use crate::components::downloads::{DetailsDialog, RowDetails};
use crate::{ChangingWords, IconChevronDown, IconChevronLeft, IconChevronUp, IconLoader};
use bar::Bar;
use card::SourceCard;
use filters::{FilterButton, FilterLine};

/// From this width of the page on, the filters and the bar have a line of their own.
const WIDE_PX: f64 = 700.0;

const TITLE_ID: &str = "download-options-title";
const RESULT_ID: &str = "download-options-result";
/// Text that is a button, as large as a finger.
const TEXT_BUTTON: &str = "min-h-[44px] shrink-0 inline-flex items-center text-[13px] font-medium whitespace-nowrap text-beet-text-secondary hover:text-beet-text-primary transition-colors cursor-pointer aria-disabled:opacity-50 aria-disabled:cursor-default";
/// The line under the title.
const LINE: &str =
    "w-full min-h-[44px] py-[8px] text-left text-[13px] leading-[20px] text-beet-text-secondary";

/// What gets the focus when the head of the page is another one.
#[derive(Clone, PartialEq)]
enum NextFocus {
    Title,
    /// The row of a song, by its key.
    Song(String),
    /// Nobody asked for the head, an answer took the other source away.
    Result,
}

/// Why nothing can be searched for or sent now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickHeld {
    OfflineOnly,
    NoConnection,
}

/// `live` is the connection the transfers come through. Before the first one nobody can say
/// whether the server is there, so nothing is held back.
pub fn use_pick_held(
    offline_only: impl Fn() -> bool + 'static,
    live: impl Fn() -> bool + 'static,
) -> Memo<Option<PickHeld>> {
    let mut was_live = use_hook(|| CopyValue::new(false));
    use_memo(move || {
        let is_live = live();
        if is_live {
            was_live.set(true);
        }
        match (offline_only(), is_live || !was_live()) {
            (true, _) => Some(PickHeld::OfflineOnly),
            (false, false) => Some(PickHeld::NoConnection),
            (false, true) => None,
        }
    })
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

    let Some(view) = pick.view() else {
        return rsx! {};
    };
    let is_wide = wide();
    let is_other = view.other_source.is_some();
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
    // They are for the sources of the page, not for those of a missing song.
    let has_filters = !is_other && (!view.cards.is_empty() || view.filters.active > 0);
    let is_missed = view.no_answer.is_some();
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
                let now = e.get_border_box_size().is_ok_and(|size| size.width >= WIDE_PX);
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
                div { class: "flex items-center gap-[12px]",
                    SourcesLine {
                        view: view.clone(),
                        open: unavailable_open(),
                        on_toggle: move |()| unavailable_open.toggle(),
                    }
                    if embedded && has_filters && !is_wide {
                        FilterButton { pick, filters: view.filters.clone(), title: "" }
                    }
                }
                if unavailable_open() && !view.searching && !view.unavailable.is_empty() {
                    div { class: "mb-[16px]",
                        Unavailable { pick, services: view.unavailable.clone(), wide: is_wide, held }
                    }
                }
            }
            if has_filters && is_wide {
                FilterLine { pick, filters: view.filters.clone() }
            }
            div { class: "grid gap-[12px]",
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
                    NobodyAnswered { pick, view: view.clone(), held, on_settings }
                } else if is_empty {
                    NothingFound { pick, view: view.clone(), wide: is_wide, held }
                }
                // Below the sources, so that none of them moves when a search ends.
                if is_other && view.searching {
                    Searching {}
                } else if is_other && !view.unavailable.is_empty() {
                    Unavailable { pick, services: view.unavailable.clone(), wide: is_wide, held }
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
            p { class: "sr-only", role: "status", "{words::announced(t, &view)}" }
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
        span { class: "min-h-[28px] flex items-center gap-[8px] text-[13px] leading-[20px] text-beet-text-secondary",
            IconLoader { size: 16 }
            "{t.search_searching_sources()}"
        }
    }
}

/// How many sources there are. It is as high as its longest words from the start, so that the
/// sources do not move when the search ends.
#[component]
fn SourcesLine(view: PickView, open: bool, on_toggle: EventHandler) -> Element {
    let t = use_i18n();
    let can_open = !view.searching && !view.unavailable.is_empty();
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
                r#type: "button",
                class: "{LINE} grid items-center cursor-pointer",
                aria_expanded: open,
                onclick: move |_| on_toggle.call(()),
                {line}
            }
        } else {
            div { class: "{LINE} grid items-center", {line} }
        }
    }
}

/// The songs another source is looked for.
#[component]
fn ForSongs(missing: Missing) -> Element {
    let t = use_i18n();
    let (before, song, after) = words::for_songs(t, &missing);
    rsx! {
        p { class: "{LINE} flex items-center !text-[14px]",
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
    pick: PickHandle,
    services: Vec<Service>,
    wide: bool,
    held: Option<PickHeld>,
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
                                pick.ask_again(service.id.clone());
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
    pick: PickHandle,
    view: PickView,
    held: Option<PickHeld>,
    on_settings: Option<Callback>,
) -> Element {
    let t = use_i18n();
    let try_again = use_callback(move |()| pick.search_again());
    let Some((title, detail)) = words::no_answer(t, &view) else {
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
        .map(|held| words::held(t, held));
    rsx! {
        NoticeCard { title, detail, away: true, button, held }
    }
}

#[component]
fn NothingFound(pick: PickHandle, view: PickView, wide: bool, held: Option<PickHeld>) -> Element {
    let t = use_i18n();
    let (title, more) = words::nothing_found(t, &view);
    rsx! {
        div {
            class: "py-[14px] rounded-[12px] bg-beet-surface border border-beet-border-subtle",
            class: if wide { "px-[16px]" } else { "px-[14px]" },
            p { class: "text-[15px] font-semibold leading-[20.25px] text-beet-text-primary", "{title}" }
            if let Some(more) = more {
                p { class: "text-[13px] leading-[19.5px] text-beet-text-secondary", "{more}" }
            }
            // With another source to choose the button is in the bar.
            if view.other_source.is_none() {
                if let Some(held) = held {
                    p { class: "text-[13px] leading-[19.5px] text-beet-text-secondary", "{words::held(t, held)}" }
                }
                button {
                    r#type: "button",
                    class: "mt-[14px] min-h-[44px] px-[20px] rounded-full bg-beet-leaf-solid text-beet-leaf-ink text-[14px] font-semibold",
                    class: if held.is_none() { "cursor-pointer hover:brightness-105" } else { "opacity-50 cursor-default" },
                    aria_disabled: held.is_some(),
                    onclick: move |_| {
                        if held.is_none() {
                            pick.search_again();
                        }
                    },
                    "{t.android_search_search_again()}"
                }
            }
        }
    }
}
