//! The Transfers list of every client that renders with Dioxus: what needs its listener, then
//! what is moving, then what is over.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;

use dioxus::core::{spawn_forever, Runtime, Task};
use dioxus::prelude::*;
use shared::download::{ImportChoice, MatchChoices};
use shared::transfers::SongStatus;
use soulbeet_i18n::{use_i18n, Translator};

use super::focus;
use super::picker::{use_picker_draft, ChoicesLoader, PickerBody, PickerNotice};
use super::rows::{ImportTarget, ListRow, ListSection, RowEnd, SongRow, TransferAction};
use crate::{
    button_classes, restore_focus_to_trigger, ButtonShape, ButtonSize, ButtonVariant,
    IconAlertCircle, IconAlertTriangle, IconCheck, IconChevronDown, IconChevronUp, IconDisc3,
    IconFolderInput, IconInfo, IconListMusic, IconLoader, IconMoreHorizontal, IconMusic,
    IconRefreshCw, IconSlidersHorizontal, IconTrash2, IconX, MenuTriggerRef, StudioMenu,
};

/// From this width on, the main button of a row fits beside its text.
const WIDE_LIST_PX: f64 = 560.0;

/// Imports the row's item again the way the choice says. Resolves to Ok once the server accepted
/// it, or to why it did not.
pub type ImportHandler =
    Callback<(String, ImportChoice), Pin<Box<dyn Future<Output = Result<(), String>>>>>;

/// Stops the downloads of these items. Resolves to why the server refused, if it did.
pub type StopHandler = Callback<Vec<String>, Pin<Box<dyn Future<Output = Result<(), String>>>>>;

/// The matches of a row, for a client that shows them its own way.
#[derive(Clone, PartialEq)]
pub struct MatchesShown {
    pub choices: MatchChoices,
    pub busy: bool,
    pub on_choose: Callback<ImportChoice>,
}

/// What a list asks its client to do.
#[derive(Clone, Copy, PartialEq)]
pub struct ListHandlers {
    /// Every action on the row with this key that is no import of its kept download.
    pub on_action: Callback<(String, TransferAction)>,
    /// None where nothing on the list can be stopped.
    pub stop: Option<StopHandler>,
    pub load_choices: ChoicesLoader,
    pub import: ImportHandler,
    /// Shows the matches in place of the shared picker.
    pub matches: Option<Callback<MatchesShown, Element>>,
    /// Shows the sources of the row with this key inside its card, in place of
    /// `TransferAction::PickSource`.
    pub sources: Option<Callback<String, Element>>,
}

fn action_label(t: Translator, action: TransferAction) -> &'static str {
    match action {
        TransferAction::ChooseMatch => t.downloads_choose_match(),
        TransferAction::PickSource => t.downloads_pick_source(),
        TransferAction::TryAgain => t.downloads_try_again(),
        TransferAction::MatchAgain => t.downloads_match_again(),
        TransferAction::CurrentTags => t.downloads_current_tags(),
        TransferAction::StopDownloads => t.downloads_cancel_album(),
        TransferAction::Details => t.downloads_diag_details(),
        TransferAction::RemoveFromList => t.downloads_dismiss(),
        TransferAction::Discard => t.downloads_discard_files(),
    }
}

fn action_hint(t: Translator, action: TransferAction) -> Option<&'static str> {
    match action {
        TransferAction::MatchAgain => Some(t.downloads_match_again_hint()),
        TransferAction::CurrentTags => Some(t.downloads_current_tags_hint()),
        TransferAction::Discard => Some(t.downloads_discard_files_hint()),
        _ => None,
    }
}

fn action_icon(action: TransferAction) -> Element {
    match action {
        TransferAction::ChooseMatch => rsx! { IconListMusic { size: 16 } },
        TransferAction::PickSource => rsx! { IconSlidersHorizontal { size: 16 } },
        TransferAction::TryAgain | TransferAction::MatchAgain => {
            rsx! { IconRefreshCw { size: 16 } }
        }
        TransferAction::CurrentTags => rsx! { IconFolderInput { size: 16 } },
        TransferAction::Details => rsx! { IconInfo { size: 16 } },
        TransferAction::StopDownloads | TransferAction::RemoveFromList => {
            rsx! { IconX { size: 16 } }
        }
        TransferAction::Discard => rsx! { IconTrash2 { size: 16 } },
    }
}

fn section_title(t: Translator, section: ListSection) -> &'static str {
    match section {
        ListSection::NeedsSource => t.downloads_needs_source(),
        ListSection::NeedsMatch => t.downloads_state_needs_match(),
        ListSection::Failed => t.downloads_state_failed(),
        ListSection::InProgress => t.downloads_state_in_progress(),
        ListSection::Completed => t.downloads_state_completed(),
    }
}

fn section_id(section: ListSection) -> &'static str {
    match section {
        ListSection::NeedsSource => "needs-source",
        ListSection::NeedsMatch => "needs-match",
        ListSection::Failed => "failed",
        ListSection::InProgress => "in-progress",
        ListSection::Completed => "completed",
    }
}

/// What a row keeps while it moves from one section to another.
#[derive(Clone, Copy, PartialEq)]
struct Kept {
    /// The rows whose songs are shown, by key.
    open: Signal<HashSet<String>>,
    /// The items the server was asked to stop.
    stopping: Signal<HashSet<String>>,
    /// Why it refused, by the key of the row.
    refused: Signal<HashMap<String, String>>,
    stop: Callback<(String, Vec<String>)>,
}

