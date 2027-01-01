//! The queue in the drawer: the playing song, what follows, Endless and what came before.

use dioxus::prelude::*;
use shared::endless::EndlessFeel;
use soulbeet_i18n::{use_i18n, Translator};

use crate::{
    monotonic_ms, sleep_ms, tab_after_key, use_player, use_queue_undo, use_undo, IconChevronDown,
    IconListMusic, IconListPlus, IconLoader, IconRefreshCw, IconShuffle, ListMessage, PlayerState,
    QueueDisplayEntry, QueueDisplaySections, RepeatMode, Toggle, UNDO_REST_MS,
};

use super::queue_move::{
    drag_script, move_range, move_song, DroppedSong, MoveSongDialog, QueuedSong,
};
use super::queue_row::{PlayingCard, QueueRow};

const HEADING: &str = "text-[15px] leading-[20px] font-semibold text-beet-text-primary";
const LIST_ID: &str = "queue-songs";
const DONE_ID: &str = "queue-done";

fn endless_feel_label(feel: EndlessFeel, t: Translator) -> &'static str {
    match feel {
        EndlessFeel::Tight => t.player_endless_feel_tight(),
        EndlessFeel::Balanced => t.player_endless_feel_balanced(),
        EndlessFeel::Adventurous => t.player_endless_feel_adventurous(),
    }
}

/// Names each copy of a song, so that a row keeps its element and its focus when it moves.
fn row_keys(entries: &[QueueDisplayEntry]) -> Vec<String> {
    let mut seen = std::collections::HashMap::<&str, usize>::new();
    entries
        .iter()
        .map(|entry| {
            let copy = seen.entry(entry.track.id.as_str()).or_default();
            *copy += 1;
            format!("{}#{copy}", entry.track.id)
        })
        .collect()
}

/// Each keyboard press gets its own identity so a quick Undo supersedes a pending removal.
/// A mouse or finger leaves focus alone, so that Space still plays and pauses.
const PRESS_SCRIPT: &str = r#"
if (window.beetPress !== undefined) return;
window.beetPress = null;
document.addEventListener("click", (event) => {
    window.beetPress = event.detail === 0 ? Symbol("keyboard") : null;
}, { capture: true });
"#;

/// Focuses what `find` returns after a press of the keyboard, unless the listener has moved on. An
/// empty queue has nothing to focus, so Close of the drawer gets it.
fn focus_after_press(find: &str) {
    document::eval(&format!(
        r#"const press = window.beetPress;
        if (!press) return;
        setTimeout(() => {{
            const list = document.getElementById("{LIST_ID}");
            const now = document.activeElement;
            const free = !now || now === document.body || now.disabled || !now.isConnected;
            if (window.beetPress !== press || !free) return;
            ({find} ?? list ?? document.querySelector("[data-drawer-close]"))?.focus({{ preventScroll: true }});
        }}, 50);"#
    ));
}

/// The minus of the row that took the place of a removed one, in the same part of the queue. The
/// minus of the playing song never gets the focus by itself.
fn focus_next_row(part: Part, at: usize) {
    if part == Part::Playing {
        return focus_after_press("null");
    }
    let part = part.id();
    focus_after_press(&format!(
        r#"((rows) => rows.find((row) => +row.dataset.slot >= {at}) ?? rows.at(-1))(
                [...list?.querySelectorAll('[data-part="{part}"] [data-slot]') ?? []],
            )?.querySelector("[data-queue-remove]")"#
    ));
}

fn focus_returned_row(queue_index: usize) {
    focus_after_press(&format!(
        r#"list?.querySelector('[data-queue-index="{queue_index}"] [data-queue-play]')"#
    ));
}

/// The handle of a moved song, whose row is a new one if it left Endless. A song that is alone in
/// its part has no handle.
fn focus_moved_row(song: &QueuedSong) {
    let (at, id) = (song.at, serde_json::json!(song.id));
    focus_after_press(&format!(
        r#"((row) => row?.querySelector("[data-queue-handle]") ?? row?.querySelector("[data-queue-play]"))(
                ((rows) => rows.find((row) => +row.dataset.slot === {at})
                    ?? rows.findLast((row) => row.closest('[data-part="up-next"]')))(
                    [...list?.querySelectorAll("[data-song]") ?? []].filter((row) => row.dataset.song === {id}),
                ),
            )"#
    ));
}

#[derive(Clone, Copy, PartialEq)]
enum Part {
    Playing,
    UpNext,
    Endless,
    Earlier,
}

impl Part {
    /// Where a position in playback order belongs.
    fn at(sections: &QueueDisplaySections, at: usize) -> Self {
        let holds = |rows: &[QueueDisplayEntry]| rows.iter().any(|row| row.display_index == at);
        if holds(&sections.up_next) {
            Self::UpNext
        } else if holds(&sections.endless) {
            Self::Endless
        } else if holds(&sections.earlier) {
            Self::Earlier
        } else {
            Self::Playing
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::Playing => "playing",
            Self::UpNext => "up-next",
            Self::Endless => "endless",
            Self::Earlier => "earlier",
        }
    }
}

/// When the song changes by itself, every row moves up under the finger. No minus takes a press for
/// as long as the place of a notice rests.
#[derive(Clone, Copy, Default)]
struct SongChange {
    cursor: Option<usize>,
    count: usize,
    rest_until_ms: u64,
}

