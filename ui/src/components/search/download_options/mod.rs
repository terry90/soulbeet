//! The Download options page: the sources a search found, the songs to take from them, and one bar
//! that sends them and says what became of each.
//!
//! The view around it gives its own padding in `--page-side` and `--page-end`, so that the bar of a
//! narrow page can go from edge to edge and down to the player.

use dioxus::prelude::*;
use shared::source_pick::{LeftOut, PickBar, PickView};
use soulbeet_i18n::use_i18n;

mod bar;
mod card;
mod controller;
mod filters;
mod notice;
#[cfg(test)]
mod tests;
mod words;

pub use controller::{use_source_pick, Pending, PickHandle, PickMessage, PickServer, Transfers};
pub use notice::{use_pick_notice, PickNotice, PickNoticeCard};
pub use words::one_song_message;

use crate::components::downloads::{DetailsDialog, RowDetails};
use crate::{IconChevronDown, IconChevronLeft, IconChevronUp, IconLoader};
use bar::Bar;
use card::SourceCard;
use filters::{FilterButton, FilterLine};

/// From this width of the page on, the filters and the bar have a line of their own.
const WIDE_PX: f64 = 700.0;

const TITLE_ID: &str = "download-options-title";
const RESULT_ID: &str = "download-options-result";
/// Text that is a button, as large as a finger.
const TEXT_BUTTON: &str = "min-h-[44px] shrink-0 inline-flex items-center text-[13px] font-medium whitespace-nowrap text-beet-text-secondary hover:text-beet-text-primary transition-colors cursor-pointer aria-disabled:opacity-50 aria-disabled:cursor-default";

fn focus_script(find: String) -> String {
    format!(
        "requestAnimationFrame(() => {{ \
            const at = {find}; \
            at?.focus({{ preventScroll: true }}); \
            at?.scrollIntoView({{ block: 'nearest' }}); \
        }})"
    )
}

fn focus_id(id: &str) {
    document::eval(&focus_script(format!("document.getElementById('{id}')")));
}

fn focus_song(key: &str) {
    let key = serde_json::Value::from(key);
    document::eval(&focus_script(format!(
        "Array.from(document.querySelectorAll('[data-song]')).find((row) => row.dataset.song === {key})"
    )));
}

