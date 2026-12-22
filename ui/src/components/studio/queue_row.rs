//! The rows of the queue. Every title starts on the line of the playing song's title, and the
//! handle and Remove take the places of the number and the length.

use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;

use crate::{
    format_duration, use_player, IconGrip, IconMinus, IconPlay, PlayerTrack,
    QueueDisplayEntry,
};

use super::queue_move::{MoveRange, QueuedSong};
use super::{ArtFallbackKind, CoverImage};

#[component]
pub(super) fn PlayingCard(
    entry: QueueDisplayEntry,
    is_playing: bool,
    #[props(default)] on_artist_click: Option<EventHandler<String>>,
    on_remove: EventHandler<()>,
) -> Element {
    let track = entry.track;
    rsx! {
        div {
            role: "listitem",
            "data-slot": "{entry.display_index}",
            "data-queue-index": "{entry.queue_index}",
            "data-focus-row": "true",
            class: "beet-queue-row relative grid grid-cols-[44px_minmax(0,1fr)_auto] items-center gap-x-[12px] min-h-[68px] p-[12px] rounded-[12px] bg-beet-surface",
            div { class: "size-[44px] rounded-[6px] overflow-hidden bg-beet-surface-high",
                CoverImage {
                    src: track.cover_art_url.clone(),
                    alt: String::new(),
                    kind: ArtFallbackKind::Track,
                    icon_size: 18,
                }
            }
            SongName { track: track.clone(), queue_index: entry.queue_index, is_current: true, on_artist_click }
            div { class: "flex items-center gap-[8px]",
                span { class: "w-[16px] inline-flex items-center justify-center", aria_hidden: "true",
                    if is_playing {
                        span { class: "inline-flex items-end justify-center gap-[2px] h-[14px]",
                            span { class: "w-[3px] h-full rounded-full bg-beet-leaf-glow beet-eq-bar" }
                            span {
                                class: "w-[3px] h-full rounded-full bg-beet-leaf-glow beet-eq-bar",
                                style: "animation-delay: 180ms;",
                            }
                            span {
                                class: "w-[3px] h-full rounded-full bg-beet-leaf-glow beet-eq-bar",
                                style: "animation-delay: 360ms;",
                            }
                        }
                    } else {
                        IconPlay { size: 14, filled: true, class: "text-beet-leaf-text" }
                    }
                }
                LengthOrRemove { title: track.title, length: track.duration_secs, on_remove }
            }
        }
    }
}

#[component]
pub(super) fn QueueRow(
    entry: QueueDisplayEntry,
    /// Where it can go. Without one it shows no handle.
    range: Option<MoveRange>,
    #[props(default)] is_endless: bool,
    #[props(default)] on_artist_click: Option<EventHandler<String>>,
    on_move: EventHandler<QueuedSong>,
    on_remove: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    let track = entry.track;
    let at = entry.display_index;
    let reason = is_endless
        .then(|| track.reason_label.as_deref().map(str::trim))
        .flatten()
        .filter(|reason| !reason.is_empty())
        .map(str::to_string);
    let song = QueuedSong {
        at,
        id: track.id.clone(),
    };
    let move_label = t.player_move_song(&track.title);

    rsx! {
        div {
            role: "listitem",
            "data-slot": "{at}",
            "data-min": range.map(|r| r.first),
            "data-max": range.map(|r| r.last),
            "data-song": "{song.id}",
            "data-queue-index": "{entry.queue_index}",
            "data-focus-row": "true",
            class: "beet-queue-row relative grid grid-cols-[44px_minmax(0,1fr)_auto] items-center gap-x-[12px] min-h-[56px] md:pointer-fine:min-h-[52px] px-[12px] py-[6px] rounded-[8px] hover:bg-beet-surface-low has-focus-visible:bg-beet-surface-low",
            div { class: "beet-queue-cell justify-items-center items-center",
                span { class: "beet-queue-fact tabular-nums-mono text-[12px] text-beet-text-tertiary", "{at + 1}" }
                if range.is_some() {
                    button {
                        r#type: "button",
                        "data-queue-handle": "true",
                        aria_label: "{move_label}",
                        aria_haspopup: "dialog",
                        title: "{move_label}",
                        class: "beet-queue-tool relative z-10 size-[44px] md:pointer-fine:h-[32px] rounded-[8px] inline-flex items-center justify-center text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high cursor-grab touch-none",
                        onclick: {
                            let song = song.clone();
                            move |_| on_move.call(song.clone())
                        },
                        IconGrip { size: 16 }
                    }
                }
            }
            SongName { track: track.clone(), queue_index: entry.queue_index, is_current: false, reason, on_artist_click }
            LengthOrRemove { title: track.title, length: track.duration_secs, on_remove }
        }
    }
}

