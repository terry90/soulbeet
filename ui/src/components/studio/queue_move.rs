//! Moving a song in the queue: by dragging its handle, or step by step in a small dialog.

use dioxus::prelude::*;
use serde::Deserialize;
use soulbeet_i18n::use_i18n;

use crate::{
    use_player, IconArrowDown, IconArrowUp, IconListPlus, IconMinus, Modal, PlayerContext,
    QueueDisplaySections,
};

/// The places a song can take, as positions in playback order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct MoveRange {
    pub first: usize,
    pub last: usize,
}

/// Songs stay on their side of the playing one, and queued songs stay ahead of what Endless added.
/// An Endless song that goes up among them becomes a queued one.
pub(super) fn move_range(sections: &QueueDisplaySections, at: usize) -> Option<MoveRange> {
    let holds = |entries: &[crate::QueueDisplayEntry]| entries.iter().any(|e| e.display_index == at);
    let last = |entries: &[crate::QueueDisplayEntry]| entries.last().map(|e| e.display_index);
    let (first, last) = if holds(&sections.up_next) {
        (sections.upcoming_start_display_index, last(&sections.up_next))
    } else if holds(&sections.endless) {
        (sections.upcoming_start_display_index, last(&sections.endless))
    } else if holds(&sections.earlier) {
        (0, last(&sections.earlier))
    } else {
        return None;
    };
    last.filter(|last| *last > first)
        .map(|last| MoveRange { first, last })
}

/// A song at a position in playback order. The ID tells whether it is still there.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub(super) struct QueuedSong {
    pub at: usize,
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub(super) struct DroppedSong {
    #[serde(flatten)]
    pub song: QueuedSong,
    pub to: usize,
}

/// Moves the song, unless the queue has changed in the meantime. Tells its title when it moved.
pub(super) fn move_song(player: PlayerContext, song: &QueuedSong, to: usize) -> Option<String> {
    let (title, range) = {
        let state = player.state_signal();
        let state = state.peek();
        let index = *state.effective_queue_indices().get(song.at)?;
        let track = state.queue.get(index).filter(|t| t.id == song.id)?;
        (track.title.clone(), move_range(&state.display_sections(), song.at)?)
    };
    if to == song.at || !(range.first..=range.last).contains(&to) {
        return None;
    }
    player.move_queue_item(song.at, to);
    Some(title)
}

/// Follows a pointer on a `[data-queue-handle]` of the list and sends where the song was dropped.
/// Rows only shift on screen until then, so a cancelled drag has nothing to undo.
pub(super) fn drag_script(list_id: &str) -> String {
    DRAG_SCRIPT.replace("{LIST_ID}", list_id)
}

