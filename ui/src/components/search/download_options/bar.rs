//! The bar with the one thing to do next.

use dioxus::prelude::*;
use shared::source_pick::{BarAction, PickBar, PickResult, PickView};
use soulbeet_i18n::use_i18n;

use super::controller::PickHandle;
use super::{words, PickHeld, BAR_ID, RESULT_ID};
use crate::{use_held_ms, ChangingWords, IconChevronRight, IconDownload};

/// The buttons, from the left. The link to Transfers comes after them.
#[derive(Clone, Copy, PartialEq)]
enum Action {
    Download { songs: usize, ready: bool },
    SearchAgain,
    Cancel,
    Retry { songs: usize, ready: bool },
    OtherSource,
    ViewTransfers,
}

impl Action {
    fn needs_server(self) -> bool {
        !matches!(self, Self::Cancel | Self::ViewTransfers)
    }

    fn kind(self) -> BarAction {
        match self {
            Self::Download { .. } => BarAction::Download,
            Self::SearchAgain => BarAction::SearchAgain,
            Self::Cancel => BarAction::Cancel,
            Self::Retry { .. } => BarAction::Retry,
            Self::OtherSource => BarAction::OtherSource,
            Self::ViewTransfers => BarAction::ViewTransfers,
        }
    }
}

fn result_actions(result: &PickResult) -> Vec<Action> {
    let retry = (result.retry > 0).then_some(Action::Retry {
        songs: result.retry,
        ready: result.wait.is_none(),
    });
    let other = (result.other_source > 0).then_some(Action::OtherSource);
    let transfers = result.transfers.then_some(Action::ViewTransfers);
    [retry, other, transfers].into_iter().flatten().collect()
}

#[component]
pub(super) fn Bar(
    pick: PickHandle,
    view: PickView,
    wide: bool,
    held: Option<PickHeld>,
    on_back: EventHandler,
    on_view_transfers: EventHandler,
) -> Element {
    let t = use_i18n();
    let mut height = use_signal(|| 0.0);
    let is_other = view.other_source.is_some();
    let held_ms = use_held_ms();
    let why_held = held.map(|held| held.why(t).to_string());
    let (said, actions) = match &view.bar {
        PickBar::Result(result) => {
            let actions = result_actions(result);
            let is_held = actions.iter().any(|action| action.needs_server());
            let why_held = why_held.filter(|_| is_held);
            let reasons: Vec<String> = [words::reasons(t, result, true)]
                .into_iter()
                .chain(why_held)
                .collect();
            (
                Said::Result(words::heading(t, result.heading), reasons.join(" ")),
                actions,
            )
        }
        PickBar::Choose { .. }
            if view.nothing_found || (view.no_answer.is_some() && !view.searching) =>
        {
            let said = why_held.map_or(Said::Nothing, Said::Note);
            (said, vec![Action::SearchAgain, Action::Cancel])
        }
        PickBar::Choose {
            songs,
            services,
            name_services,
            folder_missing,
        } => {
            let said = match (folder_missing, why_held) {
                (true, _) => Said::Note(t.search_no_folder_download().to_string()),
                (false, Some(why)) => Said::Note(why),
                (false, None) if *name_services || wide => Said::Note(services.join(", ")),
                (false, None) => Said::Nothing,
            };
            let download = Action::Download {
                songs: *songs,
                ready: *songs > 0 && !folder_missing,
            };
            (
                said,
                [Some(download), is_other.then_some(Action::Cancel)]
                    .into_iter()
                    .flatten()
                    .collect(),
            )
        }
    };
    let quiet = actions.len() > 1 && actions.contains(&Action::ViewTransfers);
    let pair = actions.len() - usize::from(quiet) > 1;
    let gap = match (wide, pair) {
        // At the lower edge, so that they stay where they are when the text gets longer.
        (true, _) => "shrink-0 ml-auto self-end gap-x-[8px]",
        (false, true) => "flex-wrap gap-[8px]",
        (false, false) => "flex-wrap gap-x-[16px]",
    };
    let frame = match wide {
        true => {
            // Without room for the text beside them the buttons go below it.
            "min-h-[72px] flex flex-wrap items-center gap-x-[16px] gap-y-[12px] px-[15px] py-[13px] rounded-[12px] border"
        }
        false => "px-(--page-side) py-[12px] border-t",
    };
    rsx! {
        // The messages of the app stand above it.
        style { ":root {{ --beet-page-bar-h: {height}px; }}" }
        div {
            id: BAR_ID,
            class: "sticky bottom-[calc(-1*var(--page-end,0px))] z-30 mt-auto",
            class: if wide { "pb-[16px] bg-beet-canvas" } else { "-mx-(--page-side)" },
            onresize: move |e: Event<ResizeData>| {
                let now = e.get_border_box_size().map_or(0.0, |size| size.height);
                if *height.peek() != now {
                    height.set(now);
                }
            },
            div { "data-testid": "download-bar", class: "bg-beet-surface-high border-beet-border-default {frame}",
                match said {
                    Said::Nothing => rsx! {},
                    Said::Note(note) => rsx! {
                        p {
                            class: "text-[13px] leading-[19px] text-beet-text-secondary",
                            class: if wide { "min-w-0 flex-[1_1_240px]" } else { "mb-[12px]" },
                            "{note}"
                        }
                    },
                    Said::Result(heading, reasons) => rsx! {
                        div { class: if wide { "min-w-0 flex-[1_1_240px]" } else { "mb-[12px]" },
                            h2 {
                                id: RESULT_ID,
                                tabindex: "-1",
                                class: "outline-none text-[17px] font-semibold font-display leading-[22px] tracking-[-0.015em] text-beet-text-primary [overflow-wrap:anywhere]",
                                "{heading}"
                            }
                            p {
                                class: "text-[13px] leading-[19px] text-beet-text-secondary [overflow-wrap:anywhere]",
                                class: if wide { "mt-px" } else { "mt-[2px]" },
                                "{reasons}"
                            }
                        }
                    },
                }
                div { class: "flex items-center {gap}",
                    for (nth, action) in actions.into_iter().enumerate() {
                        BarButton {
                            key: "{nth}",
                            action,
                            main: nth == 0,
                            pair,
                            wide,
                            sending: view.sending,
                            held: held.is_some(),
                            takes_press: move |()| pick.takes_press(action.kind(), held_ms()),
                            onclick: move |()| match action {
                                Action::Download { .. } => pick.download(),
                                Action::SearchAgain => pick.search_again(),
                                Action::Cancel => on_back.call(()),
                                Action::Retry { .. } => pick.retry(),
                                Action::OtherSource => pick.choose_other_source(),
                                Action::ViewTransfers => on_view_transfers.call(()),
                            },
                        }
                    }
                }
            }
        }
    }
}

