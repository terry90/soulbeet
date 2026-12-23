//! One source and its songs.

use dioxus::prelude::*;
use shared::source_pick::{AllTicked, PickCard, PickSong, SongState};
use soulbeet_i18n::use_i18n;

use super::controller::PickHandle;
use super::{words, TEXT_BUTTON};
use crate::components::downloads::RowDetails;
use crate::{Checkbox, IconChevronDown, IconChevronUp, IconDisc3};

/// The box or the tile, the name, and what stands at the end.
const COLUMNS: &str = "grid grid-cols-[44px_minmax(96px,1fr)_auto] gap-x-[12px] items-center";

#[component]
pub(super) fn SourceCard(
    pick: PickHandle,
    card: PickCard,
    wide: bool,
    sending: bool,
    on_details: EventHandler<RowDetails>,
) -> Element {
    let t = use_i18n();
    let side = if wide { "px-[16px]" } else { "px-[14px]" };
    let toggle = card.key.clone();
    rsx! {
        div {
            class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle",
            "data-testid": "source",
            button {
                r#type: "button",
                class: "w-full py-[14px] {side} text-left grid grid-cols-[44px_minmax(0,1fr)_auto] gap-x-[12px] items-center rounded-[12px] cursor-pointer",
                aria_expanded: card.open,
                onclick: move |_| pick.toggle_card(&toggle),
                span { class: "w-[44px] h-[44px] rounded-[8px] bg-beet-surface-high inline-flex items-center justify-center text-beet-text-secondary",
                    IconDisc3 { size: 20 }
                }
                span { class: "min-w-0 grid items-center",
                    CardText { card: card.clone(), best: card.best }
                    // The label may still come, and nothing below may move then.
                    if !card.best {
                        CardText { card: card.clone(), best: true, ghost: true }
                    }
                }
                span { class: "-mr-[4px] text-beet-text-secondary",
                    if card.open {
                        IconChevronUp { size: 18 }
                    } else {
                        IconChevronDown { size: 18 }
                    }
                }
            }
            if card.open {
                div {
                    role: "group",
                    aria_label: "{card.title} · {card.service.name}",
                    class: if wide { "mx-[16px]" } else { "mx-[14px]" },
                    class: "pb-[4px] border-t border-beet-border-subtle",
                    div { class: "{COLUMNS} min-h-[44px] text-[13px] leading-[19px] text-beet-text-secondary",
                        SelectAll { pick, card: card.clone(), sending }
                        button {
                            r#type: "button",
                            class: TEXT_BUTTON,
                            aria_haspopup: "dialog",
                            aria_label: t.downloads_details_for(&card.title),
                            onclick: {
                                let card = card.clone();
                                move |_| on_details.call(words::details(t, &card))
                            },
                            "{t.downloads_diag_details()}"
                        }
                    }
                    ul { class: "border-t border-beet-border-subtle",
                        for song in card.songs.clone() {
                            Song { key: "{song.key}", pick, song, sending }
                        }
                    }
                }
            }
        }
    }
}

/// What a source says of itself. A `ghost` only takes the room, and no reader finds its words.
#[component]
fn CardText(card: PickCard, best: bool, #[props(default)] ghost: bool) -> Element {
    let t = use_i18n();
    let facts = words::facts(t, &card);
    let last = facts.len().saturating_sub(1);
    let artist = card.artist.iter().map(String::as_str);
    let from: Vec<&str> = artist.chain([card.service.name.as_str()]).collect();
    let said = |text: String| match ghost {
        true => rsx! {
            span { class: "before:content-[attr(data-ghost)]", "data-ghost": text }
        },
        false => rsx! { "{text}" },
    };
    rsx! {
        span {
            class: "col-start-1 row-start-1 min-w-0 [overflow-wrap:anywhere]",
            class: if ghost { "invisible" },
            aria_hidden: ghost.then_some("true"),
            span { class: "block text-[15px] font-semibold leading-[20.25px] text-beet-text-primary",
                {said(card.title.clone())}
                if best {
                    // The gap goes away with the end of a line.
                    span { class: "[word-spacing:4px]", " " }
                    span { class: "inline-block align-top px-[8px] rounded-full bg-beet-accent-surface text-[11px] leading-[20px] whitespace-nowrap text-beet-accent-text",
                        {said(t.search_best_match().to_string())}
                    }
                }
            }
            span { class: "block text-[13px] leading-[19.5px] text-beet-text-secondary", {said(from.join(" · "))} }
            if !facts.is_empty() {
                span { class: "block text-[13px] leading-[19.5px] text-beet-text-primary",
                    for (nth, fact) in facts.into_iter().enumerate() {
                        span { key: "{nth}", class: "whitespace-nowrap",
                            {said(if nth < last { format!("{fact} ·") } else { fact })}
                        }
                        " "
                    }
                }
            }
            if let Some(credit) = card.credit {
                span { class: "block text-[12px] leading-[18px] text-beet-text-tertiary", {said(credit.to_string())} }
            }
        }
    }
}