const DRAG_SCRIPT: &str = r#"
const list = document.getElementById("{LIST_ID}");
if (!list) return;
const GAP = 4, SLACK = 6, EDGE = 48;
let drag = null;
let shifted = [];
const middle = (box) => box.top + box.height / 2;
const settle = () => {
    for (const row of shifted) {
        row.style.transform = "";
        row.style.transition = "";
        row.removeAttribute("data-dragged");
    }
    shifted = [];
    list.removeAttribute("data-dragging");
};
const stop = () => {
    if (!drag) return;
    cancelAnimationFrame(drag.frame);
    drag = null;
};
let givenUp = null;
const giveUp = () => {
    if (drag?.moved) givenUp = drag.id;
    stop();
    settle();
};
const begin = () => {
    const { row } = drag;
    const min = +row.dataset.min, max = +row.dataset.max;
    drag.rows = [...list.querySelectorAll("[data-min]")]
        .filter((other) => +other.dataset.slot >= min && +other.dataset.slot <= max)
        .map((other) => {
            const box = other.getBoundingClientRect();
            return { row: other, slot: +other.dataset.slot, top: box.top + list.scrollTop, height: box.height };
        });
    drag.own = drag.rows.find((other) => other.row === row);
    drag.moved = true;
    shifted = drag.rows.map((other) => other.row);
    row.setAttribute("data-dragged", "true");
    list.setAttribute("data-dragging", "true");
    const calm = matchMedia("(prefers-reduced-motion: reduce)").matches;
    for (const other of shifted) if (other !== row && !calm) other.style.transition = "transform 120ms ease-out";
    const scroll = () => {
        if (!drag) return;
        const view = list.getBoundingClientRect();
        const over = drag.at < view.top + EDGE ? drag.at - view.top - EDGE
            : drag.at > view.bottom - EDGE ? drag.at - view.bottom + EDGE : 0;
        if (over) {
            list.scrollTop += Math.max(-12, Math.min(12, over / 4));
            place();
        }
        drag.frame = requestAnimationFrame(scroll);
    };
    drag.frame = requestAnimationFrame(scroll);
};
const place = () => {
    const { own, rows } = drag;
    const first = rows[0], last = rows[rows.length - 1];
    const wanted = drag.at - drag.from + list.scrollTop - drag.scroll;
    const dy = Math.max(first.top - own.top, Math.min(last.top + last.height - own.top - own.height, wanted));
    const now = middle(own) + wanted;
    let to = own.slot;
    for (const other of rows) {
        if (other === own) continue;
        const down = other.slot > own.slot && now >= middle(other);
        const up = other.slot < own.slot && now <= middle(other);
        if (down) to = Math.max(to, other.slot);
        if (up) to = Math.min(to, other.slot);
        const shift = down ? -(own.height + GAP) : up ? own.height + GAP : 0;
        other.row.style.transform = shift ? `translateY(${shift}px)` : "";
    }
    own.row.style.transform = `translateY(${dy}px)`;
    drag.to = to;
};
const over = new AbortController();
const signal = over.signal;
list.addEventListener("pointerdown", (event) => {
    const handle = event.target.closest("[data-queue-handle]");
    const row = handle?.closest("[data-min]");
    if (!row || drag || event.button !== 0) return;
    settle();
    givenUp = null;
    drag = { row, id: event.pointerId, from: event.clientY, at: event.clientY, scroll: list.scrollTop, moved: false };
    handle.setPointerCapture(event.pointerId);
});
list.addEventListener("pointermove", (event) => {
    if (event.pointerId !== drag?.id) return;
    drag.at = event.clientY;
    if (!drag.moved && Math.abs(drag.at - drag.from) < SLACK) return;
    if (!drag.moved) begin();
    place();
});
// The click that follows a drag must not open the dialog as well, also when the drag was given up.
const swallowClick = () => {
    const swallow = (click) => { click.stopPropagation(); click.preventDefault(); };
    window.addEventListener("click", swallow, { capture: true, once: true });
    setTimeout(() => window.removeEventListener("click", swallow, true), 0);
};
const release = (event) => {
    if (event.pointerId === givenUp) {
        givenUp = null;
        return swallowClick();
    }
    if (event.pointerId !== drag?.id) return;
    const { moved, own, to, row } = drag;
    stop();
    if (!moved) return;
    swallowClick();
    if (event.type !== "pointerup" || to === own.slot) return settle();
    dioxus.send({ at: own.slot, id: row.dataset.song, to });
    setTimeout(settle, 400);
};
list.addEventListener("pointerup", release);
list.addEventListener("pointercancel", release);
window.addEventListener("keydown", (event) => {
    if (event.key !== "Escape" || !drag?.moved) return;
    event.preventDefault();
    event.stopImmediatePropagation();
    giveUp();
}, { capture: true, signal });
// The queue changed: what was drawn no longer holds. After a drop this is the new order arriving.
const changes = new MutationObserver(giveUp);
changes.observe(list, { childList: true, subtree: true });
// Nothing outside the list may hold on to it once it is gone.
const gone = new MutationObserver(() => {
    if (list.isConnected) return;
    giveUp();
    over.abort();
    changes.disconnect();
    gone.disconnect();
});
gone.observe(document.body, { childList: true, subtree: true });
await new Promise((end) => signal.addEventListener("abort", end));
"#;