fn use_kept(stop: Option<StopHandler>) -> Kept {
    let mut stopping = use_signal(HashSet::<String>::new);
    let mut refused = use_signal(HashMap::<String, String>::new);
    let stop = use_callback(move |(key, mut items): (String, Vec<String>)| {
        items.retain(|item| !stopping.peek().contains(item));
        let Some(stop) = stop.filter(|_| !items.is_empty()) else {
            return;
        };
        refused.write().remove(&key);
        stopping.write().extend(items.iter().cloned());
        let answer = stop.call(items.clone());
        // An album takes one request per song, which leaving the list does not cut short.
        spawn_forever(async move {
            let answer = answer.await;
            if let Ok(mut stopping) = stopping.try_write() {
                stopping.retain(|item| !items.contains(item));
            }
            if let (Err(reason), Ok(mut refused)) = (answer, refused.try_write()) {
                refused.insert(key, reason);
            }
        });
    });
    Kept {
        open: use_signal(HashSet::new),
        stopping,
        refused,
        stop,
    }
}

impl Kept {
    /// A row is built anew once it has nothing kept any more. Its request goes on, as the client
    /// still has to hear why the server refused it.
    fn spawn(self, request: impl Future<Output = ()> + 'static) -> Task {
        Runtime::current().in_scope(self.open.origin_scope(), || spawn(request))
    }
}

#[component]
pub fn TransferList(
    rows: Vec<ListRow>,
    handlers: ListHandlers,
    /// Clears what is under Completed.
    on_clear: EventHandler,
    #[props(default)] clearing: bool,
    /// Under a heading of its own, so the sections step back.
    #[props(default)]
    nested: bool,
) -> Element {
    // The width of the list itself decides: the drawer is narrow on a wide screen.
    let mut wide = use_signal(|| false);
    // The buttons that take rows off the list go with them.
    let mut list = use_signal(|| None::<Rc<MountedData>>);
    let asked = handlers.on_action;
    let on_action = use_callback(move |(key, action): (String, TransferAction)| {
        asked.call((key, action));
        if action == TransferAction::RemoveFromList {
            focus(list.peek().clone());
        }
    });
    let handlers = ListHandlers {
        on_action,
        ..handlers
    };
    let kept = use_kept(handlers.stop);
    let mut rows = rows;
    rows.sort_by_key(|row| row.section);
    let sections: Vec<Vec<ListRow>> = (rows.chunk_by(|a, b| a.section == b.section))
        .map(<[ListRow]>::to_vec)
        .collect();
    // Sizes are in px: a rem is smaller on phones.
    let gap = match (wide(), nested) {
        (true, _) => "space-y-[32px]",
        (false, true) => "space-y-[20px]",
        (false, false) => "space-y-[28px]",
    };
    rsx! {
        div {
            class: "{gap} outline-none",
            tabindex: "-1",
            "data-focus-list": "",
            onmounted: move |e| list.set(Some(e.data())),
            onresize: move |e: Event<ResizeData>| {
                let is_wide = e.get_border_box_size().is_ok_and(|size| size.width >= WIDE_LIST_PX);
                if *wide.peek() != is_wide {
                    wide.set(is_wide);
                }
            },
            for rows in sections {
                Section {
                    key: "{section_id(rows[0].section)}",
                    rows,
                    wide: wide(),
                    nested,
                    handlers,
                    kept,
                    on_clear: move |()| {
                        on_clear.call(());
                        focus(list.peek().clone());
                    },
                    clearing,
                }
            }
        }
    }
}