impl SongChange {
    fn next(self, state: &PlayerState, now: u64) -> Self {
        let (cursor, count) = (state.effective_cursor(), state.queue.len());
        // A removal makes the queue shorter, and then the listener wants to go on removing.
        let by_itself = self.count > 0 && cursor != self.cursor && count >= self.count;
        Self {
            cursor,
            count,
            rest_until_ms: if by_itself {
                now + u64::from(UNDO_REST_MS)
            } else {
                self.rest_until_ms
            },
        }
    }
}

#[component]
pub(super) fn QueuePanel(
    #[props(default)] on_artist_click: Option<EventHandler<String>>,
    #[props(default)] on_save_queue_as_playlist: Option<EventHandler<()>>,
    #[props(default)] on_toggle_endless: Option<EventHandler<bool>>,
    #[props(default)] on_change_endless_feel: Option<EventHandler<EndlessFeel>>,
    #[props(default)] on_refresh_endless: Option<EventHandler<()>>,
) -> Element {
    let t = use_i18n();
    let player = use_player();
    let undo = use_queue_undo();
    let mut editing = use_signal(|| false);
    let mut moving = use_signal(|| None::<QueuedSong>);
    let mut spoken = use_signal(String::new);
    use_hook(|| document::eval(PRESS_SCRIPT));

    // What came back while the queue was closed no longer asks for the focus.
    use_hook(|| undo.settle());
    use_effect(move || {
        if let Some(index) = undo.returned() {
            focus_returned_row(index);
            undo.settle();
        }
    });

    let state = player.snapshot();
    let count = state.queue.len();
    let remote = state.remote_device_id.is_some();
    let device = state.remote_device_name.clone();
    let nothing_to_edit = count == 0 || remote;
    use_effect(use_reactive!(|nothing_to_edit| {
        if nothing_to_edit {
            editing.set(false);
            moving.set(None);
        }
    }));

    let mut say_place = move |title: &str, at: usize| {
        spoken.set(t.player_song_place(title, (at + 1) as u64, player.state_signal().peek().queue.len() as u64));
    };
    let mut change = use_hook(|| CopyValue::new(SongChange::default()));
    let seen = change.peek().next(&state, monotonic_ms());
    change.set(seen);
    let mut playing_removed = use_signal(|| 0_usize);
    let mut remove = move |part: Part, at: usize, queue_index: usize| {
        undo.remove(queue_index);
        if part == Part::Playing {
            playing_removed += 1;
        }
        focus_next_row(part, at);
    };
    // The dialog has closed under the pointer. What it lay over takes no second press.
    let mut uncovered = use_signal(|| false);
    let mut rest_below = move || {
        uncovered.set(true);
        spawn(async move {
            sleep_ms(UNDO_REST_MS).await;
            uncovered.set(false);
        });
    };
    // Up next gets shorter, and the switch of Endless comes under a second press.
    let mut switch_rests_until_ms = use_hook(|| CopyValue::new(0_u64));
    let mut press_minus = move |part: Part, at: usize, queue_index: usize| {
        let now = monotonic_ms();
        switch_rests_until_ms.set(now + u64::from(UNDO_REST_MS));
        if now >= change.peek().rest_until_ms {
            remove(part, at, queue_index);
        }
    };

    if count == 0 {
        let (title, line) = match device {
            Some(ref device) => (
                t.player_queue_empty_remote_title(device),
                t.player_queue_empty_remote_hint(device),
            ),
            None => (
                t.player_queue_empty_title().to_string(),
                t.player_queue_empty_hint().to_string(),
            ),
        };
        return rsx! {
            div { class: "flex-1 flex flex-col justify-center",
                ListMessage { icon: rsx! { IconListMusic { size: 28 } }, title, line }
            }
        };
    }

    // Always enough for a notice of two lines, and as much as the tallest one took.
    let end_room = (use_undo().height() + 28.0).max(88.0);
    let sections = state.display_sections();
    let ranges = sections.clone();
    let has_upcoming = !sections.up_next.is_empty() || !sections.endless.is_empty();
    let row = move |entry: QueueDisplayEntry, key: String, part: Part| {
        let (at, queue_index) = (entry.display_index, entry.queue_index);
        rsx! {
            QueueRow {
                key: "{key}",
                range: (!remote).then(|| move_range(&ranges, at)).flatten(),
                entry,
                is_endless: part == Part::Endless,
                on_artist_click,
                on_move: move |song| moving.set(Some(song)),
                on_remove: move |_| press_minus(part, at, queue_index),
            }
        }
    };
    let rows = |entries: Vec<QueueDisplayEntry>, part: Part| {
        let keys = row_keys(&entries);
        entries
            .into_iter()
            .zip(keys)
            .map(|(entry, key)| row(entry, key, part))
            .collect::<Vec<_>>()
    };

    rsx! {
        div {
            class: "flex-1 min-h-0 flex flex-col [container-type:inline-size]",
            QueueToolbar {
                count,
                device,
                remote,
                can_clear: has_upcoming,
                editing,
                on_save: on_save_queue_as_playlist,
                on_clear: move |_| {
                    undo.clear_up_next();
                    focus_after_press(&format!(r#"document.getElementById("{DONE_ID}")"#));
                },
            }
            div {
                id: LIST_ID,
                tabindex: "-1",
                "data-editing": "{editing}",
                "data-remote": "{remote}",
                class: "beet-queue flex-1 min-h-0 overflow-y-auto overflow-x-hidden outline-none studio-scrollbar",
                onmounted: move |_| async move {
                    let mut drags = document::eval(&drag_script(LIST_ID));
                    while let Ok(drop) = drags.recv::<DroppedSong>().await {
                        if let Some(title) = move_song(player, &drop.song, drop.to) {
                            say_place(&title, drop.to);
                        }
                    }
                },
                // As wide as the drawer allows, whether or not a scrollbar takes room.
                div {
                    class: "w-[calc(100cqw-32px)] ml-[16px]",
                    style: "padding-bottom:{end_room}px",
                    if let Some(entry) = sections.now_playing {
                        div { role: "list", "data-part": Part::Playing.id(), aria_label: "{t.player_now_playing()}",
                            // After a removal the next song needs a minus without the focus, so
                            // another element. Only a list reads keys.
                            for (at , queue_index) in [(entry.display_index, entry.queue_index)] {
                                PlayingCard {
                                    key: "{playing_removed}",
                                    entry: entry.clone(),
                                    now: player.song_in_player(&entry.track.id),
                                    on_artist_click,
                                    on_remove: move |_| press_minus(Part::Playing, at, queue_index),
                                }
                            }
                        }
                    }

                    if !sections.up_next.is_empty() {
                        div { class: "flex items-center justify-between gap-[12px] mt-[24px] mb-[8px]",
                            h3 { class: HEADING, "{t.player_up_next()}" }
                            if state.shuffle {
                                span { title: "{t.player_shuffle()}", role: "img", aria_label: "{t.player_shuffle()}",
                                    IconShuffle { size: 16, class: "text-beet-leaf-text" }
                                }
                            }
                        }
                        div { class: "flex flex-col gap-[4px]", role: "list", "data-part": Part::UpNext.id(), aria_label: "{t.player_up_next()}",
                            {rows(sections.up_next, Part::UpNext).into_iter()}
                        }
                    }

                    EndlessRow {
                        enabled: state.endless,
                        feel: state.endless_feel,
                        finding: state.endless_loading,
                        paused: state.endless && state.repeat != RepeatMode::Off,
                        remote,
                        on_toggle: move |on| {
                            if monotonic_ms() < *switch_rests_until_ms.peek() {
                                return;
                            }
                            match on_toggle_endless {
                                Some(toggle) => toggle.call(on),
                                None => player.set_endless(on),
                            }
                        },
                        on_feel: move |feel| match on_change_endless_feel {
                            Some(change) => change.call(feel),
                            None => player.set_endless_feel(feel),
                        },
                        on_refresh: move |_| match on_refresh_endless {
                            Some(refresh) => refresh.call(()),
                            None => player.refresh_endless(),
                        },
                    }
                    if !sections.endless.is_empty() {
                        div { class: "flex flex-col gap-[4px]", role: "list", "data-part": Part::Endless.id(), aria_label: "{t.player_endless_queue_aria()}",
                            {rows(sections.endless, Part::Endless).into_iter()}
                        }
                    }

                    if !sections.earlier.is_empty() {
                        h3 { class: "{HEADING} mt-[24px] mb-[8px]", "{t.player_earlier()}" }
                        div { class: "flex flex-col gap-[4px]", role: "list", "data-part": Part::Earlier.id(), aria_label: "{t.player_earlier_aria()}",
                            {rows(sections.earlier, Part::Earlier).into_iter()}
                        }
                    }
                }
            }

            p { class: "sr-only", role: "status", aria_live: "polite", "{spoken}" }

            if let Some(song) = moving() {
                MoveSongDialog {
                    song: song.clone(),
                    on_move: {
                        let song = song.clone();
                        move |to| {
                            if move_song(player, &song, to).is_some() {
                                moving.set(Some(QueuedSong { at: to, ..song.clone() }));
                            }
                        }
                    },
                    on_promote: {
                        let song = song.clone();
                        move |queue_index| {
                            moving.set(None);
                            rest_below();
                            player.promote_to_manual(queue_index);
                            focus_moved_row(&song);
                        }
                    },
                    on_remove: move |queue_index| {
                        let part = Part::at(&player.state_signal().peek().display_sections(), song.at);
                        moving.set(None);
                        rest_below();
                        remove(part, song.at, queue_index);
                    },
                    on_close: move |_| {
                        if let Some(song) = moving.take() {
                            focus_moved_row(&song);
                        }
                    },
                }
            }
        }
        if uncovered() {
            div { aria_hidden: "true", "data-queue-rest": "true", class: "fixed inset-0 z-50" }
        }
    }
}

/// Which words of the toolbar fit beside each other. Measured with 128 songs, so that a growing
/// queue does not switch them.
#[derive(Debug, Clone, Copy, PartialEq)]
struct ToolbarRoom {
    room: f64,
    save: f64,
    clear: f64,
    clear_short: f64,
}

impl ToolbarRoom {
    fn holds(self, needed: f64) -> bool {
        // Sizes are rounded to fractions of a pixel.
        needed <= self.room + 0.5
    }

    fn names_save(self) -> bool {
        self.holds(self.save)
    }

    /// The gap before Done gives way before the word after the number does.
    fn close_to_done(self) -> bool {
        !self.holds(self.clear) && (self.holds(self.clear - 4.0) || !self.holds(self.clear_short))
    }

    fn names_songs(self) -> bool {
        self.holds(self.clear - 4.0)
    }
}

#[component]
fn QueueToolbar(
    count: usize,
    device: Option<String>,
    remote: bool,
    can_clear: bool,
    editing: Signal<bool>,
    on_save: Option<EventHandler<()>>,
    on_clear: EventHandler<()>,
) -> Element {
    const COUNT: &str = "text-[15px] leading-[20px] font-semibold whitespace-nowrap";
    const WORDS: &str = "text-[13px] leading-[18px] font-medium whitespace-nowrap";
    let t = use_i18n();
    // Until it is measured, everything is as short as it gets.
    let mut fit = use_signal(|| ToolbarRoom {
        room: 0.0,
        save: f64::INFINITY,
        clear: 0.0,
        clear_short: 0.0,
    });
    let width = |e: &Event<ResizeData>| e.get_border_box_size().map_or(0.0, |size| size.width);
    let songs = t.player_song_count(count as u64);
    let names_songs = !editing() || fit().names_songs();

    rsx! {
        div { class: "relative shrink-0 px-[16px] py-[8px]",
            div { class: "absolute inset-x-[16px] top-0 h-0 overflow-hidden invisible", aria_hidden: "true",
                div { onresize: move |e: Event<ResizeData>| fit.write().room = width(&e) }
                div {
                    class: "w-max flex items-center",
                    onresize: move |e: Event<ResizeData>| fit.write().save = width(&e),
                    span { class: COUNT, "{t.player_song_count(128)}" }
                    span { class: "ml-[12px] w-[22px]" }
                    span { class: WORDS, "{t.playlists_save_playlist_btn()}" }
                    span { class: "ml-[12px]", EditWord { editing: false } }
                }
                for (count , short) in [(t.player_song_count(128), false), ("128".to_string(), true)] {
                    div {
                        key: "{short}",
                        class: "w-max flex items-center",
                        onresize: move |e: Event<ResizeData>| {
                            let needed = width(&e);
                            let mut fit = fit.write();
                            if short { fit.clear_short = needed } else { fit.clear = needed }
                        },
                        span { class: COUNT, "{count}" }
                        span { class: "ml-[12px] {WORDS}", "{t.player_clear_up_next()}" }
                        span { class: "ml-[12px]", EditWord { editing: true } }
                    }
                }
            }

            div { class: "flex flex-wrap items-center justify-end min-h-[44px]",
                div { class: "flex-auto min-w-0",
                    p { class: "{COUNT} text-beet-text-primary",
                        if names_songs {
                            "{songs}"
                        } else {
                            span { aria_hidden: "true", title: "{songs}", "{count}" }
                            span { class: "sr-only", "{songs}" }
                        }
                    }
                    if let Some(device) = device {
                        p {
                            class: "text-[12px] leading-[16px] text-beet-text-secondary truncate",
                            title: "{t.player_on_device_badge(&device)}",
                            "{t.player_on_device_badge(&device)}"
                        }
                    }
                }
                if !remote {
                    if editing() {
                        button {
                            r#type: "button",
                            disabled: !can_clear,
                            class: "relative min-h-[44px] px-[8px] -ml-[8px] rounded-[8px] focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-beet-leaf-solid {WORDS} text-beet-crimson-text enabled:hover:bg-beet-crimson-surface disabled:opacity-40 transition-colors duration-150 cursor-pointer disabled:cursor-default",
                            onclick: move |_| on_clear.call(()),
                            "{t.player_clear_up_next()}"
                        }
                    } else if let Some(save) = on_save {
                        if fit().names_save() {
                            button {
                                r#type: "button",
                                class: "min-h-[44px] px-[8px] -ml-[8px] rounded-[8px] focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-beet-leaf-solid inline-flex items-center gap-[6px] {WORDS} text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high transition-colors duration-150 cursor-pointer",
                                onclick: move |_| save.call(()),
                                IconListPlus { size: 16 }
                                "{t.playlists_save_playlist_btn()}"
                            }
                        } else {
                            button {
                                r#type: "button",
                                aria_label: "{t.playlists_save_playlist_btn()}",
                                title: "{t.playlists_save_playlist_btn()}",
                                class: "size-[44px] -mr-[6px] rounded-[8px] inline-flex items-center justify-center text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high transition-colors duration-150 cursor-pointer",
                                onclick: move |_| save.call(()),
                                IconListPlus { size: 16 }
                            }
                        }
                    }
                    button {
                        id: DONE_ID,
                        r#type: "button",
                        class: format!(
                            "group relative inline-flex items-center min-h-[44px] cursor-pointer {}",
                            if editing() && fit().close_to_done() { "ml-0" } else { "ml-[4px]" },
                        ),
                        onclick: move |_| editing.toggle(),
                        EditWord { editing: editing() }
                    }
                }
            }
        }
    }
}

/// Edit or Done, in a box as wide as the longer of the two.
#[component]
fn EditWord(editing: bool) -> Element {
    let t = use_i18n();
    rsx! {
        span { class: "inline-grid items-center justify-items-center h-[36px] px-[12px] rounded-[8px] border border-beet-border-default bg-beet-surface group-hover:bg-beet-surface-high transition-colors duration-150 text-[13px] leading-[18px] font-semibold whitespace-nowrap",
            span { class: if editing { "[grid-area:1/1] invisible" } else { "[grid-area:1/1] text-beet-text-primary" },
                "{t.modal_edit()}"
            }
            span { class: if editing { "[grid-area:1/1] text-beet-leaf-text" } else { "[grid-area:1/1] invisible" },
                "{t.modal_done()}"
            }
        }
    }
}

#[component]
fn EndlessRow(
    enabled: bool,
    feel: EndlessFeel,
    finding: bool,
    paused: bool,
    /// Another device tunes its own Endless.
    remote: bool,
    on_toggle: EventHandler<bool>,
    on_feel: EventHandler<EndlessFeel>,
    on_refresh: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    let mut open = use_signal(|| false);
    let open_here = open() && !remote;
    let refreshing = enabled && finding && !paused;
    let (status, whole) = if paused {
        (t.player_endless_paused_short(), Some(t.player_endless_paused_repeat()))
    } else if finding {
        (t.player_endless_finding_short(), Some(t.player_endless_finding()))
    } else if remote {
        ("", None)
    } else {
        (endless_feel_label(feel, t), None)
    };
    let name = rsx! {
        span { class: "block {HEADING}", "{t.player_endless_label()}" }
        if !status.is_empty() {
            span { class: "block text-[13px] leading-[18px] text-beet-text-secondary truncate", title: whole, "{status}" }
        }
    };

    rsx! {
        div { class: "mt-[12px] pt-[12px] border-t border-beet-border-subtle",
            div { class: "flex items-center gap-[12px] min-h-[60px]",
                if remote {
                    div { class: "flex-1 min-w-0", {name} }
                } else {
                    button {
                        r#type: "button",
                        aria_expanded: "{open_here}",
                        aria_controls: open_here.then_some("endless-tuning"),
                        class: "group flex-1 min-w-0 min-h-[60px] flex items-center gap-[12px] text-left cursor-pointer",
                        onclick: move |_| open.toggle(),
                        span { class: "flex-1 min-w-0", {name} }
                        IconChevronDown {
                            size: 16,
                            class: format!(
                                "text-beet-text-tertiary group-hover:text-beet-text-primary transition-transform duration-150 motion-reduce:transition-none {}",
                                if open_here { "rotate-180" } else { "" },
                            ),
                        }
                    }
                }
                Toggle {
                    on: enabled,
                    on_class: "bg-beet-leaf-solid",
                    aria_label: t.player_endless_toggle_aria(),
                    onclick: move |_| on_toggle.call(!enabled),
                }
            }
            if open_here {
                div { id: "endless-tuning", class: "pb-[8px]",
                    div {
                        role: "radiogroup",
                        aria_label: "{t.player_endless_feel_aria()}",
                        class: "flex gap-[4px] min-h-[44px] md:pointer-fine:min-h-[36px] p-[4px] rounded-[8px] bg-beet-surface-low",
                        for (at , choice) in EndlessFeel::ALL.into_iter().enumerate() {
                            button {
                                key: "{choice.as_str()}",
                                id: "endless-feel-{at}",
                                r#type: "button",
                                role: "radio",
                                tabindex: if choice == feel { "0" } else { "-1" },
                                aria_checked: if choice == feel { "true" } else { "false" },
                                class: format!(
                                    "relative flex-auto px-[4px] rounded-[6px] text-[13px] leading-[18px] font-medium transition-colors duration-150 cursor-pointer {}",
                                    if choice == feel {
                                        "bg-beet-surface-high text-beet-text-primary"
                                    } else {
                                        "text-beet-text-secondary hover:text-beet-text-primary"
                                    },
                                ),
                                onclick: move |_| on_feel.call(choice),
                                onkeydown: move |evt: KeyboardEvent| {
                                    if let Some(next) = tab_after_key(&evt.key(), at, EndlessFeel::ALL.len()) {
                                        evt.prevent_default();
                                        on_feel.call(EndlessFeel::ALL[next]);
                                        document::eval(&format!(
                                            r#"document.getElementById("endless-feel-{next}")?.focus()"#
                                        ));
                                    }
                                },
                                "{endless_feel_label(choice, t)}"
                            }
                        }
                    }
                    button {
                        r#type: "button",
                        disabled: !enabled || paused,
                        aria_busy: refreshing.then_some("true"),
                        aria_disabled: refreshing.then_some("true"),
                        class: "mt-[8px] mx-auto min-h-[44px] md:pointer-fine:min-h-[36px] px-[12px] rounded-[8px] flex items-center gap-[8px] text-[13px] leading-[18px] font-medium text-beet-text-secondary enabled:hover:text-beet-text-primary enabled:hover:bg-beet-surface-high disabled:opacity-40 transition-colors duration-150 cursor-pointer disabled:cursor-default",
                        onclick: move |_| {
                            if !refreshing {
                                on_refresh.call(());
                            }
                        },
                        if refreshing {
                            IconLoader { size: 16 }
                        } else {
                            IconRefreshCw { size: 16 }
                        }
                        "{t.player_refresh_songs()}"
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::simple::{click, click_and_find, element_with, elements_with};
    use crate::{
        use_queue_undo_host, use_undo_host, PlaybackStatus, PlayerCommand, PlayerProvider,
        PlayerTrack, UndoNotices, UndoPlace,
    };
    use shared::endless::QueueItemOrigin;

    #[component]
    fn App(initial: PlayerState) -> Element {
        let mut state = use_signal(|| initial);
        rsx! {
            PlayerProvider {
                state,
                position_secs: use_signal(|| 0.0),
                duration_secs: use_signal(|| 180.0),
                on_command: move |command: PlayerCommand| {
                    state.write().apply_local_command(&command, &mut 0.0, &mut 0.0);
                },
                Studio {}
            }
        }
    }

    #[component]
    fn Studio() -> Element {
        let host = use_undo_host();
        use_queue_undo_host(use_player(), host);
        rsx! {
            QueuePanel { on_save_queue_as_playlist: move |_| {} }
            UndoNotices { place: UndoPlace::Drawer }
        }
    }

    fn track(title: &str, origin: QueueItemOrigin) -> PlayerTrack {
        PlayerTrack {
            id: title.to_lowercase(),
            title: title.into(),
            artist: "Hollow Pines".into(),
            duration_secs: Some(227),
            origin,
            ..Default::default()
        }
    }

    /// Opener was played, Lantern plays, Frame and Wisteria follow, then Drift from Endless.
    fn state() -> PlayerState {
        let mut state = PlayerState::default();
        state.queue = ["Opener", "Lantern", "Frame", "Wisteria"]
            .map(|title| track(title, QueueItemOrigin::Manual))
            .into();
        let mut drift = track("Drift", QueueItemOrigin::Endless);
        drift.reason_label = Some("Similar sound".into());
        drift.is_discovery = true;
        state.queue.push(drift);
        state.queue_index = Some(1);
        state.current_track = state.queue.get(1).cloned();
        state.status = PlaybackStatus::Playing;
        state.endless = true;
        state
    }

    fn open(state: PlayerState) -> VirtualDom {
        VirtualDom::new_with_props(App, AppProps { initial: state })
    }

    fn shown(state: PlayerState) -> String {
        let mut dom = open(state);
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    const EDIT: (&str, &str) = ("class", "group relative inline-flex");

    /// Clicks the element with `mark` in a queue nobody has touched yet.
    fn after_click(state: PlayerState, mark: (&str, &str)) -> String {
        let mut dom = open(state);
        let target = element_with(&mut dom, mark.0, mark.1);
        click(&mut dom, target);
        dioxus_ssr::render(&dom)
    }

    fn row<'a>(html: &'a str, title: &str) -> &'a str {
        html.split("role=\"listitem\"")
            .find(|row| row.contains(&format!("aria-label=\"Play {title}\"")))
            .unwrap_or_else(|| panic!("{title} in {html}"))
    }

    fn places(html: &str, words: &[&str]) -> Vec<usize> {
        words
            .iter()
            .map(|word| html.find(word).unwrap_or_else(|| panic!("{word} in {html}")))
            .collect()
    }

    #[test]
    fn the_playing_song_comes_first_and_what_was_played_last() {
        let html = shown(state());
        let order = places(
            &html,
            &["Play Lantern", ">Up next<", "Play Frame", "Play Wisteria", ">Endless<", "Play Drift", ">Earlier<", "Play Opener"],
        );
        assert!(order.is_sorted(), "{order:?} {html}");
        assert!(html.contains(">5 songs<"), "{html}");
        // The number is the place in the whole queue.
        assert!(row(&html, "Frame").contains(">3<"), "{html}");
        assert!(row(&html, "Drift").contains("Similar sound"), "{html}");
        assert!(row(&html, "Drift").contains("DISC"), "{html}");
    }

    #[test]
    fn the_playing_mark_moves_only_while_music_plays() {
        assert!(shown(state()).contains("beet-eq-bar"));
        let mut paused = state();
        paused.status = PlaybackStatus::Paused;
        assert!(!shown(paused).contains("beet-eq-bar"));
    }

    #[test]
    fn songs_move_within_their_own_part_and_a_single_one_has_no_handle() {
        let html = shown(state());
        assert!(row(&html, "Frame").contains("data-min=2 data-max=3"), "{html}");
        assert!(row(&html, "Wisteria").contains("data-min=2 data-max=3"), "{html}");
        assert!(row(&html, "Drift").contains("data-min=2 data-max=4"), "{html}");
        for alone in ["Lantern", "Opener"] {
            assert!(!row(&html, alone).contains("data-queue-handle"), "{html}");
            assert!(row(&html, alone).contains("data-queue-remove"), "{html}");
        }
    }

    #[test]
    fn shuffled_songs_are_listed_and_moved_in_the_order_they_play() {
        let mut state = PlayerState::default();
        state.shuffle = true;
        state.hydrate_restored_session_with_shuffle_order(
            ["Alpha", "Bravo", "Charlie", "Delta"]
                .map(|title| track(title, QueueItemOrigin::Manual))
                .into(),
            2,
            PlaybackStatus::Playing,
            Some(&[2, 3, 0, 1]),
        );
        let html = shown(state);
        let order = places(&html, &["Play Charlie", "Play Delta", "Play Alpha", "Play Bravo"]);
        assert!(order.is_sorted(), "{html}");
        assert!(row(&html, "Delta").contains("data-slot=\"1\" data-min=1 data-max=3"), "{html}");
        assert!(row(&html, "Alpha").contains("data-queue-index=\"0\""), "{html}");
        assert!(html.contains("aria-label=\"Shuffle\""), "{html}");
    }

    #[tokio::test]
    async fn edit_swaps_save_for_clear_up_next_and_back() {
        let html = shown(state());
        assert!(html.contains("aria-label=\"Save playlist\""), "{html}");
        let editing = after_click(state(), EDIT);
        assert!(editing.contains("data-editing=\"true\""), "{editing}");
        assert!(!editing.contains("aria-label=\"Save playlist\""), "{editing}");
    }

    #[tokio::test]
    async fn clear_up_next_keeps_the_playing_song_and_undo_brings_the_rest_back() {
        let mut dom = open(state());
        let edit = element_with(&mut dom, EDIT.0, EDIT.1);
        let clear = click_and_find(&mut dom, edit, "click")[0];
        let undo = click_and_find(&mut dom, clear, "click");
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("Cleared 3 songs"), "{html}");
        assert!(html.contains("Play Lantern") && html.contains("Play Opener"), "{html}");
        assert!(!html.contains("Play Frame") && !html.contains("Play Drift"), "{html}");

        click(&mut dom, *undo.last().unwrap());
        let html = dioxus_ssr::render(&dom);
        let order = places(&html, &["Play Lantern", "Play Frame", "Play Wisteria", "Play Drift", "Play Opener"]);
        assert!(order.is_sorted(), "{html}");
        assert!(!html.contains("Cleared 3 songs</span></p>"), "{html}");
    }

    #[tokio::test]
    async fn a_removed_song_can_be_brought_back_to_its_place() {
        let mut dom = open(state());
        let minus = element_with(&mut dom, "aria-label", "Remove Frame from queue");
        let undo = click_and_find(&mut dom, minus, "click");
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("Removed Frame"), "{html}");
        assert!(!html.contains("Play Frame"), "{html}");
        click(&mut dom, *undo.last().unwrap());
        let html = dioxus_ssr::render(&dom);
        assert!(places(&html, &["Play Lantern", "Play Frame", "Play Wisteria"]).is_sorted());
    }

    #[tokio::test]
    async fn remove_in_the_dialog_works_right_after_the_song_has_changed() {
        let mut dom = open(state());
        let [handle, frame, minus] =
            elements_with(&mut dom, "aria-label", ["Move Wisteria", "Play Frame", "Remove Drift from queue"]);
        let dialog = click_and_find(&mut dom, handle, "click");
        click(&mut dom, frame);
        // The row may have moved under the pointer, the dialog has not.
        click(&mut dom, minus);
        assert!(dioxus_ssr::render(&dom).contains("Play Drift"));
        click(&mut dom, *dialog.last().unwrap());
        let html = dioxus_ssr::render(&dom);
        assert!(!html.contains("Play Wisteria") && html.contains("Removed Wisteria"), "{html}");
    }

    #[tokio::test]
    async fn the_switch_of_endless_takes_no_press_right_after_a_minus() {
        // Initialize the shared clock before freezing Tokio, even when this test runs alone.
        monotonic_ms();
        tokio::time::pause();
        let mut dom = open(state());
        let [minus, switch] =
            elements_with(&mut dom, "aria-label", ["Remove Wisteria from queue", "Keep playing when the queue ends"]);
        let is_on = |dom: &VirtualDom| {
            let html = dioxus_ssr::render(dom);
            let switch = &html[html.find("role=\"switch\"").unwrap()..];
            switch[..switch.find('>').unwrap()].contains("aria-checked=\"true\"")
        };
        click(&mut dom, minus);
        click(&mut dom, switch);
        assert!(is_on(&dom), "the second press on the minus that was there");
        tokio::time::advance(std::time::Duration::from_millis(500)).await;
        click(&mut dom, switch);
        assert!(!is_on(&dom));
    }

    #[tokio::test(start_paused = true)]
    async fn what_the_dialog_lay_over_takes_no_press_right_after_it_has_closed() {
        for (title, from_the_end) in [("Wisteria", 0), ("Drift", 0), ("Drift", 1)] {
            let mut dom = open(state());
            let handle = element_with(&mut dom, "aria-label", &format!("Move {title}"));
            let mut presses = click_and_find(&mut dom, handle, "click");
            presses.truncate(presses.len() - from_the_end);
            assert!(!dioxus_ssr::render(&dom).contains("data-queue-rest"));
            click(&mut dom, *presses.last().unwrap());
            let html = dioxus_ssr::render(&dom);
            assert!(!html.contains("<dialog") && html.contains("data-queue-rest"), "{html}");
            let half_a_second = std::time::Duration::from_millis(501);
            let _ = tokio::time::timeout(half_a_second, async {
                loop {
                    dom.wait_for_work().await;
                    dom.render_immediate(&mut dioxus::core::NoOpMutations);
                }
            })
            .await;
            assert!(!dioxus_ssr::render(&dom).contains("data-queue-rest"));
        }
    }

    #[test]
    fn the_handle_opens_a_dialog_whose_moves_stop_at_the_ends() {
        let html = after_click(state(), ("aria-label", "Move Frame"));
        let dialog = &html[html.find("<dialog").unwrap()..];
        let up = dialog.find("Move up").unwrap();
        assert!(dialog[..up].contains("disabled=true"), "{dialog}");
        let down = &dialog[up..dialog.find("Move down").unwrap()];
        assert!(!down.contains("disabled=true"), "{dialog}");
        assert!(!dialog.contains("Add to up next"), "{dialog}");
        let html = after_click(state(), ("aria-label", "Move Drift"));
        assert!(html[html.find("<dialog").unwrap()..].contains("Add to up next"), "{html}");
    }

    #[test]
    fn the_dialog_keeps_its_rows_and_tells_the_place_after_a_move() {
        let mut dom = open(state());
        let handle = element_with(&mut dom, "aria-label", "Move Drift");
        let rows = click_and_find(&mut dom, handle, "click");
        let html = dioxus_ssr::render(&dom);
        let words = ["Add to up next", "Move up", "Move down", "Remove from queue"];
        let dialog = |html: &str| html[html.find("<dialog").unwrap()..].to_string();
        assert!(places(&dialog(&html), &words).is_sorted(), "{html}");
        assert!(dialog(&html).contains(">5 of 5<"), "{html}");

        // The row only an Endless song has is rendered last: Move up, Move down, Remove, Add to up next.
        // The song joins the queued ones and stays in its dialog.
        let up = rows[rows.len() - 4];
        click(&mut dom, up);
        let html = dioxus_ssr::render(&dom);
        let dialog = dialog(&html);
        assert!(places(&dialog, &words).is_sorted(), "{dialog}");
        assert!(dialog.contains(">4 of 5<"), "{dialog}");
        let add = &dialog[..dialog.find("Add to up next").unwrap()];
        assert!(add[add.rfind("<button").unwrap()..].contains(" disabled=true"), "{dialog}");
    }

    #[test]
    fn only_a_song_that_changes_by_itself_makes_the_minus_rest() {
        let mut playing = state();
        let first = SongChange::default().next(&playing, 1_000);
        assert_eq!(first.rest_until_ms, 0, "the queue was only opened");
        assert_eq!(first.next(&playing, 2_000).rest_until_ms, 0);

        playing.queue_index = Some(2);
        let changed = first.next(&playing, 2_000);
        assert_eq!(changed.rest_until_ms, 2_500);
        assert_eq!(changed.next(&playing, 2_100).rest_until_ms, 2_500);

        // Removing the song before it moves the playing one as well, but the listener did that.
        playing.queue.remove(0);
        playing.queue_index = Some(1);
        assert_eq!(changed.next(&playing, 9_000).rest_until_ms, 2_500);
    }

    #[test]
    fn a_removed_song_hands_the_focus_to_its_own_part() {
        let sections = state().display_sections();
        let parts = [0, 1, 2, 3, 4].map(|at| Part::at(&sections, at).id());
        assert_eq!(parts, ["earlier", "playing", "up-next", "up-next", "endless"]);
        let html = shown(state());
        for part in ["playing", "up-next", "endless", "earlier"] {
            assert_eq!(html.matches(&format!("data-part=\"{part}\"")).count(), 1, "{html}");
        }
    }

    #[test]
    fn endless_says_why_it_waits_in_the_line_of_its_style() {
        let html = shown(state());
        assert!(html.contains(">Balanced<"), "{html}");
        let mut finding = state();
        finding.endless_loading = true;
        let html = shown(finding.clone());
        assert!(html.contains(">Finding songs…<") && !html.contains(">Balanced<"), "{html}");
        finding.repeat = RepeatMode::All;
        let html = shown(finding);
        assert!(html.contains("title=\"Paused while Repeat is active\">Paused while Repeat is on<"), "{html}");
    }

    #[test]
    fn the_endless_styles_and_refresh_wait_behind_its_name() {
        let closed = shown(state());
        assert!(!closed.contains("role=\"radio\"") && !closed.contains("Refresh songs"), "{closed}");
        let html = after_click(state(), ("aria-expanded", "false"));
        let styles: Vec<_> = html
            .split("</button>")
            .filter(|button| button.contains("role=\"radio\""))
            .collect();
        assert_eq!(styles.len(), 3, "{html}");
        for (style, (word, chosen)) in styles
            .iter()
            .zip([("Familiar", false), ("Balanced", true), ("Adventurous", false)])
        {
            assert!(style.ends_with(word) && style.contains(&format!("aria-checked=\"{chosen}\"")), "{style}");
        }
        assert!(html.contains("Refresh songs"), "{html}");
    }

    #[test]
    fn refresh_keeps_its_place_and_the_focus_while_songs_are_found() {
        let refresh = |state: PlayerState| {
            let html = after_click(state, ("aria-expanded", "false"));
            let word = html.find("Refresh songs").unwrap();
            html[html[..word].rfind("<button").unwrap()..word].to_string()
        };
        let mut finding = state();
        finding.endless_loading = true;
        let busy = refresh(finding.clone());
        assert!(busy.contains("aria-busy=\"true\"") && !busy.contains(" disabled=true"), "{busy}");
        finding.repeat = RepeatMode::All;
        let paused = refresh(finding);
        assert!(paused.contains(" disabled=true"), "{paused}");
    }

    #[test]
    fn the_queue_of_another_device_offers_only_what_reaches_it() {
        let mut remote = state();
        remote.remote_device_id = Some("kitchen".into());
        remote.remote_device_name = Some("Kitchen".into());
        let html = shown(remote);
        assert!(html.contains(">On Kitchen<"), "{html}");
        assert!(html.contains("data-remote=\"true\""), "{html}");
        for gone in ["aria-label=\"Save playlist\"", "data-queue-handle", "aria-expanded"] {
            assert!(!html.contains(gone), "{gone} in {html}");
        }
        assert!(html.contains("data-queue-remove") && html.contains("role=\"switch\""), "{html}");
    }

    #[test]
    fn an_empty_queue_shows_no_controls() {
        let html = shown(PlayerState::default());
        assert!(html.contains("Queue is empty"), "{html}");
        assert!(html.contains("Play a song to start a new queue."), "{html}");
        assert!(!html.contains("<button") && !html.contains("role=\"switch\""), "{html}");
    }

    #[test]
    fn the_toolbar_gives_up_the_gap_before_the_word_and_the_word_before_the_number() {
        let room = |room| ToolbarRoom { room, save: 311.0, clear: 299.0, clear_short: 264.0 };
        let shape = |r: ToolbarRoom| (r.names_save(), r.names_songs(), r.close_to_done());
        assert_eq!(shape(room(320.0)), (true, true, false));
        assert_eq!(shape(room(299.0)), (false, true, false));
        assert_eq!(shape(room(296.0)), (false, true, true));
        assert_eq!(shape(room(287.0)), (false, false, false));
        assert_eq!(shape(room(261.0)), (false, false, true));
    }

    #[test]
    fn copies_of_a_song_have_keys_of_their_own() {
        let mut queue = state();
        queue.queue.insert(2, queue.queue[2].clone());
        let keys = row_keys(&queue.display_sections().up_next);
        assert_eq!(keys, ["frame#1", "frame#2", "wisteria#1"]);
    }
}