/// Names the song and moves it one place at a time, for the keyboard and for fingers. Its rows stay
/// where they were when it opened, whatever a move makes of the song.
#[component]
pub(super) fn MoveSongDialog(
    song: QueuedSong,
    on_move: EventHandler<usize>,
    /// Gets the place in the queue itself, like Remove.
    on_promote: EventHandler<usize>,
    on_remove: EventHandler<usize>,
    on_close: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    let player = use_player();
    let state = player.snapshot();
    let sections = state.display_sections();
    let endless = sections.endless.iter().any(|e| e.display_index == song.at);
    let upcoming_or_past = sections
        .up_next
        .iter()
        .chain(&sections.endless)
        .chain(&sections.earlier);
    let entry = upcoming_or_past
        .into_iter()
        .find(|e| e.display_index == song.at && e.track.id == song.id)
        .cloned();

    // Moving it up among the queued songs already adds it to them.
    let came_from_endless = use_hook(|| endless);

    // It started playing or left the queue.
    let gone = entry.is_none();
    use_effect(use_reactive!(|gone| {
        if gone {
            on_close.call(());
        }
    }));
    let Some(entry) = entry else {
        return rsx! {};
    };

    let range = move_range(&sections, song.at);
    let up = range.is_some_and(|r| song.at > r.first);
    let down = range.is_some_and(|r| song.at < r.last);
    let (at, queue_index) = (song.at, entry.queue_index);
    let place = t.player_queue_place((at + 1) as u64, state.queue.len() as u64);
    // An icon is empty for 3 px on its left, so that its strokes start below the title.
    let row = "w-full flex items-center gap-[12px] min-h-[44px] pl-[9px] pr-[15px] -mx-[12px] box-content rounded-[8px] text-left text-[14px] leading-[20px] font-medium transition-colors duration-150 cursor-pointer enabled:hover:bg-beet-surface-high disabled:opacity-40 disabled:cursor-default";

    rsx! {
        Modal {
            on_close: move |_| on_close.call(()),
            max_width_class: "max-w-[360px]",
            header: rsx! {
                h2 {
                    class: "text-[15px] leading-[20px] font-semibold text-beet-text-primary truncate",
                    title: "{entry.track.title}",
                    "{entry.track.title}"
                }
                p { class: "text-[13px] leading-[18px] text-beet-text-secondary truncate", "{entry.track.artist}" }
                p {
                    role: "status",
                    aria_live: "polite",
                    class: "text-[13px] leading-[18px] text-beet-text-secondary tabular-nums",
                    "{place}"
                }
            },
            div { class: "overflow-x-clip -mx-[12px] px-[12px]",
                if came_from_endless {
                    button {
                        r#type: "button",
                        class: "{row} text-beet-text-primary",
                        disabled: !endless,
                        onclick: move |_| on_promote.call(queue_index),
                        IconListPlus { size: 16 }
                        "{t.player_add_to_up_next()}"
                    }
                }
                button {
                    r#type: "button",
                    class: "{row} text-beet-text-primary",
                    disabled: !up,
                    onclick: move |_| on_move.call(at - 1),
                    IconArrowUp { size: 16 }
                    "{t.player_move_up()}"
                }
                button {
                    r#type: "button",
                    class: "{row} text-beet-text-primary",
                    disabled: !down,
                    onclick: move |_| on_move.call(at + 1),
                    IconArrowDown { size: 16 }
                    "{t.player_move_down()}"
                }
                button {
                    r#type: "button",
                    class: "{row} text-beet-crimson-text",
                    onclick: move |_| on_remove.call(queue_index),
                    IconMinus { size: 16 }
                    "{t.player_remove_from_queue()}"
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PlayerState, PlayerTrack};
    use shared::endless::QueueItemOrigin;

    fn queue(endless_from: usize, len: usize, current: usize) -> PlayerState {
        let mut state = PlayerState::default();
        state.queue = (0..len)
            .map(|i| PlayerTrack {
                id: format!("s{i}"),
                title: format!("Song {i}"),
                origin: if i >= endless_from {
                    QueueItemOrigin::Endless
                } else {
                    QueueItemOrigin::Manual
                },
                ..Default::default()
            })
            .collect();
        state.queue_index = Some(current);
        state.current_track = state.queue.get(current).cloned();
        state
    }

    #[test]
    fn a_song_stays_on_its_side_of_the_playing_one_and_ahead_of_endless() {
        let sections = queue(6, 8, 2).display_sections();
        assert_eq!(move_range(&sections, 0), Some(MoveRange { first: 0, last: 1 }));
        assert_eq!(move_range(&sections, 2), None, "the playing song is anchored");
        assert_eq!(move_range(&sections, 3), Some(MoveRange { first: 3, last: 5 }));
        assert_eq!(move_range(&sections, 5), Some(MoveRange { first: 3, last: 5 }));
        assert_eq!(move_range(&sections, 7), Some(MoveRange { first: 3, last: 7 }));
        assert_eq!(move_range(&sections, 9), None);
    }

    #[test]
    fn a_song_alone_on_its_side_has_nowhere_to_go() {
        let sections = queue(9, 3, 1).display_sections();
        assert_eq!(move_range(&sections, 0), None);
        assert_eq!(move_range(&sections, 2), None);
    }

    #[test]
    fn the_drag_script_sends_what_the_drop_reads() {
        let sent = serde_json::json!({ "at": 3, "id": "s3", "to": 5 });
        let dropped: DroppedSong = serde_json::from_value(sent).unwrap();
        assert_eq!(dropped.song, QueuedSong { at: 3, id: "s3".into() });
        assert_eq!(dropped.to, 5);
        let script = drag_script("queue-1");
        assert!(script.contains(r#"getElementById("queue-1")"#), "{script}");
        assert!(script.contains("dioxus.send({ at: own.slot, id: row.dataset.song, to })"));
    }
}