enum Said {
    Nothing,
    Note(String),
    Result(String, String),
}

#[component]
fn BarButton(
    action: Action,
    main: bool,
    /// One of two that stand side by side.
    pair: bool,
    wide: bool,
    sending: bool,
    held: bool,
    /// Asked of every press, also of one on a locked button.
    takes_press: Callback<(), bool>,
    onclick: EventHandler,
) -> Element {
    let t = use_i18n();
    // Every number it may show from now on, so that it never changes its width.
    let up_to = |songs: usize| 1..=songs.max(9);
    let (label, others): (String, Vec<String>) = match action {
        Action::Download { songs, .. } => {
            let any = t.search_download_aria().to_string();
            let label = match songs {
                0 => any.clone(),
                _ => t.search_download_n(songs),
            };
            let numbers = up_to(songs).map(|songs| t.search_download_n(songs));
            (label, numbers.chain([any]).collect())
        }
        Action::Retry { songs, .. } => {
            let numbers = up_to(songs).map(|songs| t.search_retry_n(songs));
            (t.search_retry_n(songs), numbers.collect())
        }
        Action::SearchAgain => (t.android_search_search_again().to_string(), Vec::new()),
        Action::Cancel => (t.modal_cancel().to_string(), Vec::new()),
        Action::OtherSource => (t.search_choose_other_source().to_string(), Vec::new()),
        Action::ViewTransfers => (t.search_view_transfers().to_string(), Vec::new()),
    };
    let sends = matches!(action, Action::Download { .. } | Action::Retry { .. });
    let working = sends.then(|| t.care_starting().to_string());
    let is_ready = match action {
        Action::Download { ready, .. } | Action::Retry { ready, .. } => ready,
        _ => true,
    };
    let is_busy = sending && sends;
    let is_held = !is_busy && held && action.needs_server();
    // What was sent cannot be called back, so nothing called Cancel can be pressed meanwhile.
    let is_locked = sending && !is_busy && action != Action::ViewTransfers;

    let quiet = action == Action::ViewTransfers && !main;
    let tone = match (quiet, main, is_ready || is_busy) {
        (true, ..) => "font-medium gap-[2px] text-beet-text-secondary hover:text-beet-text-primary",
        (_, true, true) => "font-semibold bg-beet-leaf-solid text-beet-leaf-ink hover:brightness-105",
        (_, true, false) => "font-semibold bg-beet-surface-highest text-beet-text-tertiary",
        (_, false, _) => "font-semibold bg-beet-surface-highest border border-beet-border-default text-beet-text-primary hover:border-beet-border-strong",
    };
    let size = match (wide, quiet, pair) {
        (true, true, _) => "ml-[8px]",
        (true, false, false) if main => "min-w-[192px] px-[20px]",
        (true, false, _) => "px-[20px]",
        (false, true, true) => "flex-auto basis-full -mt-[8px]",
        (false, true, false) => "flex-auto",
        (false, false, true) => "flex-auto px-[16px]",
        (false, false, false) => "flex-[999_1_auto] px-[16px]",
    };
    let blocked = is_busy || is_held || is_locked || !is_ready;
    let pointer = match (is_busy, is_held || is_locked) {
        (true, _) => "cursor-wait",
        (_, true) => "opacity-50 cursor-default",
        _ if !is_ready => "cursor-default",
        _ => "cursor-pointer",
    };
    rsx! {
        button {
            r#type: "button",
            class: "min-h-[44px] rounded-full inline-flex items-center justify-center text-[14px] whitespace-nowrap transition-[color,background-color,border-color,filter,opacity] {tone} {size} {pointer}",
            aria_busy: is_busy,
            // It keeps the keyboard focus while it waits.
            aria_disabled: blocked,
            onclick: move |_| {
                if takes_press.call(()) && !blocked {
                    onclick.call(());
                }
            },
            if quiet {
                "{label}"
                IconChevronRight { size: 16, class: "-mr-[5px]" }
            } else {
                ChangingWords {
                    words: others,
                    showing: working.clone().filter(|_| is_busy).unwrap_or(label),
                    working,
                    icon: matches!(action, Action::Download { .. }).then(|| rsx! { IconDownload { size: 16 } }),
                }
            }
        }
    }
}