/// Never without rows.
#[component]
fn Section(
    rows: Vec<ListRow>,
    wide: bool,
    nested: bool,
    handlers: ListHandlers,
    kept: Kept,
    on_clear: EventHandler,
    clearing: bool,
) -> Element {
    let t = use_i18n();
    let section = rows[0].section;
    let title = section_title(t, section);
    let hint = match section {
        ListSection::NeedsSource => Some(t.downloads_needs_source_hint()),
        ListSection::NeedsMatch => Some(t.downloads_needs_match_hint()),
        ListSection::Completed => Some(t.downloads_clear_history_hint()),
        ListSection::Failed | ListSection::InProgress => None,
    };
    // Rows with a button stand by themselves, the others share a card.
    let cards: Vec<Vec<ListRow>> = (rows.chunk_by(|a, b| a.main.is_none() && b.main.is_none()))
        .map(<[ListRow]>::to_vec)
        .collect();
    rsx! {
        section {
            aria_label: title,
            "data-testid": "transfers-{section_id(section)}",
            class: "space-y-[12px]",
            div { class: "space-y-[4px]",
                div { class: "flex items-center justify-between gap-[12px]",
                    div { class: "flex items-center gap-[8px] min-w-0",
                        match section {
                            ListSection::NeedsSource | ListSection::NeedsMatch => rsx! {
                                IconAlertTriangle { size: 18, class: "text-beet-gold" }
                            },
                            ListSection::Failed => rsx! {
                                IconAlertCircle { size: 18, class: "text-beet-crimson-text" }
                            },
                            _ => rsx! {},
                        }
                        h3 {
                            class: if nested {
                                "text-[15px] font-semibold leading-[1.3] text-beet-text-primary"
                            } else {
                                "text-[18px] font-semibold tracking-[-0.015em] leading-[1.25] text-beet-text-primary"
                            },
                            "{title}"
                        }
                    }
                    if section == ListSection::Completed {
                        button {
                            r#type: "button",
                            // The target is taller than the line it is on.
                            class: "-my-[12px] -mr-[8px] inline-flex items-center min-h-[44px] px-[8px] rounded-[8px] text-[13px] font-medium text-right text-beet-text-secondary hover:text-beet-text-primary transition-colors cursor-pointer disabled:opacity-50 disabled:cursor-wait",
                            disabled: clearing,
                            onclick: move |_| on_clear.call(()),
                            "{t.downloads_clear_history()}"
                        }
                    }
                }
                if let Some(hint) = hint {
                    p { class: "text-[13px] leading-[1.45] text-beet-text-secondary", "{hint}" }
                }
            }
            for (nth, card) in cards.into_iter().enumerate() {
                div {
                    key: "{card[0].main.map_or_else(|| nth.to_string(), |_| card[0].key.clone())}",
                    class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle divide-y divide-beet-border-subtle",
                    for row in card {
                        // Another kept song of an album starts over.
                        Row {
                            key: "{row.key} {row.import.as_ref().map(|import| import.item.as_str()).unwrap_or_default()}",
                            row,
                            wide,
                            handlers,
                            kept,
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn Row(row: ListRow, wide: bool, handlers: ListHandlers, kept: Kept) -> Element {
    use TransferAction as Action;
    let t = use_i18n();
    // The matches, or the sources, are open inside the card.
    let mut panel_open = use_signal(|| false);
    let mut loading = use_signal(|| None::<Task>);
    let mut importing = use_signal(|| false);
    let mut notice = use_signal(|| None::<String>);
    let draft = use_picker_draft();

    let load = use_callback(move |target: ImportTarget| {
        if *importing.peek() || loading.peek().is_some() {
            return;
        }
        notice.set(None);
        let answer = handlers.load_choices.call(target.item.clone());
        let task = kept.spawn(async move {
            let answer = answer.await;
            match loading.try_write() {
                Ok(mut loading) => *loading = None,
                Err(_) => return,
            }
            match answer {
                Ok(choices) => {
                    draft.fill(choices, &target.item, target.batch_label.as_deref());
                    panel_open.set(true);
                }
                // A failed reopen still shows the list it loaded before.
                Err(reason) => {
                    notice.set(Some(reason));
                    panel_open.set(draft.has_choices());
                }
            }
        });
        loading.set(Some(task));
    });
    let target = row.import.clone();
    let import = use_callback(move |choice: ImportChoice| {
        let Some(target) = target.clone().filter(|_| !*importing.peek()) else {
            return;
        };
        if let Some(task) = loading.take() {
            task.cancel();
        }
        notice.set(None);
        importing.set(true);
        let answer = handlers.import.call((target.item, choice));
        // An accepted import stays busy until the row moves on.
        kept.spawn(async move {
            if let (Err(reason), Ok(mut importing)) = (answer.await, importing.try_write()) {
                *importing = false;
                notice.set(Some(reason));
            }
        });
    });
    let (key, target) = (row.key.clone(), row.import.clone());
    let stoppable = row.stoppable.clone();
    let act = use_callback(move |action: TransferAction| match (action, &target) {
        (Action::ChooseMatch, Some(target)) => load.call(target.clone()),
        (Action::TryAgain | Action::MatchAgain, Some(_)) => import.call(ImportChoice::Auto),
        (Action::CurrentTags, Some(_)) => import.call(ImportChoice::AsIs),
        (Action::StopDownloads, _) => kept.stop.call((key.clone(), stoppable.clone())),
        (Action::PickSource, _) if handlers.sources.is_some() => panel_open.set(true),
        _ => handlers.on_action.call((key.clone(), action)),
    });

    let is_loading = loading.read().is_some();
    let is_open = panel_open();
    // While its matches load or show, the button is about them.
    let main = match row.main {
        Some(_) if row.import.is_some() && (is_loading || is_open) => Some(Action::ChooseMatch),
        main => main,
    };
    let mut menu = row.menu.clone();
    menu.retain(|action| Some(*action) != main);
    let button = main.map(|action| {
        let has_panel = match action {
            Action::ChooseMatch => true,
            Action::PickSource => handlers.sources.is_some(),
            _ => false,
        };
        let is_busy = is_loading || importing();
        rsx! {
            MainButton {
                label: match action {
                    Action::ChooseMatch if is_loading => t.downloads_finding_matches(),
                    Action::ChooseMatch if is_open => t.downloads_hide_matches(),
                    action => action_label(t, action),
                },
                gold: matches!(action, Action::ChooseMatch | Action::PickSource) && !is_open,
                wide,
                busy: is_busy,
                expanded: has_panel.then_some(is_open),
                onclick: move |()| {
                    if is_open && has_panel {
                        panel_open.set(false);
                    } else {
                        act.call(action);
                    }
                },
            }
        }
    });
    let (beside, below) = if wide { (button, None) } else { (None, button) };
    let has_songs = !row.songs.is_empty();
    let songs_open = has_songs && kept.open.read().contains(&row.key);
    let toggle_songs = {
        let (mut open, key) = (kept.open, row.key.clone());
        move |_| {
            let mut open = open.write();
            if !open.remove(&key) {
                open.insert(key.clone());
            }
        }
    };
    let is_stopping = |item: &String| kept.stopping.read().contains(item);
    let stops_all = !row.stoppable.is_empty() && row.stoppable.iter().all(is_stopping);
    // Once nothing is left to stop, the row itself says how that went.
    let not_stopped = (kept.refused.read().get(&row.key))
        .filter(|_| !row.stoppable.is_empty())
        .cloned();
    let key = row.key.clone();
    let on_stop_song = use_callback(move |item: String| {
        kept.stop.call((key.clone(), vec![item]));
    });
    let lead = rsx! {
        span { class: "w-[44px] h-[44px] shrink-0 rounded-[8px] bg-beet-surface-high inline-flex items-center justify-center text-beet-text-secondary",
            if has_songs {
                IconDisc3 { size: 20 }
            } else {
                IconMusic { size: 20 }
            }
        }
        span { class: "min-w-0 flex-1",
            span { class: "block text-[15px] font-semibold leading-[1.35] text-beet-text-primary [overflow-wrap:anywhere]",
                "{row.title}"
            }
            if has_songs || !row.artist.is_empty() {
                span { class: "block text-[13px] leading-[1.5] text-beet-text-secondary [overflow-wrap:anywhere]",
                    "{row.artist}"
                    if has_songs {
                        if !row.artist.is_empty() {
                            " · "
                        }
                        span { class: "inline-flex items-center gap-[4px] whitespace-nowrap",
                            "{t.player_track_count(row.songs.len() as u64)}"
                            if songs_open {
                                IconChevronUp { size: 14 }
                            } else {
                                IconChevronDown { size: 14 }
                            }
                        }
                    }
                }
            }
            if let Some(note) = &row.note {
                span { class: "block text-[13px] leading-[1.5] text-beet-text-primary [overflow-wrap:anywhere]",
                    "{note}"
                }
            }
        }
    };
    // The end gives way before the text does.
    const LEAD: &str = "grow shrink basis-[200px] min-w-0 flex items-center gap-[12px] text-left";
    // What is seen ends as far from the right edge of the card as it starts from the left one.
    let (margins, songs_margins) = match wide {
        true => ("px-[16px]", "-mx-[16px] px-[16px]"),
        false => ("px-[14px]", "-mx-[14px] px-[14px]"),
    };
    rsx! {
        div {
            role: "group",
            aria_label: "{row.title}",
            "data-testid": "transfer-row",
            "data-focus-row": "",
            class: "py-[14px] {margins}",
            div { class: "flex items-center gap-[12px]",
                if has_songs {
                    button {
                        r#type: "button",
                        class: "{LEAD} rounded-[8px] cursor-pointer",
                        aria_expanded: songs_open,
                        onclick: toggle_songs,
                        {lead}
                    }
                } else if row.opens_details {
                    button {
                        r#type: "button",
                        class: "{LEAD} rounded-[8px] cursor-pointer",
                        aria_haspopup: "dialog",
                        onclick: move |_| act.call(Action::Details),
                        {lead}
                    }
                } else {
                    div { class: LEAD, {lead} }
                }
                {beside}
                match row.end {
                    RowEnd::None => rsx! {},
                    RowEnd::Stop(percent) => rsx! {
                        StopButton {
                            percent,
                            label: if has_songs { t.downloads_cancel_album() } else { t.downloads_cancel_download() },
                            busy: stops_all,
                            onclick: move |()| act.call(Action::StopDownloads),
                        }
                    },
                    // As large as the ring before it, which it follows.
                    RowEnd::Working => rsx! {
                        span { class: "h-[44px] shrink-0 inline-flex items-center",
                            Ring { percent: 25, class: "stroke-beet-accent-text", turning: true }
                        }
                    },
                    RowEnd::InLibrary => rsx! { InLibrary {} },
                    RowEnd::Over(label) => rsx! {
                        span { class: "shrink-0 text-[13px] text-beet-text-secondary", "{label}" }
                    },
                }
                if !menu.is_empty() {
                    RowMenu { title: row.title.clone(), actions: menu, stopping: stops_all, on_action: act }
                }
            }
            {below}
            PickerNotice { text: notice().or(not_stopped) }
            if is_open {
                if let (Some(_), Some(choices)) = (&row.import, draft.choices()) {
                    match handlers.matches {
                        Some(show) => show.call(MatchesShown { choices, busy: importing(), on_choose: import }),
                        None => rsx! {
                            PickerBody { draft, choices, busy: importing(), on_choose: import, notice }
                        },
                    }
                } else if let Some(show) = handlers.sources {
                    {show.call(row.key.clone())}
                }
            }
            if songs_open {
                ul { class: "mt-[14px] -mb-[14px] {songs_margins} py-[4px] border-t border-beet-border-subtle",
                    for song in row.songs.iter().cloned() {
                        Song {
                            key: "{song.item}",
                            stopping: is_stopping(&song.item),
                            song,
                            on_stop: on_stop_song,
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn MainButton(
    label: &'static str,
    gold: bool,
    wide: bool,
    busy: bool,
    /// Whether what it opens inside the card is open.
    expanded: Option<bool>,
    onclick: EventHandler,
) -> Element {
    let variant = match gold {
        true => ButtonVariant::Gold,
        false => ButtonVariant::Secondary,
    };
    rsx! {
        button {
            r#type: "button",
            class: format!(
                "{} font-semibold {} {}",
                button_classes(variant, ButtonSize::Lg, ButtonShape::Pill),
                if wide { "shrink-0 min-w-[168px]" } else { "mt-[14px] w-full" },
                if busy { "cursor-wait" } else { "" },
            ),
            aria_expanded: expanded,
            aria_busy: busy,
            // It keeps the keyboard focus while it waits.
            aria_disabled: busy,
            onclick: move |_| {
                if !busy {
                    onclick.call(());
                }
            },
            if busy {
                IconLoader { size: 16 }
            }
            "{label}"
            if !busy && expanded == Some(true) {
                IconChevronUp { size: 16 }
            }
        }
    }
}

/// 36 px across, with this much of it drawn.
#[component]
fn Ring(percent: u8, class: &'static str, #[props(default)] turning: bool) -> Element {
    rsx! {
        svg {
            width: "36",
            height: "36",
            view_box: "0 0 36 36",
            fill: "none",
            stroke_width: "2.5",
            "aria-hidden": "true",
            class: if turning { "animate-spin motion-reduce:animate-none" } else { "absolute -rotate-90" },
            circle { class: "stroke-beet-surface-highest", cx: "18", cy: "18", r: "16.75" }
            if percent > 0 {
                circle {
                    class: "{class} transition-[stroke-dasharray] duration-300 motion-reduce:transition-none",
                    cx: "18",
                    cy: "18",
                    r: "16.75",
                    path_length: "100",
                    stroke_dasharray: "{percent} 100",
                    stroke_linecap: "round",
                }
            }
        }
    }
}

/// How much is downloaded, around the cross that stops it. The target reaches over the ring.
#[component]
fn StopButton(
    percent: u8,
    #[props(into)] label: String,
    busy: bool,
    onclick: EventHandler,
) -> Element {
    rsx! {
        button {
            r#type: "button",
            class: "relative -mx-[4px] w-[44px] h-[44px] shrink-0 rounded-full inline-flex items-center justify-center text-beet-text-secondary hover:text-beet-crimson-text transition-colors cursor-pointer aria-disabled:cursor-wait",
            title: "{label}",
            aria_label: "{label}",
            aria_disabled: busy,
            onclick: move |_| {
                if !busy {
                    onclick.call(());
                }
            },
            Ring { percent, class: "stroke-beet-leaf-solid" }
            IconX { size: 14 }
        }
    }
}

/// Only the check stays where the words do not fit: they wrap into a line that is not shown.
#[component]
fn InLibrary() -> Element {
    let t = use_i18n();
    let label = t.downloads_state_in_library();
    rsx! {
        span {
            title: label,
            class: "shrink-[999] min-w-[14px] h-[20px] overflow-hidden flex flex-wrap justify-end gap-x-[8px] text-[13px] leading-[20px] text-beet-leaf-text",
            // The check ends 2 px inside its icon.
            span { class: "-mr-[2px] h-[20px] inline-flex items-center", IconCheck { size: 16 } }
            span { class: "whitespace-nowrap", "{label}" }
        }
    }
}

#[component]
fn Song(song: SongRow, stopping: bool, on_stop: EventHandler<String>) -> Element {
    let t = use_i18n();
    let (label, percent) = match song.status {
        SongStatus::NeedsMatch => (t.downloads_state_needs_match().to_string(), None),
        SongStatus::Failed => (t.downloads_state_failed().to_string(), None),
        SongStatus::Queued => (t.downloads_state_queued().to_string(), Some(0)),
        SongStatus::Downloading(percent) => (t.downloads_percent(percent), Some(percent)),
        SongStatus::Waiting => (t.downloads_state_waiting().to_string(), None),
        SongStatus::Adding => (t.downloads_adding_to_library().to_string(), None),
        SongStatus::Cancelled => (t.downloads_state_cancelled().to_string(), None),
        SongStatus::InLibrary => (String::new(), None),
    };
    let SongRow { item, title, .. } = song;
    rsx! {
        li { class: "flex items-center justify-between gap-[12px] min-h-[52px]",
            span { class: "grow shrink basis-32 min-w-0 text-[14px] leading-snug text-beet-text-primary [overflow-wrap:anywhere]",
                "{title}"
            }
            if song.status == SongStatus::InLibrary {
                InLibrary {}
            } else {
                span { class: "text-[13px] text-right text-beet-text-secondary", "{label}" }
            }
            if let Some(percent) = percent {
                StopButton {
                    percent,
                    label: "{t.downloads_cancel_download()}: {title}",
                    busy: stopping,
                    onclick: move |()| on_stop.call(item.clone()),
                }
            }
        }
    }
}

#[component]
fn RowMenu(
    title: String,
    actions: Vec<TransferAction>,
    /// The server was asked to stop all it can already.
    stopping: bool,
    on_action: Callback<TransferAction>,
) -> Element {
    let t = use_i18n();
    let mut open = use_signal(|| false);
    let mut trigger = use_signal(|| None::<MenuTriggerRef>);
    let name = t.track_row_actions_for(&title);
    let on_pick = use_callback(move |action| {
        open.set(false);
        restore_focus_to_trigger(trigger());
        on_action.call(action);
    });
    let mut others = actions;
    let all = others.len();
    others.retain(|action| *action != TransferAction::Discard);
    let has_discard = others.len() < all;
    rsx! {
        // The dots, not their target, end where the text of other rows does. The target ends with
        // the card, so the dots sit 1 px off its middle.
        div { class: "relative shrink-0 -ml-[12px] -mr-[14px]",
            button {
                r#type: "button",
                aria_haspopup: "menu",
                aria_expanded: open(),
                aria_label: "{name}",
                title: "{name}",
                class: "group/dots w-[44px] h-[44px] pl-[2px] rounded-full inline-flex items-center justify-center text-beet-text-secondary hover:text-beet-text-primary aria-expanded:text-beet-text-primary transition-colors cursor-pointer",
                onmounted: move |e| trigger.set(Some(MenuTriggerRef(e.data()))),
                onclick: move |_| open.toggle(),
                span { class: "w-[32px] h-[32px] rounded-full inline-flex items-center justify-center group-hover/dots:bg-beet-surface-high group-aria-expanded/dots:bg-beet-surface-highest transition-colors",
                    IconMoreHorizontal { size: 18 }
                }
            }
            if open() {
                StudioMenu {
                    aria_label: name.clone(),
                    popover_class: "absolute right-0 top-full mt-1 z-50 w-[min(288px,90vw)]".to_string(),
                    trigger_el: trigger(),
                    on_close: move |_| open.set(false),
                    for action in others.iter().copied() {
                        MenuItem {
                            key: "{action:?}",
                            action,
                            disabled: stopping && action == TransferAction::StopDownloads,
                            on_pick,
                        }
                    }
                    if has_discard {
                        if !others.is_empty() {
                            div { role: "separator", class: "my-[6px] border-t border-beet-border-default" }
                        }
                        MenuItem { action: TransferAction::Discard, on_pick }
                    }
                }
            }
        }
    }
}

#[component]
fn MenuItem(
    action: TransferAction,
    #[props(default)] disabled: bool,
    on_pick: EventHandler<TransferAction>,
) -> Element {
    let t = use_i18n();
    let (icon_tone, text_tone) = match action {
        TransferAction::Discard => ("text-beet-crimson-text", "text-beet-crimson-text"),
        _ => ("text-beet-text-secondary", "text-beet-text-primary"),
    };
    rsx! {
        button {
            r#type: "button",
            role: "menuitem",
            disabled,
            class: "w-full min-h-[44px] flex items-start gap-[12px] p-[10px] rounded-[8px] text-left hover:bg-beet-surface-highest focus:bg-beet-surface-highest transition-colors cursor-pointer disabled:opacity-50 disabled:cursor-wait",
            onclick: move |_| on_pick.call(action),
            span { class: "h-[20px] inline-flex items-center shrink-0 {icon_tone}", {action_icon(action)} }
            span { class: "min-w-0 flex-1",
                span { class: "block text-[14px] font-medium leading-[20px] {text_tone}", "{action_label(t, action)}" }
                if let Some(hint) = action_hint(t, action) {
                    span { class: "block text-[12px] leading-[1.45] text-beet-text-secondary", "{hint}" }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::rows::{transfer_row, RowOptions};
    use super::*;
    use dioxus::core::ElementId;
    use shared::download::{DownloadProgress, DownloadState as State, MatchKind};
    use shared::transfers::transfer_cards;
    use soulbeet_i18n::Locale;
    use std::cell::{Cell, RefCell};
    use std::task::{Poll, Waker};

    thread_local! {
        static ASKED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
        static ROWS: RefCell<Option<Signal<Vec<DownloadProgress>>>> = const { RefCell::new(None) };
        /// How many requests the server still answers, and who waits for the next answer.
        static ANSWERS: Cell<usize> = const { Cell::new(0) };
        static WAITS: RefCell<Option<Waker>> = const { RefCell::new(None) };
        static CHOICES: RefCell<Option<Result<MatchChoices, String>>> =
            const { RefCell::new(None) };
    }

    fn ask(what: String) {
        ASKED.with(|asked| asked.borrow_mut().push(what));
    }

    fn asked() -> Vec<String> {
        ASKED.with(|asked| std::mem::take(&mut *asked.borrow_mut()))
    }

    /// Lets the server answer the next request.
    fn answer(dom: &mut VirtualDom) {
        ANSWERS.set(ANSWERS.get() + 1);
        if let Some(waits) = WAITS.take() {
            waits.wake();
        }
        crate::settle_and_find(dom, "click");
    }

    async fn answered() {
        std::future::poll_fn(|cx| {
            if ANSWERS.get() == 0 {
                WAITS.replace(Some(cx.waker().clone()));
                return Poll::Pending;
            }
            ANSWERS.set(ANSWERS.get() - 1);
            Poll::Ready(())
        })
        .await
    }

    /// What a client does with a refusal once it comes.
    async fn refused(item: String) -> String {
        answered().await;
        ask(format!("refused {item}"));
        "The files are gone.".to_string()
    }

    /// The downloads change while the list is shown.
    fn change(dom: &mut VirtualDom, rows: Vec<DownloadProgress>) {
        let mut shown = ROWS.with(|rows| rows.borrow().unwrap());
        dom.in_scope(ScopeId::ROOT, || shown.set(rows));
        crate::settle_and_find(dom, "click");
    }

    /// The list of these downloads, whose handlers write down what they are asked.
    fn list(rows: Vec<DownloadProgress>) -> VirtualDom {
        asked();
        ANSWERS.set(0);
        VirtualDom::new_with_props(
            |rows: Vec<DownloadProgress>| {
                let handlers = ListHandlers {
                    on_action: use_callback(|(key, action): (String, TransferAction)| {
                        ask(format!("{action:?} {key}"));
                    }),
                    stop: Some(use_callback(|items: Vec<String>| {
                        Box::pin(async move {
                            for item in items {
                                ask(format!("stop {item}"));
                                answered().await;
                            }
                            Err("The source is busy.".to_string())
                        })
                            as Pin<Box<dyn Future<Output = Result<(), String>>>>
                    })),
                    load_choices: use_callback(|item: String| {
                        ask(format!("matches {item}"));
                        let answer = CHOICES.with(|choices| choices.borrow_mut().take());
                        Box::pin(async move {
                            match answer {
                                Some(answer) => answer,
                                None => Err(refused(item).await),
                            }
                        })
                            as Pin<Box<dyn Future<Output = Result<MatchChoices, String>>>>
                    }),
                    import: use_callback(|(item, choice): (String, ImportChoice)| {
                        ask(format!("import {item} {choice:?}"));
                        Box::pin(async move { Err(refused(item).await) })
                            as Pin<Box<dyn Future<Output = Result<(), String>>>>
                    }),
                    matches: None,
                    sources: None,
                };
                let options = RowOptions {
                    retry_and_details: true,
                };
                let shown = use_signal(|| rows);
                use_hook(|| ROWS.set(Some(shown)));
                let rows: Vec<ListRow> = (transfer_cards(&*shown.read()).iter())
                    .map(|card| transfer_row(Translator(Locale::En), card, options))
                    .collect();
                rsx! {
                    TransferList { rows, handlers, on_clear: |_| ask("clear".into()) }
                }
            },
            rows,
        )
    }

    fn song(item: &str, state: State) -> DownloadProgress {
        DownloadProgress::queued(item.into(), "peer".into(), item.into(), 1).with_state(state)
    }

    fn track(item: &str, state: State) -> DownloadProgress {
        song(item, state).with_batch("b1".into(), "Hollow Pines - Night Garden".into())
    }

    fn kept(row: DownloadProgress) -> DownloadProgress {
        DownloadProgress {
            retryable: true,
            ..row
        }
    }

    fn html(dom: &VirtualDom) -> String {
        dioxus_ssr::render(dom)
    }

    /// Every text of `html`, in its order.
    fn texts(html: &str) -> Vec<&str> {
        (html.split('<').skip(1))
            .filter_map(|part| part.split_once('>').map(|(_, text)| text.trim()))
            .filter(|text| !text.is_empty())
            .collect()
    }

    /// What can be clicked in a list of one row that waits: its button, its dots, then the row.
    /// Elements that depend on state are built from the last one on.
    fn waiting(rows: Vec<DownloadProgress>) -> (VirtualDom, Vec<ElementId>) {
        let mut dom = list(rows);
        let clicks = crate::listeners(&mut dom, "click");
        (dom, clicks)
    }

    fn after<'a>(html: &'a str, marker: &str) -> &'a str {
        &html[html
            .find(marker)
            .unwrap_or_else(|| panic!("{marker} in {html}"))..]
    }

    #[test]
    fn sections_come_in_one_order_and_only_while_they_have_rows() {
        let mut dom = list(vec![
            song("Listed.flac", State::Imported),
            song("Moving.flac", State::Queued),
            song("Broken.flac", State::Failed("timed out".into())),
            kept(song("Unsure.flac", State::ImportSkipped)),
        ]);
        dom.rebuild_in_place();
        let page = html(&dom);
        let mut at = 0;
        for heading in ["Needs a match", "Failed", "In progress", "Completed"] {
            let found = page[at..].find(&format!(">{heading}</h3>"));
            at += found.unwrap_or_else(|| panic!("{heading} in {page}"));
        }
        assert!(!page.contains("Needs a source"), "{page}");
        // Said once for its section, with nothing about numbers.
        for once in [
            "Choose the right release to add these tracks to your library.",
            "Clearing history keeps the music in your library.",
            ">Clear history<",
        ] {
            assert_eq!(page.matches(once).count(), 1, "{once} in {page}");
        }

        let mut dom = list(vec![song("Moving.flac", State::Queued)]);
        dom.rebuild_in_place();
        let page = html(&dom);
        assert!(!page.contains("Completed"), "{page}");
        assert!(!page.contains("Clear history"), "{page}");
    }

    #[test]
    fn an_unfinished_album_is_one_card_with_its_finished_songs_inside() {
        let (mut dom, clicks) = waiting(vec![
            track("Night Garden/01 Cold Frame.flac", State::Imported),
            kept(track(
                "Night Garden/02 Moth Lantern.flac",
                State::ImportSkipped,
            )),
        ]);
        let page = html(&dom);
        assert_eq!(page.matches("transfer-row").count(), 1, "{page}");
        assert!(!page.contains("Completed"), "{page}");
        assert!(page.contains("1 already in your library"), "{page}");
        assert!(!page.contains("Cold Frame"), "{page}");

        crate::click(&mut dom, clicks[2]);
        let page = html(&dom);
        let songs = texts(after(&page, "<ul"));
        assert_eq!(
            songs,
            ["Cold Frame", "In library", "Moth Lantern", "Needs a match"]
        );
    }

    #[test]
    fn the_menu_explains_each_choice_and_sets_the_deletion_apart() {
        let (mut dom, clicks) = waiting(vec![kept(song("Unsure.flac", State::ImportSkipped))]);
        let items = crate::click_and_find(&mut dom, clicks[1], "click");
        let page = html(&dom);
        let menu = after(&page, "role=\"menu\"");
        let menu = &menu[..menu.find("Choose match").unwrap()];
        assert_eq!(
            texts(menu),
            [
                "Try matching again",
                "Looks for the right release again.",
                "Import with current tags",
                "Keeps the names already in the files.",
                "Details",
                "Discard downloaded files…",
                "Nothing is deleted until you confirm.",
            ]
        );
        let discard = after(menu, "role=\"separator\"");
        assert!(texts(discard)[0].starts_with("Discard"), "{discard}");

        // Opening the review is all the last item does.
        crate::click(&mut dom, *items.last().unwrap());
        assert_eq!(asked(), ["Discard item:Unsure.flac"]);
        assert!(!html(&dom).contains("role=\"menu\""));
    }

    fn choose(answer: Option<Result<MatchChoices, String>>) -> (VirtualDom, ElementId) {
        CHOICES.with(|choices| *choices.borrow_mut() = answer);
        let (mut dom, clicks) = waiting(vec![kept(song("Unsure.flac", State::ImportSkipped))]);
        crate::click(&mut dom, clicks[0]);
        (dom, clicks[0])
    }

    #[test]
    fn the_button_waits_for_the_matches_then_hides_them() {
        let (mut dom, button) = choose(None);
        let page = html(&dom);
        let waiting = crate::opening_tag(&page, "aria-expanded=false aria-busy=true");
        assert!(waiting.contains("aria-disabled=true"), "{waiting}");
        assert!(page.contains("Finding matches…"), "{page}");
        crate::click(&mut dom, button);
        assert_eq!(asked(), ["matches Unsure.flac"]);

        let found = MatchChoices {
            kind: MatchKind::Track,
            candidates: vec![],
            missing_tags: false,
        };
        let (mut dom, button) = choose(Some(Ok(found)));
        let page = html(&dom);
        assert!(page.contains("Hide matches"), "{page}");
        assert!(!page.contains("Choose match"), "{page}");
        crate::click(&mut dom, button);
        let page = html(&dom);
        assert!(page.contains("Choose match"), "{page}");
        assert!(!page.contains("Hide matches"), "{page}");
    }

    #[test]
    fn matches_that_do_not_load_leave_the_button_and_the_reason() {
        let (dom, _) = choose(Some(Err("Could not reach the server.".into())));
        let page = html(&dom);
        assert!(page.contains("Choose match"), "{page}");
        let reason = after(&page, "Choose match");
        assert!(reason.contains("Could not reach the server."), "{page}");
        assert!(page.contains("aria-busy=false"), "{page}");
    }

    #[test]
    fn an_import_from_the_menu_is_sent_once() {
        let (mut dom, clicks) = waiting(vec![kept(song("Unsure.flac", State::ImportSkipped))]);
        for _ in 0..2 {
            let items = crate::click_and_find(&mut dom, clicks[1], "click");
            crate::click(&mut dom, items[3]);
        }
        assert_eq!(asked(), ["import Unsure.flac AsIs"]);
        let page = html(&dom);
        assert!(page.contains("aria-busy=true"), "{page}");
    }

    #[test]
    fn a_refusal_reaches_the_client_after_its_row_has_nothing_kept_any_more() {
        for imports in [false, true] {
            let (mut dom, clicks) = waiting(vec![kept(song("Unsure.flac", State::ImportSkipped))]);
            if imports {
                let items = crate::click_and_find(&mut dom, clicks[1], "click");
                crate::click(&mut dom, items[3]);
            } else {
                crate::click(&mut dom, clicks[0]);
            }
            assert_eq!(asked().len(), 1);
            let failed = song("Unsure.flac", State::Failed("gone".into()));
            change(&mut dom, vec![failed]);
            assert!(html(&dom).contains(">Failed</h3>"));
            answer(&mut dom);
            assert_eq!(asked(), ["refused Unsure.flac"], "imports {imports}");
        }
    }

    #[test]
    fn the_ring_of_an_album_stops_all_of_it_and_that_of_a_song_only_the_song() {
        let half = DownloadProgress {
            percent: 44.0,
            ..track("Night Garden/01 Cold Frame.flac", State::InProgress)
        };
        let mut dom = list(vec![
            half,
            track("Night Garden/02 Moth Lantern.flac", State::Queued),
            track("Night Garden/03 Greenhouse Radio.flac", State::Importing),
        ]);
        let [ring, lead] = crate::listeners(&mut dom, "click")[..] else {
            panic!("{}", html(&dom))
        };
        let page = html(&dom);
        assert!(
            page.contains("aria-label=\"Cancel album downloads\""),
            "{page}"
        );
        crate::click(&mut dom, ring);
        answer(&mut dom);
        assert_eq!(
            asked(),
            [
                "stop Night Garden/01 Cold Frame.flac",
                "stop Night Garden/02 Moth Lantern.flac"
            ]
        );
        answer(&mut dom);
        // A refusal is told on the row.
        assert!(html(&dom).contains("The source is busy."));

        let songs = crate::click_and_find(&mut dom, lead, "click");
        let page = html(&dom);
        assert_eq!(
            texts(after(&page, "<ul")),
            [
                "Cold Frame",
                "44%",
                "Moth Lantern",
                "Queued",
                "Greenhouse Radio",
                "Adding to library"
            ]
        );
        assert_eq!(songs.len(), 2, "{page}");
        crate::click(&mut dom, songs[1]);
        assert_eq!(asked(), ["stop Night Garden/02 Moth Lantern.flac"]);
    }

    #[test]
    fn an_album_with_a_failed_song_says_what_still_downloads_and_can_be_stopped() {
        let (mut dom, clicks) = waiting(vec![
            track(
                "Night Garden/01 Cold Frame.flac",
                State::Failed("timed out".into()),
            ),
            track("Night Garden/02 Moth Lantern.flac", State::InProgress),
            track("Night Garden/03 Greenhouse Radio.flac", State::Queued),
        ]);
        let page = html(&dom);
        assert!(
            page.contains(">The download did not finish · 2 still downloading<"),
            "{page}"
        );
        crate::click(&mut dom, clicks[1]);
        let page = html(&dom);
        assert!(page.contains(">Cancel album downloads<"), "{page}");
    }

    #[test]
    fn a_stop_goes_on_while_its_album_moves_to_another_section() {
        let album = |first: State| {
            vec![
                track("Night Garden/01 Cold Frame.flac", first),
                track("Night Garden/02 Moth Lantern.flac", State::InProgress),
                track("Night Garden/03 Greenhouse Radio.flac", State::Queued),
            ]
        };
        let mut dom = list(album(State::InProgress));
        let ring = crate::listeners(&mut dom, "click")[0];
        crate::click(&mut dom, ring);
        assert_eq!(asked(), ["stop Night Garden/01 Cold Frame.flac"]);
        change(&mut dom, album(State::Failed("timed out".into())));
        assert!(html(&dom).contains(">Failed</h3>"));
        for next in ["02 Moth Lantern", "03 Greenhouse Radio"] {
            answer(&mut dom);
            assert_eq!(asked(), [format!("stop Night Garden/{next}.flac")]);
        }
        answer(&mut dom);
        let page = html(&dom);
        assert!(page.contains("The source is busy."), "{page}");
    }

    #[test]
    fn the_width_of_the_list_decides_where_the_button_goes() {
        let mut dom = list(vec![kept(song("Unsure.flac", State::ImportSkipped))]);
        let observed = crate::listeners(&mut dom, "resize")[0];
        let button_comes_first = |dom: &VirtualDom| {
            let page = html(dom);
            page.find("Choose match") < page.find("aria-haspopup=\"menu\"")
        };
        assert!(!button_comes_first(&dom));
        crate::resize(&mut dom, observed, WIDE_LIST_PX);
        assert!(button_comes_first(&dom));
        crate::resize(&mut dom, observed, WIDE_LIST_PX - 1.0);
        assert!(!button_comes_first(&dom));
    }

    #[test]
    fn clear_history_is_asked_once_and_names_no_song() {
        let mut dom = list(vec![
            song("Listed.flac", State::Imported),
            song("Stopped.flac", State::Cancelled),
        ]);
        let clear = *crate::listeners(&mut dom, "click").last().unwrap();
        crate::click(&mut dom, clear);
        assert_eq!(asked(), ["clear"]);
    }
}
