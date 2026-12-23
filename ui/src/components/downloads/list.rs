//! The Transfers list of every client that renders with Dioxus: what needs its listener, then
//! what is moving, then what is over.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;

use dioxus::core::spawn_forever;
use dioxus::prelude::*;
use shared::download::{ImportChoice, MatchChoices};
use shared::freshness::Freshness;
use shared::transfers::{SongStatus, TransferAction, TransferSection};
use soulbeet_i18n::{use_i18n, Translator};

use super::picker::{use_picker_draft, ChoicesLoader, PickerBody, PickerNotice};
use super::rows::{ImportTarget, ListRow, RowEnd, SongRow};
use super::status::use_is_settling;
use super::{focus, use_freshness, use_held, HELD_LOOK};
use crate::{
    button_classes, restore_focus_to_trigger, ButtonShape, ButtonSize, ButtonVariant,
    ChangingWords, IconAlertCircle, IconAlertTriangle, IconCheck, IconChevronDown, IconChevronUp,
    IconDisc3, IconFolderInput, IconInfo, IconListMusic, IconMoreHorizontal, IconMusic,
    IconRefreshCw, IconSlidersHorizontal, IconTrash2, IconX, LossyChip, MenuTriggerRef, Notices,
    StudioMenu,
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
    /// Why the last choice was refused.
    pub refusal: Option<String>,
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

fn section_title(t: Translator, section: TransferSection) -> &'static str {
    match section {
        TransferSection::NeedsSource => t.downloads_needs_source(),
        TransferSection::NeedsMatch => t.downloads_state_needs_match(),
        TransferSection::Failed => t.downloads_state_failed(),
        TransferSection::InProgress => t.downloads_state_in_progress(),
        TransferSection::Completed => t.downloads_state_completed(),
    }
}

fn section_id(section: TransferSection) -> &'static str {
    match section {
        TransferSection::NeedsSource => "needs-source",
        TransferSection::NeedsMatch => "needs-match",
        TransferSection::Failed => "failed",
        TransferSection::InProgress => "in-progress",
        TransferSection::Completed => "completed",
    }
}

/// The items the server was asked to stop, in every list: the drawer and Activity show the same
/// downloads, and a row is built anew in another section.
static STOPPING: GlobalSignal<HashSet<String>> = Signal::global(HashSet::new);
/// What the server refused, by the key of the row.
static REFUSED: GlobalSignal<HashMap<String, Refusal>> = Signal::global(HashMap::new);

#[derive(Clone, PartialEq)]
struct Refusal {
    asked: Asked,
    reason: String,
}

/// What the server is asked for, with the kept download it is about.
#[derive(Clone, PartialEq)]
enum Asked {
    Stop,
    Matches(String),
    Import(String),
}

impl Asked {
    /// Whether the row still offers it. Otherwise it says itself how that went.
    fn is_offered(&self, row: &ListRow) -> bool {
        match self {
            Self::Stop => !row.stoppable.is_empty(),
            Self::Matches(item) | Self::Import(item) => {
                row.import.as_ref().is_some_and(|kept| kept.item == *item)
            }
        }
    }
}

/// Where a row stands. In another place it is built anew.
type Place = (String, TransferSection, bool, Option<String>);

fn place(row: &ListRow) -> Place {
    let import = row.import.as_ref().map(|import| import.item.clone());
    (row.key.clone(), row.section, row.main.is_some(), import)
}

/// What the rows of one list share.
#[derive(Clone, Copy, PartialEq)]
struct Shared {
    /// The rows whose songs are shown, by key.
    open: Signal<HashSet<String>>,
    /// The row with the keyboard focus.
    focused: CopyValue<Option<Place>>,
    /// Asks something of the server for the row with this key.
    ask: Callback<(String, Asked, Request)>,
}

/// Resolves to why the server refused, if it did.
type Request = Pin<Box<dyn Future<Output = Result<(), String>>>>;

