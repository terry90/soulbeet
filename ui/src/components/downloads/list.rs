//! The Transfers list of every client that renders with Dioxus: what needs its listener, then
//! what is moving, then what is over.

use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;

use dioxus::core::Task;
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
        TransferAction::RemoveFromList => rsx! { IconX { size: 16 } },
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
    let mut rows = rows;
    rows.sort_by_key(|row| row.section);
    let sections: Vec<Vec<ListRow>> = (rows.chunk_by(|a, b| a.section == b.section))
        .map(<[ListRow]>::to_vec)
        .collect();
    let gap = if nested { "space-y-5" } else { "space-y-7" };
    rsx! {
        div {
            class: if wide() { format!("{gap} sm:space-y-8 outline-none") } else { format!("{gap} outline-none") },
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
            class: "space-y-3",
            div { class: "space-y-1",
                div { class: "flex items-center justify-between gap-3",
                    div { class: "flex items-center gap-2 min-w-0",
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
                            class: "-my-3 -mr-2 inline-flex items-center min-h-11 px-2 rounded-[8px] text-[13px] font-medium text-right text-beet-text-secondary hover:text-beet-text-primary transition-colors cursor-pointer disabled:opacity-50 disabled:cursor-wait",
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
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn Row(row: ListRow, wide: bool, handlers: ListHandlers) -> Element {
    use TransferAction as Action;
    let t = use_i18n();
    let mut songs_open = use_signal(|| false);
    // The matches, or the sources, are open inside the card.
    let mut panel_open = use_signal(|| false);
    let mut loading = use_signal(|| None::<Task>);
    let mut importing = use_signal(|| false);
    let mut stopping = use_signal(|| false);
    let mut notice = use_signal(|| None::<String>);
    let draft = use_picker_draft();

    let load = use_callback(move |target: ImportTarget| {
        if *importing.peek() || loading.peek().is_some() {
            return;
        }
        notice.set(None);
        let answer = handlers.load_choices.call(target.item.clone());
        let task = spawn(async move {
            let answer = answer.await;
            loading.set(None);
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
        spawn(async move {
            if let Err(reason) = answer.await {
                importing.set(false);
                notice.set(Some(reason));
            }
        });
    });
    let stop = use_callback(move |items: Vec<String>| {
        let Some(stop) = handlers.stop.filter(|_| !*stopping.peek()) else {
            return;
        };
        notice.set(None);
        stopping.set(true);
        let answer = stop.call(items);
        spawn(async move {
            if let Err(reason) = answer.await {
                notice.set(Some(reason));
            }
            stopping.set(false);
        });
    });
    let (key, target) = (row.key.clone(), row.import.clone());
    let act = use_callback(move |action: TransferAction| match (action, &target) {
        (Action::ChooseMatch, Some(target)) => load.call(target.clone()),
        (Action::TryAgain | Action::MatchAgain, Some(_)) => import.call(ImportChoice::Auto),
        (Action::CurrentTags, Some(_)) => import.call(ImportChoice::AsIs),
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
    let lead = rsx! {
        span { class: "w-11 h-11 shrink-0 rounded-[8px] bg-beet-surface-high inline-flex items-center justify-center text-beet-text-secondary",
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
                        span { class: "inline-flex items-center gap-1 whitespace-nowrap",
                            "{t.player_track_count(row.songs.len() as u64)}"
                            if songs_open() {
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
    const LEAD: &str = "grow shrink basis-[12.5rem] min-w-0 flex items-center gap-3 text-left";
    rsx! {
        div {
            role: "group",
            aria_label: "{row.title}",
            "data-testid": "transfer-row",
            "data-focus-row": "",
            class: if wide { "p-3.5 pl-4" } else { "p-3.5" },
            div { class: "flex items-center gap-3",
                if has_songs {
                    button {
                        r#type: "button",
                        class: "{LEAD} rounded-[8px] cursor-pointer",
                        aria_expanded: songs_open(),
                        onclick: move |_| songs_open.toggle(),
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
                match row.end.clone() {
                    RowEnd::None => rsx! {},
                    RowEnd::Stop { percent, items } => rsx! {
                        StopButton {
                            percent,
                            label: if has_songs { t.downloads_cancel_album() } else { t.downloads_cancel_download() },
                            class: "-mr-1.5",
                            busy: stopping(),
                            onclick: move |()| stop.call(items.clone()),
                        }
                    },
                    RowEnd::Working => rsx! {
                        span { class: "-mr-1.5 w-11 h-11 shrink-0 inline-flex items-center justify-center text-beet-accent-text",
                            IconLoader { size: 20 }
                        }
                    },
                    RowEnd::InLibrary => rsx! { InLibrary {} },
                    RowEnd::Over(label) => rsx! {
                        span { class: "shrink-0 text-[13px] text-beet-text-secondary", "{label}" }
                    },
                }
                if !menu.is_empty() {
                    RowMenu { title: row.title.clone(), actions: menu, on_action: act }
                }
            }
            {below}
            PickerNotice { notice }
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
            if songs_open() {
                ul { class: "mt-3.5 -mx-3.5 -mb-3.5 px-4 py-1 border-t border-beet-border-subtle",
                    for song in row.songs.iter().cloned() {
                        Song {
                            key: "{song.item}",
                            song,
                            stopping: stopping(),
                            on_stop: move |item| stop.call(vec![item]),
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
                if wide { "shrink-0 min-w-[168px]" } else { "mt-3.5 w-full" },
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

/// How much is downloaded, around the cross that stops it.
#[component]
fn StopButton(
    percent: u8,
    #[props(into)] label: String,
    #[props(default)] class: &'static str,
    busy: bool,
    onclick: EventHandler,
) -> Element {
    rsx! {
        button {
            r#type: "button",
            class: "group/stop relative w-11 h-11 shrink-0 rounded-full inline-flex items-center justify-center text-beet-text-secondary hover:text-beet-crimson-text transition-colors cursor-pointer aria-disabled:cursor-wait {class}",
            title: "{label}",
            aria_label: "{label}",
            aria_disabled: busy,
            onclick: move |_| {
                if !busy {
                    onclick.call(());
                }
            },
            svg {
                width: "35",
                height: "35",
                view_box: "0 0 35 35",
                fill: "none",
                stroke_width: "2.5",
                "aria-hidden": "true",
                class: "absolute -rotate-90",
                circle { class: "stroke-beet-surface-highest", cx: "17.5", cy: "17.5", r: "16.25" }
                if percent > 0 {
                    circle {
                        class: "stroke-beet-leaf-solid transition-[stroke-dasharray] duration-300 motion-reduce:transition-none",
                        cx: "17.5",
                        cy: "17.5",
                        r: "16.25",
                        path_length: "100",
                        stroke_dasharray: "{percent} 100",
                        stroke_linecap: "round",
                    }
                }
            }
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
            class: "shrink-[999] min-w-4 h-5 overflow-hidden flex flex-wrap justify-end gap-x-1.5 text-[13px] leading-5 text-beet-leaf-text",
            span { class: "h-5 inline-flex items-center", IconCheck { size: 16 } }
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
        li { class: "flex items-center justify-between gap-3 min-h-[52px]",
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
                    class: "-ml-1.5 -mr-2",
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
        div { class: "relative shrink-0 -mr-1.5",
            button {
                r#type: "button",
                aria_haspopup: "menu",
                aria_expanded: open(),
                aria_label: "{name}",
                title: "{name}",
                class: "w-11 h-11 rounded-full inline-flex items-center justify-center text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high aria-expanded:bg-beet-surface-highest aria-expanded:text-beet-text-primary transition-colors cursor-pointer",
                onmounted: move |e| trigger.set(Some(MenuTriggerRef(e.data()))),
                onclick: move |_| open.toggle(),
                IconMoreHorizontal { size: 18 }
            }
            if open() {
                StudioMenu {
                    aria_label: name.clone(),
                    popover_class: "absolute right-0 top-full mt-1 z-50 w-[min(288px,90vw)]".to_string(),
                    trigger_el: trigger(),
                    on_close: move |_| open.set(false),
                    for action in others.iter().copied() {
                        MenuItem { key: "{action:?}", action, on_pick }
                    }
                    if has_discard {
                        if !others.is_empty() {
                            div { role: "separator", class: "my-1.5 border-t border-beet-border-default" }
                        }
                        MenuItem { action: TransferAction::Discard, on_pick }
                    }
                }
            }
        }
    }
}

#[component]
fn MenuItem(action: TransferAction, on_pick: EventHandler<TransferAction>) -> Element {
    let t = use_i18n();
    let (icon_tone, text_tone) = match action {
        TransferAction::Discard => ("text-beet-crimson-text", "text-beet-crimson-text"),
        _ => ("text-beet-text-secondary", "text-beet-text-primary"),
    };
    rsx! {
        button {
            r#type: "button",
            role: "menuitem",
            class: "w-full min-h-11 flex items-start gap-3 px-2.5 py-2.5 rounded-[8px] text-left hover:bg-beet-surface-highest focus:bg-beet-surface-highest transition-colors cursor-pointer",
            onclick: move |_| on_pick.call(action),
            span { class: "h-5 inline-flex items-center shrink-0 {icon_tone}", {action_icon(action)} }
            span { class: "min-w-0 flex-1",
                span { class: "block text-[14px] font-medium leading-5 {text_tone}", "{action_label(t, action)}" }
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
    use std::cell::RefCell;

    thread_local! {
        static ASKED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
        static CHOICES: RefCell<Option<Result<MatchChoices, String>>> =
            const { RefCell::new(None) };
    }

    fn ask(what: String) {
        ASKED.with(|asked| asked.borrow_mut().push(what));
    }

    fn asked() -> Vec<String> {
        ASKED.with(|asked| std::mem::take(&mut *asked.borrow_mut()))
    }

    /// The list of these downloads, whose handlers write down what they are asked.
    fn list(rows: Vec<DownloadProgress>) -> VirtualDom {
        asked();
        VirtualDom::new_with_props(
            |rows: Vec<DownloadProgress>| {
                let handlers = ListHandlers {
                    on_action: use_callback(|(key, action): (String, TransferAction)| {
                        ask(format!("{action:?} {key}"));
                    }),
                    stop: Some(use_callback(|items: Vec<String>| {
                        ask(format!("stop {}", items.join(" + ")));
                        Box::pin(async { Err("The source is busy.".to_string()) })
                            as Pin<Box<dyn Future<Output = Result<(), String>>>>
                    })),
                    load_choices: use_callback(|item: String| {
                        ask(format!("matches {item}"));
                        let answer = CHOICES.with(|choices| choices.borrow_mut().take());
                        Box::pin(async move {
                            match answer {
                                Some(answer) => answer,
                                None => std::future::pending().await,
                            }
                        })
                            as Pin<Box<dyn Future<Output = Result<MatchChoices, String>>>>
                    }),
                    import: use_callback(|(item, choice): (String, ImportChoice)| {
                        ask(format!("import {item} {choice:?}"));
                        Box::pin(std::future::pending())
                            as Pin<Box<dyn Future<Output = Result<(), String>>>>
                    }),
                    matches: None,
                    sources: None,
                };
                let options = RowOptions {
                    retry_and_details: true,
                };
                let rows: Vec<ListRow> = (transfer_cards(&rows).iter())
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
        assert_eq!(
            asked(),
            ["stop Night Garden/01 Cold Frame.flac + Night Garden/02 Moth Lantern.flac"]
        );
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