#[component]
fn SongName(
    track: PlayerTrack,
    queue_index: usize,
    is_current: bool,
    #[props(default)] reason: Option<String>,
    #[props(default)] on_artist_click: Option<EventHandler<String>>,
) -> Element {
    let t = use_i18n();
    let player = use_player();
    let artist = track.artist.clone();
    let line = "text-[13px] leading-[18px] text-beet-text-secondary truncate";

    rsx! {
        div { class: "min-w-0",
            // The whole row plays the song, apart from the controls that lie on top.
            button {
                r#type: "button",
                "data-queue-play": "true",
                title: "{track.title}",
                aria_label: "{t.player_play_track_aria(&track.title)}",
                class: format!(
                    "block max-w-full text-left text-[15px] leading-[20px] truncate cursor-pointer after:absolute after:inset-0 {}",
                    if is_current {
                        "font-semibold text-beet-leaf-text"
                    } else {
                        "font-medium text-beet-text-primary"
                    },
                ),
                onclick: move |_| player.select_queue_index(queue_index),
                "{track.title}"
            }
            div { class: "flex items-center gap-[6px] min-w-0",
                if let Some(open_artist) = on_artist_click {
                    button {
                        r#type: "button",
                        title: "{track.artist}",
                        class: "relative z-10 {line} hover:text-beet-text-primary hover:underline cursor-pointer",
                        onclick: move |_| open_artist.call(artist.clone()),
                        "{track.artist}"
                    }
                } else {
                    span { class: "{line}", "{track.artist}" }
                }
                if !track.is_discovery && track.is_offline_cached {
                    span {
                        class: "size-[6px] rounded-full bg-beet-leaf-glow shrink-0",
                        title: "{t.player_available_offline()}",
                    }
                }
            }
            if track.is_discovery || reason.is_some() {
                div { class: "flex items-center gap-[6px] mt-[4px] min-w-0",
                    if track.is_discovery {
                        span { class: "shrink-0 px-[6px] py-[2px] rounded-[5px] bg-beet-accent-surface text-beet-accent-text text-[10px] leading-[12px] font-semibold uppercase tracking-wider",
                            "{t.player_disc_badge()}"
                        }
                    }
                    if let Some(reason) = reason {
                        span {
                            title: "{reason}",
                            class: "min-w-0 truncate px-[6px] py-[2px] rounded-[5px] bg-beet-surface-high text-beet-text-tertiary text-[10px] leading-[12px] font-medium",
                            "{reason}"
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn LengthOrRemove(title: String, length: Option<u32>, on_remove: EventHandler<()>) -> Element {
    let t = use_i18n();
    rsx! {
        div { class: "beet-queue-cell min-w-[40px] justify-items-end items-center",
            span { class: "beet-queue-fact tabular-nums-mono text-[12px] text-beet-text-tertiary",
                if let Some(length) = length {
                    "{format_duration(length)}"
                }
            }
            // The ink of the minus ends where the lengths end.
            button {
                r#type: "button",
                "data-queue-remove": "true",
                aria_label: "{t.player_remove_track_from_queue_aria(&title)}",
                title: "{t.player_remove_from_queue()}",
                class: "beet-queue-tool relative z-10 size-[44px] -mr-[17px] md:pointer-fine:size-[32px] md:pointer-fine:-mr-[11px] rounded-[8px] inline-flex items-center justify-center text-beet-crimson-text hover:bg-beet-crimson-surface cursor-pointer",
                onclick: move |_| on_remove.call(()),
                IconMinus { size: 16 }
            }
        }
    }
}