/// `is_shown` is None for a list that is in sight as long as it is there.
fn use_shared(is_shown: Option<Signal<bool>>) -> Shared {
    let open = use_signal(HashSet::<String>::new);
    let notices = try_use_context::<Notices>();
    let ask = use_callback(move |(key, asked, request): (String, Asked, Request)| {
        REFUSED.write().remove(&key);
        // Its listener hears the answer also after leaving the list.
        spawn_forever(async move {
            let Err(reason) = request.await else {
                return;
            };
            let in_sight = open.try_peek().is_ok()
                && is_shown.is_none_or(|shown| shown.try_peek().is_ok_and(|shown| *shown));
            if let Some(notices) = notices.filter(|_| !in_sight) {
                notices.show(reason.clone());
            }
            REFUSED.write().insert(key, Refusal { asked, reason });
        });
    });
    Shared {
        open,
        focused: use_hook(|| CopyValue::new(None)),
        ask,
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
    /// Whether the list is in sight, where it stays built while it is not.
    #[props(default)]
    is_shown: Option<Signal<bool>>,
    /// What stands in for the rows while there are none.
    #[props(default)]
    empty: Option<Element>,
) -> Element {
    // The width of the list itself decides: the drawer is narrow on a wide screen.
    let mut wide = use_signal(|| None::<bool>);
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
    let shared = use_shared(is_shown);
    let mut focused = shared.focused;
    let is_gone =
        (focused.peek().as_ref()).is_some_and(|had| !rows.iter().any(|r| place(r) == *had));
    if is_gone {
        focused.set(None);
        focus(list.peek().clone());
    }
    // A download that starts over starts without the reasons of the last one.
    use_effect(use_reactive((&rows,), move |(rows,)| {
        let is_over = |key: &String, refusal: &Refusal| {
            !rows
                .iter()
                .any(|row| row.key == *key && refusal.asked.is_offered(row))
        };
        if handlers.stop.is_some() && REFUSED.peek().iter().any(|(key, r)| is_over(key, r)) {
            REFUSED
                .write()
                .retain(|key, refusal| !is_over(key, refusal));
        }
    }));
    let mut rows = rows;
    rows.sort_by_key(|row| row.section);
    let sections: Vec<Vec<ListRow>> = (rows.chunk_by(|a, b| a.section == b.section))
        .map(<[ListRow]>::to_vec)
        .collect();
    // The message in place of the list has a button where a row now has one.
    let is_settling = use_is_settling(!sections.is_empty());
    // Sizes are in px: a rem is smaller on phones.
    let is_wide = wide() == Some(true);
    let gap = match (is_wide, nested) {
        (true, _) => "space-y-[32px]",
        (false, true) => "space-y-[20px]",
        (false, false) => "space-y-[28px]",
    };
    rsx! {
        div {
            // Not seen before it is known how wide it is.
            class: if wide().is_some() { "{gap} outline-none" } else { "{gap} outline-none invisible" },
            class: if is_settling { "pointer-events-none" },
            tabindex: "-1",
            "data-focus-list": "",
            onmounted: move |e| list.set(Some(e.data())),
            onresize: move |e: Event<ResizeData>| {
                let is_wide = e.get_border_box_size().is_ok_and(|size| size.width >= WIDE_LIST_PX);
                if *wide.peek() != Some(is_wide) {
                    wide.set(Some(is_wide));
                }
            },
            if sections.is_empty() {
                {empty}
            }
            for rows in sections {
                Section {
                    key: "{section_id(rows[0].section)}",
                    rows,
                    wide: is_wide,
                    nested,
                    handlers,
                    shared,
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
    shared: Shared,
    on_clear: EventHandler,
    clearing: bool,
) -> Element {
    let t = use_i18n();
    let held = use_held();
    let section = rows[0].section;
    let title = section_title(t, section);
    let hint = match section {
        TransferSection::NeedsSource => Some(t.downloads_needs_source_hint()),
        TransferSection::NeedsMatch => Some(t.downloads_needs_match_hint()),
        TransferSection::Completed => Some(t.downloads_clear_history_hint()),
        TransferSection::Failed | TransferSection::InProgress => None,
    };
    // Rows with a button stand by themselves, the others share a card. A shared card is told apart
    // by its place among them, so it stays when its first row goes.
    let mut shared_cards = 0;
    let cards: Vec<(String, Vec<ListRow>)> = (rows
        .chunk_by(|a, b| a.main.is_none() && b.main.is_none()))
    .map(|card| {
        let key = match card[0].main {
            Some(_) => card[0].key.clone(),
            None => {
                shared_cards += 1;
                shared_cards.to_string()
            }
        };
        (key, card.to_vec())
    })
    .collect();
    rsx! {
        section {
            aria_label: title,
            "data-testid": "transfers-{section_id(section)}",
            class: "space-y-[12px]",
            div { class: "space-y-[7px]",
                div { class: "flex items-center justify-between gap-[12px]",
                    div { class: "flex items-center gap-[8px] min-w-0",
                        match section {
                            TransferSection::NeedsSource | TransferSection::NeedsMatch => rsx! {
                                IconAlertTriangle { size: 18, class: "text-beet-gold" }
                            },
                            TransferSection::Failed => rsx! {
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
                    if section == TransferSection::Completed {
                        button {
                            r#type: "button",
                            // The target is taller than the line it is on.
                            class: "-my-[12px] -mr-[8px] inline-flex items-center min-h-[44px] px-[8px] rounded-[8px] text-[13px] font-medium text-right text-beet-text-secondary hover:text-beet-text-primary transition-colors cursor-pointer disabled:opacity-50 disabled:cursor-wait",
                            class: if held.is_some() { "{HELD_LOOK}" },
                            disabled: clearing,
                            aria_disabled: held.is_some(),
                            title: held,
                            onclick: move |_| {
                                if held.is_none() {
                                    on_clear.call(());
                                }
                            },
                            "{t.downloads_clear_history()}"
                        }
                    }
                }
                if let Some(hint) = hint {
                    p { class: "text-[13px] leading-[1.45] text-beet-text-secondary", "{hint}" }
                }
            }
            for (key, card) in cards {
                div {
                    key: "{key}",
                    class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle divide-y divide-beet-border-subtle",
                    for row in card {
                        // Another kept song of an album starts over.
                        Row {
                            key: "{row.key} {row.import.as_ref().map(|import| import.item.as_str()).unwrap_or_default()}",
                            row,
                            wide,
                            handlers,
                            shared,
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn Row(row: ListRow, wide: bool, handlers: ListHandlers, shared: Shared) -> Element {
    use TransferAction as Action;
    let t = use_i18n();
    let freshness = use_freshness();
    let held = use_held().filter(|_| !row.is_own);
    // The matches, or the sources, are open inside the card.
    let mut panel_open = use_signal(|| false);
    let mut loading = use_signal(|| false);
    let draft = use_picker_draft();
    let is_busy = row.busy;

    let key = row.key.clone();
    let load = use_callback(move |target: ImportTarget| {
        if is_busy || *loading.peek() {
            return;
        }
        loading.set(true);
        let answer = handlers.load_choices.call(target.item.clone());
        let asked = Asked::Matches(target.item.clone());
        let request = Box::pin(async move {
            let answer = answer.await;
            let Ok(is_awaited) = loading
                .try_write()
                .map(|mut loading| std::mem::take(&mut *loading))
            else {
                // The row was built anew, and still says why there are none.
                return answer.map(|_| ());
            };
            if !is_awaited {
                return Ok(());
            }
            match answer {
                Ok(choices) => {
                    draft.fill(choices, &target.item, target.batch_label.as_deref());
                    panel_open.set(true);
                    Ok(())
                }
                // A failed reopen still shows the list it loaded before.
                Err(reason) => {
                    panel_open.set(draft.has_choices());
                    Err(reason)
                }
            }
        });
        shared.ask.call((key.clone(), asked, request));
    });
    let (key, target) = (row.key.clone(), row.import.clone());
    let import = use_callback(move |choice: ImportChoice| {
        let Some(target) = target.clone().filter(|_| !is_busy && held.is_none()) else {
            return;
        };
        loading.set(false);
        let request = handlers.import.call((target.item.clone(), choice));
        shared
            .ask
            .call((key.clone(), Asked::Import(target.item), request));
    });
    let key = row.key.clone();
    let stop = use_callback(move |mut items: Vec<String>| {
        items.retain(|item| !STOPPING.peek().contains(item));
        let Some(stop) = (handlers.stop).filter(|_| !items.is_empty() && held.is_none()) else {
            return;
        };
        STOPPING.write().extend(items.iter().cloned());
        let answer = stop.call(items.clone());
        let request = Box::pin(async move {
            let answer = answer.await;
            STOPPING.write().retain(|item| !items.contains(item));
            answer
        });
        shared.ask.call((key.clone(), Asked::Stop, request));
    });
    let (key, target) = (row.key.clone(), row.import.clone());
    let stoppable = row.stoppable.clone();
    let act = use_callback(move |action: TransferAction| match (action, &target) {
        _ if held.is_some() && !freshness.allows(action) => {}
        (Action::ChooseMatch, Some(target)) => load.call(target.clone()),
        (Action::TryAgain | Action::MatchAgain, Some(_)) => import.call(ImportChoice::Auto),
        (Action::CurrentTags, Some(_)) => import.call(ImportChoice::AsIs),
        (Action::StopDownloads, _) => stop.call(stoppable.clone()),
        (Action::PickSource, _) if handlers.sources.is_some() => panel_open.set(true),
        _ => handlers.on_action.call((key.clone(), action)),
    });

    let is_loading = loading();
    let is_open = panel_open();
    // While its matches load or show, the button is about them.
    let main = match row.main {
        Some(_) if row.import.is_some() && (is_loading || is_open) => Some(Action::ChooseMatch),
        main => main,
    };
    let mut menu = row.menu.clone();
    menu.retain(|action| Some(*action) != main);
    let button = main.zip(row.main).map(|(action, own)| {
        let has_panel = match action {
            Action::ChooseMatch => true,
            Action::PickSource => handlers.sources.is_some(),
            _ => false,
        };
        let word = action_label(t, own);
        let (finding, importing) = (t.downloads_finding_matches(), t.downloads_importing());
        let (waits, open_word) = match own {
            _ if row.import.is_some() => {
                (vec![finding, importing], Some(t.downloads_hide_matches()))
            }
            Action::TryAgain | Action::PickSource => (vec![word], has_panel.then_some(word)),
            _ => (vec![], None),
        };
        rsx! {
            MainButton {
                word,
                waits,
                waiting: match row.import {
                    Some(_) if is_busy => Some(importing),
                    Some(_) if is_loading => Some(finding),
                    None if is_busy => Some(word),
                    _ => None,
                },
                open_word,
                gold: matches!(own, Action::ChooseMatch | Action::PickSource) && !is_open,
                wide,
                held: held.filter(|_| !(is_open && has_panel)),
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
    let refusal = (REFUSED.read().get(&row.key))
        .filter(|refusal| refusal.asked.is_offered(&row))
        .cloned();
    // Why an import was refused stands beside the buttons that asked for it.
    let choices = draft.choices().filter(|_| is_open && row.import.is_some());
    let (beside, below) = match refusal {
        Some(Refusal {
            asked: Asked::Import(_),
            reason,
        }) if choices.is_some() => (Some(reason), None),
        refusal => (None, refusal.map(|refusal| refusal.reason)),
    };
    let key = row.key.clone();
    let forget = use_callback(move |()| {
        if REFUSED.peek().contains_key(&key) {
            REFUSED.write().remove(&key);
        }
    });
    let has_songs = !row.songs.is_empty();
    let songs_open = has_songs && shared.open.read().contains(&row.key);
    let toggle_songs = {
        let (mut open, key) = (shared.open, row.key.clone());
        move |_| {
            let mut open = open.write();
            if !open.remove(&key) {
                open.insert(key.clone());
            }
        }
    };
    // How far it is came over the connection, whoever asked for it.
    let is_old = held.is_some() || freshness.is_reconnecting() || freshness == Freshness::Off;
    let is_moving = row.section == TransferSection::InProgress || !row.stoppable.is_empty();
    let note_tone = match is_moving && is_old {
        true => "text-beet-text-secondary",
        false => "text-beet-text-primary",
    };
    let is_stopping = |item: &String| STOPPING.read().contains(item);
    let stops_all = !row.stoppable.is_empty() && row.stoppable.iter().all(is_stopping);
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
            if has_songs || !row.artist.is_empty() || row.lossy.is_some() {
                span { class: "flex flex-wrap items-center gap-x-[8px] text-[13px] leading-[1.5] text-beet-text-secondary [overflow-wrap:anywhere]",
                    if has_songs || !row.artist.is_empty() {
                        span {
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
                    if let Some(meta) = row.lossy {
                        // No higher than the line it is on.
                        span { class: "h-[19.5px] leading-[14px] inline-flex items-center whitespace-nowrap", LossyChip { meta } }
                    }
                }
            }
            if !row.note.is_empty() {
                span { class: "block text-[13px] leading-[1.5] {note_tone} [overflow-wrap:anywhere]",
                    // A part that does not fit goes to the next line as a whole.
                    for (nth, part) in row.note.iter().enumerate() {
                        if nth > 0 {
                            " "
                        }
                        span { class: "inline-block",
                            "{part}"
                            if nth + 1 < row.note.len() {
                                " ·"
                            }
                        }
                    }
                }
            }
        }
    };
    // The end gives way before the text does. A button goes below both in a narrow list.
    let (line, lead_class) = match row.main {
        Some(_) => (
            "flex-wrap",
            "grow shrink basis-0 min-w-0 flex items-center gap-[12px] text-left",
        ),
        None => (
            "",
            "grow shrink basis-[200px] min-w-0 flex items-center gap-[12px] text-left",
        ),
    };
    // What is seen ends as far from the right edge of the card as it starts from the left one.
    let (margins, songs_margins) = match wide {
        true => ("px-[16px]", "-mx-[16px] px-[16px]"),
        false => ("px-[14px]", "-mx-[14px] px-[14px]"),
    };
    let (mut focused, stands) = (shared.focused, place(&row));
    rsx! {
        div {
            role: "group",
            aria_label: "{row.title}",
            "data-testid": "transfer-row",
            "data-focus-row": "",
            class: "py-[14px] {margins}",
            onfocusin: move |_| focused.set(Some(stands.clone())),
            onfocusout: move |_| focused.set(None),
            div { class: "flex items-center gap-x-[12px] {line}",
                if has_songs {
                    button {
                        r#type: "button",
                        class: "{lead_class} rounded-[8px] cursor-pointer",
                        aria_expanded: songs_open,
                        onclick: toggle_songs,
                        {lead}
                    }
                } else if row.opens_details {
                    button {
                        r#type: "button",
                        class: "{lead_class} rounded-[8px] cursor-pointer",
                        aria_haspopup: "dialog",
                        onclick: move |_| act.call(Action::Details),
                        {lead}
                    }
                } else {
                    div { class: lead_class, {lead} }
                }
                {button}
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
                            // A quarter that stands still would say 25 %.
                            if is_old {
                                Ring { percent: 0, class: "" }
                            } else {
                                Ring { percent: 25, class: "animate-spin motion-reduce:animate-none", arc: "stroke-beet-accent-text" }
                            }
                        }
                    },
                    RowEnd::InLibrary => rsx! { InLibrary {} },
                    RowEnd::Over(label) => rsx! {
                        span { class: "shrink-0 text-[13px] text-beet-text-secondary", "{label}" }
                    },
                }
                if !menu.is_empty() {
                    RowMenu { title: row.title.clone(), actions: menu, held, stopping: stops_all, on_action: act }
                }
            }
            div { class: if wide { "pl-[56px]" } else { "" },
                PickerNotice { text: below }
            }
            if let Some(choices) = choices {
                match handlers.matches {
                    Some(show) => show.call(MatchesShown { choices, busy: is_busy, refusal: beside, on_choose: import }),
                    None => rsx! {
                        PickerBody { draft, choices, busy: is_busy, refusal: beside, on_choose: import, on_change: forget }
                    },
                }
            } else if let Some(show) = handlers.sources.filter(|_| is_open) {
                {show.call(row.key.clone())}
            }
            if songs_open {
                ul { class: "mt-[14px] -mb-[14px] {songs_margins} py-[4px] border-t border-beet-border-subtle",
                    for song in row.songs.iter().cloned() {
                        Song {
                            key: "{song.item}",
                            stopping: is_stopping(&song.item),
                            song,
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
    word: &'static str,
    /// What it can say while it waits, and what it says now.
    waits: Vec<&'static str>,
    waiting: Option<&'static str>,
    /// What it says while what it opens is open.
    open_word: Option<&'static str>,
    gold: bool,
    wide: bool,
    /// Why it cannot be pressed now.
    held: Option<&'static str>,
    /// Whether what it opens inside the card is open.
    expanded: Option<bool>,
    onclick: EventHandler,
) -> Element {
    let variant = match gold {
        true => ButtonVariant::Gold,
        false => ButtonVariant::Secondary,
    };
    let busy = waiting.is_some();
    let held = held.filter(|_| !busy);
    let says_open = !busy && expanded == Some(true);
    let now = |word: &'static str, is_said: bool| if is_said { word } else { "" };
    const CELL: &str = "col-start-1 row-start-1 place-items-center";
    rsx! {
        button {
            r#type: "button",
            class: format!(
                "{} font-semibold {} {}",
                button_classes(variant, ButtonSize::Lg, ButtonShape::Pill),
                if wide { "shrink-0 min-w-[192px]" } else { "order-last basis-full mt-[14px]" },
                match held {
                    Some(_) => HELD_LOOK,
                    None if busy => "cursor-wait",
                    None => "",
                },
            ),
            title: held,
            aria_expanded: expanded,
            aria_busy: busy,
            // It keeps the keyboard focus while it waits.
            aria_disabled: busy || held.is_some(),
            onclick: move |_| {
                if !busy && held.is_none() {
                    onclick.call(());
                }
            },
            // Everything it can say lies in one cell, so its size never changes.
            span { class: "grid",
                ChangingWords { words: vec![word.to_string()], showing: now(word, !busy && !says_open), align: CELL }
                for wait in waits {
                    ChangingWords { words: vec![], working: wait, showing: now(wait, waiting == Some(wait)), align: CELL }
                }
                if let Some(word) = open_word {
                    span {
                        class: "col-start-1 row-start-1 flex items-center justify-center gap-[8px]",
                        class: if !says_open { "invisible" },
                        aria_hidden: (!says_open).then_some("true"),
                        "{word}"
                        IconChevronUp { size: 16 }
                    }
                }
            }
        }
    }
}

/// 36 px across, with this much of it drawn.
#[component]
fn Ring(percent: u8, class: &'static str, #[props(default)] arc: &'static str) -> Element {
    rsx! {
        svg {
            width: "36",
            height: "36",
            view_box: "0 0 36 36",
            fill: "none",
            stroke_width: "2.5",
            "aria-hidden": "true",
            class,
            circle { class: "stroke-beet-surface-highest", cx: "18", cy: "18", r: "16.75" }
            if percent > 0 {
                circle {
                    class: "{arc} transition-[stroke-dasharray] duration-300 motion-reduce:transition-none",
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
    let held = use_held();
    let arc = match held {
        Some(_) => "stroke-beet-text-tertiary",
        None => "stroke-beet-leaf-solid",
    };
    rsx! {
        button {
            r#type: "button",
            class: "relative -mx-[4px] w-[44px] h-[44px] shrink-0 rounded-full inline-flex items-center justify-center text-beet-text-secondary not-aria-disabled:hover:text-beet-crimson-text transition-colors cursor-pointer",
            class: if held.is_some() { "aria-disabled:cursor-default" } else { "aria-disabled:cursor-wait" },
            title: held.map_or_else(|| label.clone(), str::to_string),
            aria_label: "{label}",
            aria_disabled: busy || held.is_some(),
            onclick: move |_| {
                if !busy && held.is_none() {
                    onclick.call(());
                }
            },
            Ring { percent, class: "absolute -rotate-90", arc }
            IconX { size: 14, class: if held.is_some() { "opacity-50" } else { "" } }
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
            span { class: "grow shrink basis-[128px] min-w-0 text-[14px] leading-snug text-beet-text-primary [overflow-wrap:anywhere]",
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
    /// Why what changes something cannot be picked now.
    held: Option<&'static str>,
    /// The server was asked to stop all it can already.
    stopping: bool,
    on_action: Callback<TransferAction>,
) -> Element {
    let t = use_i18n();
    let freshness = use_freshness();
    let held = |action| held.filter(|_| !freshness.allows(action));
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
        // It ends on the margin of the card, and so does its menu.
        div { class: "relative shrink-0 -ml-[12px]",
            button {
                r#type: "button",
                aria_haspopup: "menu",
                aria_expanded: open(),
                aria_label: "{name}",
                title: "{name}",
                // The dots, not their target, end where the text of other rows does. The target ends
                // with the card, so the dots sit 1 px off its middle.
                class: "group/dots -mr-[14px] w-[44px] h-[44px] pl-[2px] rounded-full inline-flex items-center justify-center text-beet-text-secondary hover:text-beet-text-primary aria-expanded:text-beet-text-primary transition-colors cursor-pointer",
                onmounted: move |e| trigger.set(Some(MenuTriggerRef(e.data()))),
                onclick: move |_| open.toggle(),
                span { class: "w-[32px] h-[32px] rounded-full inline-flex items-center justify-center group-hover/dots:bg-beet-surface-high group-aria-expanded/dots:bg-beet-surface-highest transition-colors",
                    IconMoreHorizontal { size: 18 }
                }
            }
            if open() {
                StudioMenu {
                    aria_label: name.clone(),
                    trigger_el: trigger(),
                    on_close: move |_| open.set(false),
                    for action in others.iter().copied() {
                        MenuItem {
                            key: "{action:?}",
                            action,
                            disabled: stopping && action == TransferAction::StopDownloads,
                            held: held(action),
                            on_pick,
                        }
                    }
                    if has_discard {
                        if !others.is_empty() {
                            div { role: "separator", class: "my-[6px] border-t border-beet-border-default" }
                        }
                        MenuItem { action: TransferAction::Discard, held: held(TransferAction::Discard), on_pick }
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
    /// Why it cannot be picked now.
    held: Option<&'static str>,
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
            // A menu of 288 px, or as wide as a menu gets.
            class: "w-full min-w-[min(274px,calc(18rem-14px))] min-h-[44px] flex items-start gap-[12px] p-[10px] rounded-[8px] text-left hover:bg-beet-surface-highest focus:bg-beet-surface-highest transition-colors cursor-pointer disabled:opacity-50 disabled:cursor-wait",
            class: if held.is_some() { "{HELD_LOOK}" },
            aria_disabled: held.is_some(),
            title: held,
            onclick: move |_| {
                if held.is_none() {
                    on_pick.call(action);
                }
            },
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
    use super::super::rows::{acquire_row, transfer_row, AcquireStage, AcquireTransferRow};
    use super::super::status::testing::{becomes, use_list_that_is};
    use super::super::status::use_outdated_page_provider;
    use super::*;
    use dioxus::core::{ElementId, Mutation};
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
        /// Whether the list is there, and whether its drawer is open.
        static PAGE: RefCell<Option<[Signal<bool>; 2]>> = const { RefCell::new(None) };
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

    fn shown_rows() -> Signal<Vec<DownloadProgress>> {
        ROWS.with(|rows| rows.borrow().unwrap())
    }

    /// The downloads change while the list is shown.
    fn change(dom: &mut VirtualDom, rows: Vec<DownloadProgress>) {
        dom.in_scope(ScopeId::ROOT, || shown_rows().set(rows));
        crate::settle_and_find(dom, "click");
    }

    /// Whether the import of `item` is on its way, as the client keeps it with the download.
    fn sends(item: &str, sent: bool) {
        for row in shown_rows().write().iter_mut() {
            if row.item == item {
                row.import_sent = sent;
            }
        }
    }

    /// The list of these downloads, whose handlers write down what they are asked.
    fn list(rows: Vec<DownloadProgress>) -> VirtualDom {
        asked();
        ANSWERS.set(0);
        VirtualDom::new_with_props(
            |rows: Vec<DownloadProgress>| {
                use_list_that_is(Freshness::Live);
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
                        sends(&item, true);
                        Box::pin(async move {
                            let reason = refused(item.clone()).await;
                            sends(&item, false);
                            Err(reason)
                        })
                            as Pin<Box<dyn Future<Output = Result<(), String>>>>
                    }),
                    matches: None,
                    sources: None,
                };
                let shown = use_signal(|| rows);
                let page = [use_signal(|| true), use_signal(|| true)];
                use_hook(|| {
                    ROWS.set(Some(shown));
                    PAGE.set(Some(page));
                });
                let [is_there, is_shown] = page;
                // They count their seconds with tokio.
                let notices = tokio::runtime::Handle::try_current().map(|_| crate::use_notices());
                let rows: Vec<ListRow> = (transfer_cards(&*shown.read()).iter())
                    .map(|card| transfer_row(Translator(Locale::En), card, use_freshness()))
                    .collect();
                rsx! {
                    if is_there() {
                        TransferList {
                            rows,
                            handlers,
                            on_clear: |_| ask("clear".into()),
                            is_shown,
                            empty: rsx! { "Nothing here" },
                        }
                    }
                    if let Ok(notices) = notices {
                        crate::FloatingNotice { notices }
                    }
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

    /// Whether the button says `word`, or only has the room for it.
    fn says(page: &str, word: &str) -> bool {
        (page.match_indices(word)).any(|(at, _)| {
            let cell = page[..at].rfind("col-start-1 row-start-1").unwrap();
            !page[cell..at].contains("invisible")
        })
    }

    /// What can be clicked in a list of one row that waits: its button, its dots, then the row.
    fn waiting(rows: Vec<DownloadProgress>) -> (VirtualDom, Vec<ElementId>) {
        let mut dom = list(rows);
        let mut clicks = crate::listeners(&mut dom, "click");
        // Elements that depend on state are built from the last one on.
        clicks.swap(0, 1);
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
        assert!(says(&page, "Finding matches…"), "{page}");
        crate::click(&mut dom, button);
        assert_eq!(asked(), ["matches Unsure.flac"]);

        let found = MatchChoices {
            kind: MatchKind::Track,
            candidates: vec![],
            missing_tags: false,
        };
        let (mut dom, button) = choose(Some(Ok(found)));
        let page = html(&dom);
        assert!(says(&page, "Hide matches"), "{page}");
        assert!(!says(&page, "Choose match"), "{page}");
        crate::click(&mut dom, button);
        let page = html(&dom);
        assert!(says(&page, "Choose match"), "{page}");
        assert!(!says(&page, "Hide matches"), "{page}");
    }

    #[test]
    fn the_button_has_the_room_of_every_word_it_can_say() {
        let failed = |item| song(item, State::Failed("offline".into()));
        let unsure = kept(song("Unsure.flac", State::ImportSkipped));
        for (row, now, is_kept) in [
            (unsure, "Choose match", true),
            (kept(failed("Unread.flac")), "Try again", true),
            (failed("Gone.flac"), "Remove from list", false),
        ] {
            let (dom, _) = waiting(vec![row]);
            let page = html(&dom);
            assert!(says(&page, now), "{now} in {page}");
            for word in ["Finding matches…", "Importing…", "Hide matches"] {
                let has_room = page.contains(word);
                assert_eq!(has_room, is_kept, "{word} in {page}");
                assert!(!says(&page, word), "{word} in {page}");
            }
        }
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

    /// A kept song whose import was asked for from the menu.
    fn import_as_is(dom: &mut VirtualDom, clicks: &[ElementId]) {
        let items = crate::click_and_find(dom, clicks[1], "click");
        crate::click(dom, items[3]);
        assert_eq!(asked(), ["import Unsure.flac AsIs"]);
    }

    #[test]
    fn a_reason_is_gone_once_the_download_moved_on() {
        let waits = || vec![kept(song("Unsure.flac", State::ImportSkipped))];
        let (mut dom, clicks) = waiting(waits());
        import_as_is(&mut dom, &clicks);
        assert!(says(&html(&dom), "Importing…"), "{}", html(&dom));
        answer(&mut dom);
        let page = html(&dom);
        let reason = after(&page, ">Choose match<");
        assert!(reason.contains("The files are gone."), "{page}");

        change(&mut dom, vec![song("Unsure.flac", State::Importing)]);
        assert!(!html(&dom).contains("The files are gone."));
        change(&mut dom, waits());
        let page = html(&dom);
        assert!(page.contains(">Choose match<"), "{page}");
        assert!(!page.contains("The files are gone."), "{page}");
    }

    #[tokio::test]
    async fn a_reason_that_comes_after_its_list_was_left_is_a_notice() {
        for left in [None, Some(0), Some(1)] {
            let (mut dom, clicks) = waiting(vec![kept(song("Unsure.flac", State::ImportSkipped))]);
            import_as_is(&mut dom, &clicks);
            if let Some(nth) = left {
                let mut page = PAGE.with(|page| page.borrow().unwrap())[nth];
                dom.in_scope(ScopeId::ROOT, || page.set(false));
                crate::settle_and_find(&mut dom, "click");
            }
            answer(&mut dom);
            let page = html(&dom);
            let told = page.contains("beet-notice-label\">The files are gone.<");
            assert_eq!(told, left.is_some(), "{left:?} {page}");
        }
    }

    #[test]
    fn why_an_import_was_refused_stands_under_the_buttons_that_asked() {
        let found = MatchChoices {
            kind: MatchKind::Album,
            candidates: vec![],
            missing_tags: false,
        };
        CHOICES.with(|choices| *choices.borrow_mut() = Some(Ok(found)));
        let (mut dom, clicks) = waiting(vec![kept(song("Unsure.flac", State::ImportSkipped))]);
        let picker = crate::click_and_find(&mut dom, clicks[0], "click");
        asked();
        for button in picker {
            crate::click(&mut dom, button);
        }
        assert_eq!(asked(), ["import Unsure.flac AsSingletons"]);
        answer(&mut dom);
        let page = html(&dom);
        assert_eq!(page.matches("The files are gone.").count(), 1, "{page}");
        let reason = after(&page, "Import tracks separately");
        assert!(reason.contains("The files are gone."), "{page}");
    }

    #[test]
    fn a_lossy_service_is_named_on_the_line_of_the_artist() {
        let mut dom = list(vec![
            DownloadProgress {
                backend: Some("ytdlp".into()),
                ..track("Night Garden/01 Cold Frame.flac", State::InProgress)
            },
            track("Night Garden/02 Moth Lantern.flac", State::Queued),
            DownloadProgress {
                backend: Some("slskd".into()),
                ..song("Moving.flac", State::Queued)
            },
        ]);
        dom.rebuild_in_place();
        let page = html(&dom);
        let row = texts(after(&page, ">Night Garden<"));
        let line = ["Hollow Pines ·", "2 tracks", "LOSSY · YOUTUBE MUSIC"];
        assert_eq!(row[..3], line, "{page}");
        assert_eq!(page.matches("LOSSY").count(), 1, "{page}");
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
            page.contains(">The download did not finish ·</span> <span class=\"inline-block\">2 still downloading<"),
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
        let edits = dom.rebuild_to_vec().edits;
        let listens_for = |wanted: &str| -> Vec<ElementId> {
            (edits.iter())
                .filter_map(|edit| match edit {
                    Mutation::NewEventListener { name, id } if name == wanted => Some(*id),
                    _ => None,
                })
                .collect()
        };
        let observed = listens_for("resize")[0];
        // The dots after it are built first.
        let button = listens_for("click")[1];
        // Nothing moves before the eyes of the listener once the width is known.
        let is_seen =
            |page: &str| !crate::opening_tag(page, "data-focus-list").contains("invisible");
        assert!(!is_seen(&html(&dom)));
        for (width, beside) in [
            (WIDE_LIST_PX, true),
            (WIDE_LIST_PX - 1.0, false),
            (WIDE_LIST_PX, true),
        ] {
            crate::resize(&mut dom, observed, width);
            let page = html(&dom);
            assert!(is_seen(&page), "{page}");
            assert_eq!(page.contains("min-w-[192px]"), beside, "{page}");
            assert_eq!(page.contains("order-last basis-full"), !beside, "{page}");
        }
        // It is the same button all along, so it keeps the keyboard focus.
        crate::click(&mut dom, button);
        assert_eq!(asked(), ["matches Unsure.flac"]);
    }

    #[test]
    fn an_empty_list_keeps_the_element_that_takes_the_focus() {
        let mut dom = list(vec![song("Listed.flac", State::Imported)]);
        dom.rebuild_in_place();
        change(&mut dom, vec![]);
        let page = html(&dom);
        assert!(
            crate::opening_tag(&page, "data-focus-list").contains("tabindex"),
            "{page}"
        );
        assert!(page.contains("Nothing here"), "{page}");
        change(&mut dom, vec![song("Listed.flac", State::Imported)]);
        assert!(!html(&dom).contains("Nothing here"));
    }

    /// Every kind of row, with an album whose songs are open.
    fn every_row() -> Vec<DownloadProgress> {
        vec![
            DownloadProgress {
                percent: 41.0,
                ..track("01 Moving.flac", State::InProgress)
            },
            track("02 Waits its turn.flac", State::Queued),
            song("Adding.flac", State::Importing),
            kept(song("Unsure.flac", State::ImportSkipped)),
            song("Broken.flac", State::Failed("timed out".into())),
            song("Listed.flac", State::Imported),
        ]
    }

    /// Presses everything on the page, then everything in the menu or panel that opens.
    fn asked_by_every_press(freshness: Freshness) -> Vec<String> {
        let is_open = |dom: &VirtualDom| html(dom).contains("Waits its turn");
        let open_with = |nth: usize| {
            let mut dom = list(every_row());
            let mut clicks = crate::listeners(&mut dom, "click");
            let songs = crate::click_and_find(&mut dom, clicks[nth], "click");
            clicks.extend(songs);
            (dom, clicks)
        };
        let album = (0..).find(|nth| is_open(&open_with(*nth).0)).unwrap();
        let page = || {
            let (mut dom, clicks) = open_with(album);
            becomes(&mut dom, freshness);
            asked();
            (dom, clicks)
        };
        let mut said = Vec::new();
        for nth in 0..page().1.len() {
            let (mut dom, clicks) = page();
            let opened = crate::click_and_find(&mut dom, clicks[nth], "click");
            said.extend(asked());
            for then in 0..opened.len() {
                let (mut dom, clicks) = page();
                let opened = crate::click_and_find(&mut dom, clicks[nth], "click");
                crate::click(&mut dom, opened[then]);
                said.extend(asked());
            }
        }
        said.sort();
        said.dedup();
        said
    }

    #[test]
    fn nothing_on_an_old_list_asks_for_a_change() {
        let live = asked_by_every_press(Freshness::Live);
        for wanted in [
            "clear",
            "matches",
            "import",
            "stop",
            "Discard",
            "RemoveFromList",
        ] {
            assert!(live.iter().any(|what| what.starts_with(wanted)), "{live:?}");
        }
        let old = asked_by_every_press(Freshness::Stale);
        assert!(!old.is_empty());
        for what in &old {
            assert!(what.starts_with("Details "), "{old:?}");
        }
    }

    /// The list with nothing but a song that was asked for here.
    #[component]
    fn ListOfOwn(stage: AcquireStage) -> Element {
        let own = AcquireTransferRow {
            key: "own".into(),
            title: "Roygbiv".into(),
            artist: "Boards of Canada".into(),
            stage,
            service: None,
            job_id: None,
        };
        let handlers = ListHandlers {
            on_action: use_callback(|(key, action): (String, TransferAction)| {
                ask(format!("{action:?} {key}"));
            }),
            stop: None,
            load_choices: use_callback(|_| {
                Box::pin(async { Err(String::new()) })
                    as Pin<Box<dyn Future<Output = Result<MatchChoices, String>>>>
            }),
            import: use_callback(|_| {
                Box::pin(async { Ok(()) }) as Pin<Box<dyn Future<Output = Result<(), String>>>>
            }),
            matches: None,
            sources: None,
        };
        let rows = vec![acquire_row(Translator(Locale::En), &own)];
        rsx! { TransferList { rows, handlers, on_clear: |_| {} } }
    }

    #[test]
    fn a_song_asked_for_here_turns_only_while_news_of_it_can_come() {
        let page = |freshness, is_outdated| {
            let mut dom = VirtualDom::new_with_props(
                |(freshness, is_outdated): (Freshness, bool)| {
                    use_list_that_is(freshness);
                    let is_outdated = use_signal(|| is_outdated);
                    use_outdated_page_provider(is_outdated.into());
                    rsx! { ListOfOwn { stage: AcquireStage::Downloading } }
                },
                (freshness, is_outdated),
            );
            dom.rebuild_in_place();
            html(&dom)
        };
        for (freshness, is_outdated, turns) in [
            (Freshness::Asking, false, true),
            (Freshness::Live, false, true),
            (Freshness::Stale, false, false),
            (Freshness::Live, true, false),
            (Freshness::Stale, true, false),
        ] {
            let html = page(freshness, is_outdated);
            let of = format!("{freshness:?} {is_outdated}: {html}");
            assert_eq!(html.contains("animate-spin"), turns, "{of}");
            assert!(html.contains("Downloading"), "{of}");
            assert!(!html.contains("aria-disabled=true"), "{of}");
        }
    }

    #[test]
    fn a_row_that_answers_a_request_made_here_is_never_old() {
        let page = |freshness| {
            let mut dom = VirtualDom::new_with_props(
                |freshness: Freshness| {
                    use_list_that_is(freshness);
                    let failed = AcquireStage::Failed {
                        reason: "No source has this song".into(),
                        told: None,
                        can_pick_source: false,
                    };
                    rsx! { ListOfOwn { stage: failed } }
                },
                freshness,
            );
            let clicks = crate::listeners(&mut dom, "click");
            (dom, clicks)
        };
        let said = |freshness| {
            let (dom, clicks) = page(freshness);
            assert!(!html(&dom).contains("aria-disabled=true"), "{}", html(&dom));
            let press = |nth: usize| {
                let (mut dom, clicks) = page(freshness);
                asked();
                let opened = crate::click_and_find(&mut dom, clicks[nth], "click");
                (dom, opened)
            };
            let mut said = Vec::new();
            for nth in 0..clicks.len() {
                let (_, opened) = press(nth);
                said.extend(asked());
                for then in 0..opened.len() {
                    let (mut dom, opened) = press(nth);
                    crate::click(&mut dom, opened[then]);
                    said.extend(asked());
                }
            }
            said.sort();
            said.dedup();
            said
        };
        let live = said(Freshness::Live);
        for wanted in ["RemoveFromList play:own", "TryAgain play:own"] {
            assert!(live.iter().any(|what| what == wanted), "{live:?}");
        }
        for freshness in [Freshness::Asking, Freshness::Unanswered, Freshness::Stale] {
            assert_eq!(said(freshness), live, "{freshness:?}");
        }
    }

    #[tokio::test]
    async fn rows_in_place_of_a_message_take_no_press_meant_for_that() {
        let takes_none = |dom: &VirtualDom| {
            let html = html(dom);
            crate::opening_tag(&html, "outline-none").contains("pointer-events-none")
        };
        let mut dom = list(every_row());
        dom.rebuild_in_place();
        assert!(!takes_none(&dom), "nothing stood there before");
        change(&mut dom, vec![]);
        assert!(!takes_none(&dom), "the message has a button");
        change(&mut dom, every_row());
        assert!(takes_none(&dom));
        while takes_none(&dom) {
            dom.wait_for_work().await;
            dom.render_immediate_to_vec();
        }
        change(&mut dom, every_row().split_off(1));
        assert!(!takes_none(&dom));
    }

    #[test]
    fn an_old_list_keeps_its_rows_and_stands_still() {
        let mut dom = list(every_row());
        dom.rebuild_in_place();
        let live = html(&dom);
        becomes(&mut dom, Freshness::Stale);
        let old = html(&dom);
        let titles = |page: &str| page.matches("data-testid=\"transfer-row\"").count();
        assert_eq!(titles(&old), titles(&live));
        assert!(texts(&live).contains(&"Downloading 21%"), "{live}");
        assert!(texts(&old).contains(&"Last update · 21%"), "{old}");
        // The text of a row that does not move stays as strong as it was.
        for still in ["Adding to library", "Last update · 21%"] {
            let at = old.find(still).unwrap();
            let line = old[..at].rfind("block text-[13px]").unwrap();
            assert!(old[line..at].contains("text-beet-text-secondary"), "{old}");
        }
        for (moving, is_live) in [(&live, true), (&old, false)] {
            assert_eq!(moving.contains("animate-spin"), is_live, "{moving}");
            assert_eq!(
                moving.contains("stroke-beet-leaf-solid"),
                is_live,
                "{moving}"
            );
            assert_eq!(
                moving.contains("title=\"Reconnecting…\""),
                !is_live,
                "{moving}"
            );
        }
        // Held back, a button is still there for the keyboard.
        assert_eq!(old.matches(" disabled=true").count(), 0, "{old}");
        assert!(old.contains("aria-disabled=true"), "{old}");

        becomes(&mut dom, Freshness::Live);
        assert_eq!(html(&dom), live);
    }

    #[test]
    fn an_open_picker_keeps_what_was_entered_and_imports_nothing_from_an_old_list() {
        let (mut dom, button) = choose(Some(Ok(MatchChoices {
            kind: MatchKind::Track,
            candidates: vec![],
            missing_tags: false,
        })));
        assert!(says(&html(&dom), "Hide matches"));
        becomes(&mut dom, Freshness::Stale);
        let page = html(&dom);
        assert!(says(&page, "Hide matches"), "{page}");
        let import = crate::opening_tag(&page, "bg-beet-leaf-solid border-transparent");
        assert!(import.contains("title=\"Reconnecting…\""), "{import}");
        // What only hides something still works, and what would load it again does not.
        crate::click(&mut dom, button);
        assert!(says(&html(&dom), "Choose match"));
        asked();
        crate::click(&mut dom, button);
        assert_eq!(asked(), Vec::<String>::new());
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