/// The first two cells of the row above the songs.
#[component]
fn SelectAll(pick: PickHandle, card: PickCard, sending: bool) -> Element {
    let t = use_i18n();
    let key = card.key.clone();
    let checked = match card.all {
        AllTicked::NoBox => {
            return rsx! {
                span {}
                span { "{t.player_track_count(card.songs.len() as u64)}" }
            }
        }
        AllTicked::None => "false",
        AllTicked::Some => "mixed",
        AllTicked::All => "true",
    };
    rsx! {
        button {
            r#type: "button",
            role: "checkbox",
            aria_checked: checked,
            aria_disabled: sending,
            class: "group/box col-span-2 min-h-[44px] grid grid-cols-subgrid items-center text-left cursor-pointer aria-disabled:cursor-default",
            onclick: move |_| pick.toggle_all(&key),
            span { class: "justify-self-center transition-opacity group-aria-disabled/box:opacity-45",
                Checkbox {
                    is_selected: card.all == AllTicked::All,
                    is_mixed: card.all == AllTicked::Some,
                }
            }
            span { "{t.modal_select_all()}" }
        }
    }
}

#[component]
fn Song(pick: PickHandle, song: PickSong, sending: bool) -> Element {
    let t = use_i18n();
    let key = song.key.clone();
    let name = rsx! {
        span { class: "min-w-0 py-[6px] text-[14px] leading-[19px] text-beet-text-primary [overflow-wrap:anywhere]",
            "{song.title}"
        }
    };
    rsx! {
        // The focus comes back here from the choice of another source.
        li { "data-song": "{song.key}", tabindex: "-1", class: "outline-none",
            match song.state {
                SongState::Box { ticked } => rsx! {
                    label { class: "{COLUMNS} relative min-h-[52px] cursor-pointer has-[:disabled]:cursor-default",
                        input {
                            r#type: "checkbox",
                            class: "peer absolute inset-0 w-full h-full opacity-0 cursor-pointer disabled:cursor-default",
                            aria_label: "{song.title}",
                            checked: ticked,
                            disabled: sending,
                            onchange: move |_| pick.toggle_song(&key),
                        }
                        span { class: "justify-self-center rounded-[6px] transition-opacity peer-disabled:opacity-45 peer-focus-visible:shadow-(--beet-focus-ring)",
                            Checkbox { is_selected: ticked }
                        }
                        {name}
                    }
                },
                SongState::Sending => rsx! {
                    Told { name, text: t.care_starting(), is_fine: true }
                },
                SongState::Answered(answer) => rsx! {
                    Told { name, text: words::state(t, answer), is_fine: answer.is_accepted() }
                },
            }
        }
    }
}

/// The row of a song that has no box.
#[component]
fn Told(name: Element, text: &'static str, is_fine: bool) -> Element {
    rsx! {
        div { class: "{COLUMNS} min-h-[52px]",
            span {}
            {name}
            span {
                class: "max-w-[132px] text-[13px] leading-[18px] text-right",
                class: if is_fine { "text-beet-text-secondary" } else { "text-beet-gold" },
                "{text}"
            }
        }
    }
}