/// Shows what `pick` opened, and nothing while it is closed.
#[component]
pub fn DownloadOptions(
    pick: PickHandle,
    /// Part of a page that has its own head.
    #[props(default)]
    embedded: bool,
    #[props(default)] footer_note: Option<String>,
    /// False while the server is out of reach.
    #[props(default = true)]
    connected: bool,
    on_view_transfers: EventHandler,
) -> Element {
    let t = use_i18n();
    let mut wide = use_signal(|| false);
    let mut unavailable_open = use_signal(|| false);
    let mut details = use_signal(|| None::<RowDetails>);
    // The song to go back to with the page, else its title.
    let mut return_to = use_signal(|| None::<String>);

    let mut seen = use_hook(|| CopyValue::new(pick.answers()));
    use_effect(move || {
        let answers = pick.answers();
        let is_new = seen() != answers;
        seen.set(answers);
        if is_new && answers > 0 {
            focus_id(RESULT_ID);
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
                Some(song) if embedded => focus_song(&song),
                song => return_to.set(song),
            }
        }
        false => pick.close(),
    };
    let title = match is_other {
        true => t.search_choose_other_source(),
        false => t.search_download_options(),
    };
    let has_filters = !is_other && !view.cards.is_empty() || view.filters.active > 0;
    let announced = match &view.bar {
        PickBar::Result(result) => {
            let heading = words::heading(t, result.heading);
            format!("{heading}. {}", words::reasons(t, result, false))
        }
        PickBar::Choose { .. } => String::new(),
    };
    let is_empty = view.nothing_found;
    let why_hidden =
        view.left_out == Some(LeftOut::Lossy) && !view.searching && !(is_empty && !is_other);

    rsx! {
        div {
            class: "grow flex flex-col w-full max-w-[768px] mx-auto",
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
                    on_shown: move |()| match return_to.take() {
                        Some(song) => focus_song(&song),
                        None => focus_id(TITLE_ID),
                    },
                    if has_filters && !is_wide {
                        FilterButton { pick, filters: view.filters.clone(), title }
                    }
                }
            } else if has_filters && !is_wide {
                div { class: "flex justify-end",
                    FilterButton { pick, filters: view.filters.clone(), title: "" }
                }
            }
            SourcesLine {
                view: view.clone(),
                open: unavailable_open(),
                on_toggle: move |()| unavailable_open.toggle(),
            }
            if unavailable_open() && !view.unavailable.is_empty() {
                ul { class: "mb-[16px] rounded-[12px] bg-beet-surface border border-beet-border-subtle divide-y divide-beet-border-subtle",
                    for service in view.unavailable.clone() {
                        li {
                            key: "{service.id}",
                            class: "flex items-center gap-[12px] min-h-[44px] text-[13px] leading-[19px] text-beet-text-secondary",
                            class: if is_wide { "px-[16px]" } else { "px-[14px]" },
                            span { class: "min-w-0 flex-1 [overflow-wrap:anywhere]",
                                span { class: "font-medium text-beet-text-primary", "{service.name}" }
                                " · {t.search_source_no_answer()}"
                            }
                            button {
                                r#type: "button",
                                class: TEXT_BUTTON,
                                aria_label: "{t.downloads_try_again()}: {service.name}",
                                aria_disabled: !connected,
                                onclick: move |_| {
                                    if connected {
                                        pick.ask_again(service.id.clone());
                                    }
                                },
                                "{t.downloads_try_again()}"
                            }
                        }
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
                if is_empty {
                    NothingFound { pick, view: view.clone(), wide: is_wide, connected }
                }
            }
            if why_hidden {
                p { class: "mt-[12px] text-[13px] leading-[19.5px] text-beet-text-secondary",
                    "{t.search_lossy_hidden_note()}"
                }
            }
            if let Some(note) = footer_note {
                p { class: "mt-[12px] text-[12px] leading-[18px] text-beet-text-tertiary", "{note}" }
            }
            p { class: "sr-only", role: "status", "{announced}" }
            div { class: "h-[16px] shrink-0" }
            if is_other || !is_empty {
                Bar {
                    pick,
                    view,
                    wide: is_wide,
                    connected,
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

/// Always there, so that the sources do not move when the search ends.
#[component]
fn SourcesLine(view: PickView, open: bool, on_toggle: EventHandler) -> Element {
    let t = use_i18n();
    const LINE: &str =
        "w-full min-h-[44px] py-[8px] flex items-center gap-[4px] text-left text-[13px] leading-[20px] text-beet-text-secondary";
    if view.searching {
        return rsx! {
            div { class: "{LINE} !gap-[8px]", role: "status",
                IconLoader { size: 16 }
                "{t.search_searching_sources()}"
            }
        };
    }
    if let Some(missing) = view
        .other_source
        .as_ref()
        .filter(|_| view.unavailable.is_empty())
    {
        return rsx! {
            p { class: "{LINE} !text-[14px]", "{words::for_songs(t, missing)}" }
        };
    }
    let line = match &view.other_source {
        Some(missing) => words::for_songs(t, missing),
        None => String::new(),
    };
    let sources = words::sources_line(t, &view);
    rsx! {
        if !line.is_empty() {
            p { class: "{LINE} !text-[14px] !min-h-0 !pb-0", "{line}" }
        }
        if view.unavailable.is_empty() {
            p { class: LINE, "{sources}" }
        } else {
            button {
                r#type: "button",
                class: "{LINE} cursor-pointer",
                aria_expanded: open,
                onclick: move |_| on_toggle.call(()),
                span { class: "min-w-0 [overflow-wrap:anywhere]", "{sources}" }
                if open {
                    IconChevronUp { size: 14 }
                } else {
                    IconChevronDown { size: 14 }
                }
            }
        }
    }
}

#[component]
fn NothingFound(pick: PickHandle, view: PickView, wide: bool, connected: bool) -> Element {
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
                button {
                    r#type: "button",
                    class: "mt-[14px] min-h-[44px] px-[20px] rounded-full bg-beet-leaf-solid text-beet-leaf-ink text-[14px] font-semibold",
                    class: if connected { "cursor-pointer hover:brightness-105" } else { "opacity-50 cursor-default" },
                    aria_disabled: !connected,
                    onclick: move |_| {
                        if connected {
                            pick.search_again();
                        }
                    },
                    "{t.android_search_search_again()}"
                }
            }
        }
    }
}
