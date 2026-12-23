//! The Transfers list of every client that renders with Dioxus: what needs its listener, then
//! what is moving, then what is over.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use dioxus::core::spawn_forever;
use dioxus::prelude::*;
use shared::download::ImportChoice;
use shared::matching::ImportWay;
use shared::transfers::{SongStatus, TransferAction, TransferSection};
use soulbeet_i18n::{use_i18n, Translator};

use super::focus;
use super::picker::{
    edit_draft, forget_drafts, peek_draft, picker_shapes, ChoicesLoader, FactLine, PickerBody,
    PickerNotice, Reason, Reload, Shape,
};
use super::rows::{ImportTarget, ListRow, RowEnd, SongRow};
use crate::{
    button_classes, restore_focus_to_trigger, use_press_place, ButtonShape, ButtonSize,
    ButtonVariant, ChangingWords, IconAlertCircle, IconAlertTriangle, IconCheck, IconChevronDown,
    IconChevronUp, IconDisc3, IconFolderInput, IconInfo, IconListMusic, IconMoreHorizontal,
    IconMusic, IconRefreshCw, IconSlidersHorizontal, IconTrash2, IconX, LossyChip, MenuTriggerRef,
    Notices, StudioMenu,
};

/// From this width on, the main button of a row fits beside its text.
const WIDE_LIST_PX: f64 = 560.0;

/// Why the server refused what a row asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefusedRequest {
    pub reason: String,
    /// The choice was for an import that is over. By now another one is kept for the download.
    pub is_for_another: bool,
}

impl From<String> for RefusedRequest {
    fn from(reason: String) -> Self {
        Self {
            reason,
            is_for_another: false,
        }
    }
}

/// Imports the row's item again the way the choice says. Resolves to Ok once the server accepted
/// it, or to why it did not.
pub type ImportHandler = Callback<(String, ImportChoice), Request>;

/// Stops the downloads of these items. Resolves to why the server refused, if it did.
pub type StopHandler = Callback<Vec<String>, Pin<Box<dyn Future<Output = Result<(), String>>>>>;

/// What a list asks its client to do.
#[derive(Clone, Copy, PartialEq)]
pub struct ListHandlers {
    /// Every action on the row with this key that is no import of its kept download.
    pub on_action: Callback<(String, TransferAction)>,
    /// The same for this item, a song of an album.
    pub on_song: Callback<(String, TransferAction)>,
    /// None where nothing on the list can be stopped.
    pub stop: Option<StopHandler>,
    pub load_choices: ChoicesLoader,
    pub import: ImportHandler,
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
        TransferAction::CheckLibrary => t.downloads_check_library(),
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
        TransferAction::TryAgain | TransferAction::MatchAgain | TransferAction::CheckLibrary => {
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
        TransferSection::NeedsAttention => t.activity_badge_attention(),
        TransferSection::Failed => t.downloads_state_failed(),
        TransferSection::InProgress => t.downloads_state_in_progress(),
        TransferSection::Completed => t.downloads_state_completed(),
    }
}

fn section_id(section: TransferSection) -> &'static str {
    match section {
        TransferSection::NeedsSource => "needs-source",
        TransferSection::NeedsMatch => "needs-match",
        TransferSection::NeedsAttention => "needs-attention",
        TransferSection::Failed => "failed",
        TransferSection::InProgress => "in-progress",
        TransferSection::Completed => "completed",
    }
}

/// The items the server was asked to stop, in every list: the drawer and Activity show the same
/// downloads, and a row is built anew in another section.
static STOPPING: GlobalSignal<HashSet<String>> = Signal::global(HashSet::new);
/// What the server refused, by the key of the row. Each kind has a place of its own on the row,
/// so one reason never takes that of another.
static REFUSED: GlobalSignal<HashMap<(String, Asked), String>> = Signal::global(HashMap::new);
/// The list that asked last. The drawer can lie over Activity with the same row, and only one of
/// them has it read out.
static ASKED_BY: GlobalSignal<HashMap<(String, Asked), u64>> = Signal::global(HashMap::new);

/// Goes up when the account or the server is another one.
pub(super) static ACCOUNT: GlobalSignal<u64> = Signal::global(|| 0);

/// Whose downloads something was asked about.
#[derive(Clone, Copy, PartialEq)]
pub struct TransferAccount(u64);

impl TransferAccount {
    pub fn now() -> Self {
        Self(*ACCOUNT.peek())
    }

    /// Whether an answer still finds the one who asked.
    pub fn is_current(self) -> bool {
        self == Self::now()
    }
}

/// Forgets what was chosen, typed or refused and what is being stopped, once the account or the
/// server is another one. What was asked before gets no answer any more.
pub fn forget_transfers() {
    *ACCOUNT.write() += 1;
    STOPPING.write().clear();
    REFUSED.write().clear();
    ASKED_BY.write().clear();
    forget_drafts(|_, _| true);
}

/// What the server is asked for, with the kept download it is about.
#[derive(Clone, PartialEq, Eq, Hash)]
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

fn forget(place: &(String, Asked)) {
    if REFUSED.peek().contains_key(place) {
        REFUSED.write().remove(place);
    }
}

/// Where a row stands. In another place it is built anew.
type Place = (String, TransferSection, bool, Option<String>);

fn place(row: &ListRow) -> Place {
    let import = row.import.as_ref().map(|import| import.item.clone());
    (row.key.clone(), row.section, row.main.is_some(), import)
}

/// Every list and every load of matches has a number of its own.
static NUMBERS: AtomicU64 = AtomicU64::new(0);

fn new_number() -> u64 {
    NUMBERS.fetch_add(1, Ordering::Relaxed)
}

/// What the rows of one list share. A row in another place is built anew and goes on with it.
#[derive(Clone, Copy, PartialEq)]
struct Shared {
    list: u64,
    /// The rows whose songs are shown, by key.
    open: Signal<HashSet<String>>,
    /// Whose matches, or sources, are shown inside their card.
    panels: Signal<HashSet<String>>,
    /// Whose matches load, with the number of the load whose answer counts.
    loading: Signal<HashMap<String, u64>>,
    /// The kept imports whose matches were found once.
    drafted: Memo<HashMap<String, Shape>>,
    /// The downloads another import is kept for than the one that was chosen for. Its matches are
    /// still to be loaded.
    changed: Signal<HashSet<String>>,
    /// The row with the keyboard focus.
    focused: CopyValue<Option<Place>>,
    /// Asks something of the server for the row with this key.
    ask: Callback<(String, Asked, Request)>,
}

/// Resolves to why the server refused, if it did.
type Request = Pin<Box<dyn Future<Output = Result<(), RefusedRequest>>>>;

/// `is_shown` is None for a list that is in sight as long as it is there.
fn use_shared(is_shown: Option<Signal<bool>>) -> Shared {
    let list = use_hook(new_number);
    let open = use_signal(HashSet::<String>::new);
    let mut panels = use_signal(HashSet::<String>::new);
    let mut changed = use_signal(HashSet::<String>::new);
    let notices = try_use_context::<Notices>();
    let ask = use_callback(move |(key, asked, request): (String, Asked, Request)| {
        let place = (key, asked);
        ASKED_BY.write().insert(place.clone(), list);
        let account = TransferAccount::now();
        // Its listener hears the answer also after leaving the list.
        spawn_forever(async move {
            let answer = request.await;
            if !account.is_current() {
                return;
            }
            let RefusedRequest {
                reason,
                is_for_another,
            } = match (answer, &place.1) {
                (Err(refused), _) => refused,
                (Ok(()), Asked::Import(item)) => {
                    if peek_draft(item, |_| ()).is_some() {
                        edit_draft(item, |draft| draft.is_sent = true);
                    }
                    return;
                }
                (Ok(()), _) => return,
            };
            if let (true, Asked::Import(item)) = (is_for_another, &place.1) {
                forget_drafts(|kept, _| kept == item);
                if let (Ok(mut panels), Ok(mut changed)) = (panels.try_write(), changed.try_write())
                {
                    panels.remove(item);
                    changed.insert(item.clone());
                }
            }
            let in_sight = open.try_peek().is_ok()
                && is_shown.is_none_or(|shown| shown.try_peek().is_ok_and(|shown| *shown));
            if let Some(notices) = notices.filter(|_| !in_sight) {
                notices.show(reason.clone());
            }
            REFUSED.write().insert(place, reason);
        });
    });
    Shared {
        list,
        open,
        panels,
        loading: use_signal(HashMap::new),
        drafted: use_memo(picker_shapes),
        changed,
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
    let asked = handlers.on_song;
    let on_song = use_callback(move |(item, action): (String, TransferAction)| {
        asked.call((item, action));
        if action == TransferAction::RemoveFromList {
            focus(list.peek().clone());
        }
    });
    let handlers = ListHandlers {
        on_action,
        on_song,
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
    // A download that starts over starts without the reasons and the picks of the last one. One
    // that is only not on the list, as while the connection is gone, keeps them.
    let Shared {
        mut panels,
        loading,
        drafted,
        ..
    } = shared;
    use_effect(use_reactive((&rows,), move |(rows,)| {
        let (drafted, loading) = (drafted.read(), loading.read());
        let is_over = |(key, asked): &(String, Asked)| {
            (rows.iter()).any(|row| row.key == *key && !asked.is_offered(row))
        };
        if REFUSED.peek().keys().any(is_over) {
            REFUSED.write().retain(|place, _| !is_over(place));
        }
        if ASKED_BY.peek().keys().any(is_over) {
            ASKED_BY.write().retain(|place, _| !is_over(place));
        }
        let has_answered = |item: &str| rows.iter().any(|row| row.has_answered(item));
        // Another list can have dropped what was chosen.
        let has_no_matches =
            |item: &String| !drafted.contains_key(item) && !loading.contains_key(item);
        // A row that shows its sources has nothing to import.
        let is_over = |item: &String| {
            (rows.iter()).any(|row| match &row.import {
                Some(kept) if kept.item == *item => has_no_matches(item),
                _ => row.main != Some(TransferAction::PickSource) && row.has_moved_on(item),
            })
        };
        if panels.peek().iter().any(is_over) {
            panels.write().retain(|item| !is_over(item));
        }
        forget_drafts(|item, draft| {
            draft.is_sent && has_answered(item) || rows.iter().any(|row| row.needs_no_import(item))
        });
    }));
    let mut rows = rows;
    rows.sort_by_key(|row| row.section);
    let above = pickers_above(&rows, &panels.read(), &drafted.read());
    let sections: Vec<Vec<ListRow>> = (rows.chunk_by(|a, b| a.section == b.section))
        .map(<[ListRow]>::to_vec)
        .collect();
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
                    above: above.clone(),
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

/// The open pickers above each row, by its key. When one of them changes its height, the row stands
/// somewhere else.
fn pickers_above(
    rows: &[ListRow],
    open: &HashSet<String>,
    shapes: &HashMap<String, Shape>,
) -> HashMap<String, Vec<Shape>> {
    let mut above = Vec::new();
    (rows.iter())
        .map(|row| {
            let stands_under = above.clone();
            let own = (row.import.as_ref()).filter(|kept| open.contains(&kept.item));
            above.extend(own.and_then(|kept| shapes.get(&kept.item)).cloned());
            (row.key.clone(), stands_under)
        })
        .collect()
}

/// Never without rows.
#[component]
fn Section(
    rows: Vec<ListRow>,
    above: HashMap<String, Vec<Shape>>,
    wide: bool,
    nested: bool,
    handlers: ListHandlers,
    shared: Shared,
    on_clear: EventHandler,
    clearing: bool,
) -> Element {
    let t = use_i18n();
    let section = rows[0].section;
    let title = section_title(t, section);
    let hint = match section {
        TransferSection::NeedsSource => Some(t.downloads_needs_source_hint()),
        TransferSection::NeedsMatch => Some(t.downloads_needs_match_hint()),
        TransferSection::Completed => Some(t.downloads_clear_history_hint()),
        TransferSection::NeedsAttention | TransferSection::Failed | TransferSection::InProgress => {
            None
        }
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
                            TransferSection::NeedsSource
                            | TransferSection::NeedsMatch
                            | TransferSection::NeedsAttention => rsx! {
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
            for (key, card) in cards {
                div {
                    key: "{key}",
                    class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle divide-y divide-beet-border-subtle",
                    for row in card {
                        // Another kept song of an album starts over.
                        Row {
                            key: "{row.key} {row.import.as_ref().map(|import| import.item.as_str()).unwrap_or_default()}",
                            above: above.get(&row.key).cloned().unwrap_or_default(),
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
fn Row(
    row: ListRow,
    above: Vec<Shape>,
    wide: bool,
    handlers: ListHandlers,
    shared: Shared,
) -> Element {
    use TransferAction as Action;
    let t = use_i18n();
    let is_busy = row.busy;
    // The matches of a kept song belong to the song, so they stay open while its row moves.
    let panel = match &row.import {
        Some(target) => target.item.clone(),
        None => row.key.clone(),
    };
    let (mut panels, mut loading) = (shared.panels, shared.loading);
    let has_content = row.import.is_none() || shared.drafted.read().contains_key(&panel);
    let is_open = has_content && panels.read().contains(&panel);
    let is_loading = loading.read().contains_key(&panel);
    // Only a picker that was opened here takes the keyboard focus.
    let mut opened_here = use_signal(|| false);
    // One that closes by itself leaves its focus to the button that opens it again.
    let mut button = use_hook(|| CopyValue::new(None::<Rc<MountedData>>));
    let mut picker_has_focus = use_hook(|| CopyValue::new(false));
    let mut was_open = use_hook(|| CopyValue::new(is_open));
    if was_open.replace(is_open) && !is_open && picker_has_focus.replace(false) {
        focus(button.peek().clone());
    }

    let key = row.key.clone();
    let fetch = use_callback(move |target: ImportTarget| {
        if loading.peek().contains_key(&target.item) {
            return;
        }
        let number = new_number();
        loading.write().insert(target.item.clone(), number);
        let place = (key.clone(), Asked::Matches(target.item.clone()));
        let answer = handlers.load_choices.call(target.item.clone());
        let (key, asked) = place.clone();
        let request = Box::pin(async move {
            let answer = answer.await;
            // None once the list was left, whose listener still hears why.
            let newest = (loading.try_peek().ok()).map(|loads| loads.get(&target.item).copied());
            if newest.is_some_and(|newest| newest != Some(number)) {
                return Ok(());
            }
            let is_awaited = newest.is_some();
            if is_awaited {
                loading.write().remove(&target.item);
            }
            let choices = match answer {
                Ok(choices) => choices,
                // A failed reopen still shows the list it loaded before.
                Err(reason) => {
                    let has_matches = peek_draft(&target.item, |draft| draft.found.is_some());
                    if is_awaited && has_matches == Some(true) {
                        panels.write().insert(target.item);
                    }
                    return Err(reason.into());
                }
            };
            forget(&place);
            if !is_awaited {
                return Ok(());
            }
            let is_pick_gone = edit_draft(&target.item, |draft| {
                draft.fill(choices, &target.item, target.batch_label.as_deref())
            });
            if is_pick_gone {
                let place = (place.0, Asked::Import(target.item.clone()));
                ASKED_BY.write().insert(place.clone(), shared.list);
                REFUSED
                    .write()
                    .insert(place, t.downloads_refused_match().to_string());
            }
            let is_new = panels.write().insert(target.item);
            if let Ok(mut opened_here) = opened_here.try_write() {
                *opened_here = is_new;
            }
            Ok(())
        });
        shared.ask.call((key, asked, request));
    });
    let key = row.key.clone();
    let load = use_callback(move |target: ImportTarget| {
        if is_busy || loading.peek().contains_key(&target.item) {
            return;
        }
        // Beside the old matches the reason stays until there is an answer.
        if !panels.peek().contains(&target.item) {
            forget(&(key.clone(), Asked::Matches(target.item.clone())));
            forget(&(key.clone(), Asked::Import(target.item.clone())));
        }
        fetch.call(target);
    });
    let mut changed = shared.changed;
    use_effect(use_reactive(
        (&row.import, &is_busy),
        move |(target, is_busy)| {
            let is_changed = |target: &ImportTarget| changed.read().contains(&target.item);
            if let Some(target) = target.filter(|target| is_changed(target) && !is_busy) {
                changed.write().remove(&target.item);
                fetch.call(target);
            }
        },
    ));
    let (key, target) = (row.key.clone(), row.import.clone());
    let import = use_callback(move |choice: ImportChoice| {
        let Some(target) = target.clone().filter(|_| !is_busy) else {
            return;
        };
        loading.write().remove(&target.item);
        let way = ImportWay::of(&choice);
        if way.is_some() || peek_draft(&target.item, |draft| draft.asked.is_some()) == Some(true) {
            edit_draft(&target.item, |draft| draft.asked = way);
        }
        let place = (key.clone(), Asked::Import(target.item.clone()));
        forget(&place);
        let request = handlers.import.call((target.item, choice));
        shared.ask.call((place.0, place.1, request));
    });
    let key = row.key.clone();
    let stop = use_callback(move |mut items: Vec<String>| {
        items.retain(|item| !STOPPING.peek().contains(item));
        let Some(stop) = handlers.stop.filter(|_| !items.is_empty()) else {
            return;
        };
        forget(&(key.clone(), Asked::Stop));
        STOPPING.write().extend(items.iter().cloned());
        let answer = stop.call(items.clone());
        let request = Box::pin(async move {
            let answer = answer.await;
            STOPPING.write().retain(|item| !items.contains(item));
            answer.map_err(RefusedRequest::from)
        });
        shared.ask.call((key.clone(), Asked::Stop, request));
    });
    let (key, target) = (row.key.clone(), row.import.clone());
    let (stoppable, own_panel) = (row.stoppable.clone(), panel.clone());
    let act = use_callback(move |action: TransferAction| match (action, &target) {
        (Action::ChooseMatch, Some(target)) => load.call(target.clone()),
        (Action::TryAgain | Action::MatchAgain, Some(_)) => import.call(ImportChoice::Auto),
        (Action::CurrentTags, Some(_)) => import.call(ImportChoice::AsIs),
        (Action::StopDownloads, _) => stop.call(stoppable.clone()),
        (Action::PickSource, _) if handlers.sources.is_some() => {
            panels.write().insert(own_panel.clone());
        }
        _ => handlers.on_action.call((key.clone(), action)),
    });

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
        let (word, own_key) = (action_label(t, own), row.key.clone());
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
                // What is open can be hidden also while it is imported or loads again.
                waiting: match row.import {
                    Some(_) if is_open => None,
                    Some(_) if is_busy => Some(importing),
                    Some(_) if is_loading => Some(finding),
                    None if is_busy => Some(word),
                    _ => None,
                },
                open_word,
                gold: matches!(own, Action::ChooseMatch | Action::PickSource) && !is_open,
                wide,
                expanded: has_panel.then_some(is_open),
                above,
                onmounted: move |element| button.set(Some(element)),
                onclick: move |()| {
                    if is_open && has_panel {
                        panels.write().remove(&panel);
                        // What still loads is not for this listener any more, nor why it did
                        // not load before.
                        if loading.write().remove(&panel).is_some() {
                            forget(&(own_key.clone(), Asked::Matches(panel.clone())));
                        }
                        opened_here.set(false);
                    } else {
                        act.call(action);
                    }
                },
            }
        }
    });
    let is_asked_here = |place: &(String, Asked)| {
        (ASKED_BY.read().get(place)).is_none_or(|list| *list == shared.list)
    };
    let doing = match &row.import {
        Some(kept) if is_busy => {
            is_asked_here(&(row.key.clone(), Asked::Import(kept.item.clone())))
                .then(|| t.downloads_importing())
        }
        Some(_) if is_loading => Some(t.downloads_finding_matches()),
        _ => None,
    };
    let refused = |asked: Asked| {
        let is_offered = asked.is_offered(&row);
        let place = (row.key.clone(), asked);
        let text = (REFUSED.read().get(&place).cloned()).filter(|_| is_offered)?;
        let is_read_out = is_asked_here(&place);
        Some(Reason { text, is_read_out })
    };
    let not_stopped = refused(Asked::Stop);
    // While the picker is open, an answer to what was asked in it stands in it.
    let picker = row.import.clone().filter(|_| is_open);
    let (mut below, mut in_picker, mut reload) = (None, None, None);
    if let Some(ImportTarget { item, .. }) = &row.import {
        let not_found = refused(Asked::Matches(item.clone()));
        let not_imported = refused(Asked::Import(item.clone()));
        let asked_inside = peek_draft(item, |draft| draft.asked.is_some()) == Some(true);
        match picker.clone() {
            Some(target) => {
                reload = not_found.map(|reason| Reload {
                    reason,
                    loading: is_loading,
                    on_again: Callback::new(move |()| load.call(target.clone())),
                });
                match asked_inside {
                    true => in_picker = not_imported,
                    false => below = not_imported,
                }
            }
            None => below = not_imported.or(not_found),
        }
    }
    let forget_import = {
        let (key, target) = (row.key.clone(), row.import.clone());
        use_callback(move |()| {
            if let Some(target) = &target {
                forget(&(key.clone(), Asked::Import(target.item.clone())));
            }
        })
    };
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
                span { class: "block text-[13px] leading-[1.5] text-beet-text-primary [overflow-wrap:anywhere]",
                    FactLine { facts: row.note.clone() }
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
            if row.import.is_some() {
                ReadOut { doing }
            }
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
                            Ring { percent: 25, class: "stroke-beet-accent-text", turning: true }
                        }
                    },
                    RowEnd::InLibrary => rsx! { InLibrary { label: t.downloads_state_in_library() } },
                    RowEnd::AlreadyInLibrary => rsx! {
                        InLibrary { label: t.downloads_state_already_in_library() }
                    },
                    RowEnd::Over(label) => rsx! {
                        span { class: "shrink-0 text-[13px] text-beet-text-secondary", "{label}" }
                    },
                }
                if !menu.is_empty() {
                    RowMenu {
                        title: row.title.clone(),
                        actions: menu,
                        stopping: stops_all,
                        importing: is_busy,
                        on_action: act,
                    }
                }
            }
            div { class: if wide { "pl-[56px]" } else { "" },
                PickerNotice { reason: not_stopped }
                PickerNotice { reason: below.clone() }
            }
            if let Some(ImportTarget { item, .. }) = picker {
                PickerBody {
                    key: "{item}",
                    item,
                    busy: is_busy,
                    wide,
                    above: below.map(|reason| reason.text),
                    reload,
                    refusal: in_picker,
                    autofocus: opened_here(),
                    has_focus: picker_has_focus,
                    on_import: import,
                    on_change: forget_import,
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
                            importing: is_busy,
                            on_stop: move |item| stop.call(vec![item]),
                            on_action: {
                                let item = song.item.clone();
                                move |action| match action {
                                    // Only offered where the song is what the card would import.
                                    Action::TryAgain => act.call(action),
                                    _ => handlers.on_song.call((item.clone(), action)),
                                }
                            },
                            song,
                        }
                    }
                }
            }
        }
    }
}

/// Has what the card begins to do read out, as its button only changes its words. A card that is
/// built while it does so already said it before it moved.
#[component]
fn ReadOut(doing: Option<&'static str>) -> Element {
    let mut had = use_hook(|| CopyValue::new(doing));
    let mut said = use_hook(|| CopyValue::new(None));
    if *had.peek() != doing {
        had.set(doing);
        said.set(doing);
    }
    let said = *said.peek();
    rsx! {
        p { class: "sr-only", role: "status", aria_live: "polite", {said} }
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
    /// Whether what it opens inside the card is open.
    expanded: Option<bool>,
    above: Vec<Shape>,
    onmounted: EventHandler<Rc<MountedData>>,
    onclick: EventHandler,
) -> Element {
    let variant = match gold {
        true => ButtonVariant::Gold,
        false => ButtonVariant::Secondary,
    };
    let busy = waiting.is_some();
    let says_open = !busy && expanded == Some(true);
    let now = |word: &'static str, is_said: bool| if is_said { word } else { "" };
    const CELL: &str = "col-start-1 row-start-1 place-items-center";
    // Hide matches and Try again stand in one place. A press right after the words changed, or
    // after the button moved, was meant for what was there before.
    let mut place = use_press_place();
    let says = (word, waiting, expanded, above);
    let mut said = use_hook(|| CopyValue::new(says.clone()));
    if *said.peek() != says {
        said.set(says);
        place.press();
    }
    rsx! {
        button {
            r#type: "button",
            class: format!(
                "{} font-semibold {} {}",
                button_classes(variant, ButtonSize::Lg, ButtonShape::Pill),
                if wide { "shrink-0 min-w-[192px]" } else { "order-last basis-full mt-[14px]" },
                if busy { "cursor-wait" } else { "" },
            ),
            aria_expanded: expanded,
            aria_busy: busy,
            // It keeps the keyboard focus while it waits.
            aria_disabled: busy,
            onmounted: move |e| onmounted.call(e.data()),
            onclick: move |_| {
                if place.press() && !busy {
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
fn InLibrary(label: &'static str) -> Element {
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

/// One state for each song, in the order of the album.
#[component]
fn Song(
    song: SongRow,
    stopping: bool,
    /// The kept download of the card is being imported.
    importing: bool,
    on_stop: EventHandler<String>,
    on_action: Callback<TransferAction>,
) -> Element {
    let t = use_i18n();
    let (label, percent) = match song.status {
        SongStatus::NeedsMatch => (t.downloads_state_needs_match().to_string(), None),
        SongStatus::NeedsAttention => (t.activity_badge_attention().to_string(), None),
        SongStatus::Failed => (t.downloads_state_failed().to_string(), None),
        SongStatus::Queued => (t.downloads_state_queued().to_string(), Some(0)),
        SongStatus::Downloading(percent) => (t.downloads_percent(percent), Some(percent)),
        SongStatus::Waiting => (t.downloads_state_waiting().to_string(), None),
        SongStatus::Organizing => (t.downloads_state_organizing().to_string(), None),
        SongStatus::Adding => (t.downloads_adding_to_library().to_string(), None),
        SongStatus::Imported => (t.downloads_state_imported().to_string(), None),
        SongStatus::Cancelled => (t.downloads_state_cancelled().to_string(), None),
        SongStatus::InLibrary => (t.downloads_state_in_library().to_string(), None),
        SongStatus::AlreadyInLibrary => (t.downloads_state_already_in_library().to_string(), None),
    };
    let SongRow {
        item,
        title,
        status,
        reason,
        menu,
    } = song;
    rsx! {
        li { class: "flex items-center justify-between gap-[12px] min-h-[52px] py-[6px]",
            // The state wraps first, and only a word that cannot wrap makes the title narrower.
            span { class: "grow shrink basis-[128px] min-w-[80px] [overflow-wrap:anywhere]",
                span { class: "block text-[14px] leading-snug text-beet-text-primary", "{title}" }
                if let Some(reason) = reason {
                    span { class: "block text-[13px] leading-[1.5] text-beet-text-secondary", "{reason}" }
                }
            }
            match status {
                SongStatus::InLibrary => rsx! {
                    InLibrary { label: t.downloads_state_in_library() }
                },
                SongStatus::AlreadyInLibrary => rsx! {
                    InLibrary { label: t.downloads_state_already_in_library() }
                },
                SongStatus::Failed => rsx! {
                    span { class: "shrink-[999] inline-flex items-center gap-[6px] text-[13px] text-beet-crimson-text",
                        IconAlertCircle { size: 16, class: "shrink-0" }
                        "{label}"
                    }
                },
                _ => rsx! {
                    span { class: "shrink-[999] text-[13px] text-right text-beet-text-secondary", "{label}" }
                },
            }
            // Either reaches over the row, which is as high without it.
            if let Some(percent) = percent {
                div { class: "-my-[2px] shrink-0 flex",
                    StopButton {
                        percent,
                        label: "{t.downloads_cancel_download()}: {title}",
                        busy: stopping,
                        onclick: move |()| on_stop.call(item.clone()),
                    }
                }
            }
            if !menu.is_empty() {
                div { class: "-my-[2px] shrink-0 flex",
                    RowMenu { title, actions: menu, stopping: false, importing, on_action }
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
    /// The kept download is being imported.
    importing: bool,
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
                            disabled: match action {
                                TransferAction::StopDownloads => stopping,
                                TransferAction::TryAgain
                                | TransferAction::MatchAgain
                                | TransferAction::ChooseMatch
                                | TransferAction::CurrentTags => importing,
                                _ => false,
                            },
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
            // A menu of 288 px, or as wide as a menu gets.
            class: "w-full min-w-[min(274px,calc(18rem-14px))] min-h-[44px] flex items-start gap-[12px] p-[10px] rounded-[8px] text-left hover:bg-beet-surface-highest focus:bg-beet-surface-highest transition-colors cursor-pointer disabled:opacity-50 disabled:cursor-wait",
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
    use super::super::rows::transfer_row;
    use super::*;
    use dioxus::core::{ElementId, Mutation};
    use shared::download::{DownloadProgress, DownloadState as State, MatchChoices, MatchKind};
    use shared::matching::MatchDraft;
    use shared::transfers::transfer_cards;
    use soulbeet_i18n::Locale;
    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;
    use std::task::{Poll, Waker};

    thread_local! {
        static ASKED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
        static ROWS: RefCell<Option<Signal<Vec<DownloadProgress>>>> = const { RefCell::new(None) };
        /// How many requests the server still answers, and who waits for the next answer.
        static ANSWERS: Cell<usize> = const { Cell::new(0) };
        static WAITS: RefCell<VecDeque<Waker>> = const { RefCell::new(VecDeque::new()) };
        static CHOICES: RefCell<Option<Result<MatchChoices, String>>> =
            const { RefCell::new(None) };
        /// Whether the server takes an import, and whether another one is kept by then.
        static TAKES: Cell<bool> = const { Cell::new(false) };
        static KEEPS_ANOTHER: Cell<bool> = const { Cell::new(false) };
        /// Whether the same downloads are in a second list, as in the drawer over Activity.
        static TWICE: Cell<bool> = const { Cell::new(false) };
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
    fn answer(dom: &mut VirtualDom) -> Vec<ElementId> {
        ANSWERS.set(ANSWERS.get() + 1);
        if let Some(waits) = WAITS.with_borrow_mut(VecDeque::pop_front) {
            waits.wake();
        }
        crate::settle_and_find(dom, "click")
    }

    async fn answered() {
        std::future::poll_fn(|cx| {
            if ANSWERS.get() == 0 {
                WAITS.with_borrow_mut(|waits| waits.push_back(cx.waker().clone()));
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
    fn change(dom: &mut VirtualDom, rows: Vec<DownloadProgress>) -> Vec<ElementId> {
        dom.in_scope(ScopeId::ROOT, || shown_rows().set(rows));
        crate::settle_and_find(dom, "click")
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
        WAITS.take();
        TAKES.set(false);
        KEEPS_ANOTHER.set(false);
        VirtualDom::new_with_props(
            |rows: Vec<DownloadProgress>| {
                let handlers = ListHandlers {
                    on_action: use_callback(|(key, action): (String, TransferAction)| {
                        ask(format!("{action:?} {key}"));
                    }),
                    on_song: use_callback(|(item, action): (String, TransferAction)| {
                        ask(format!("{action:?} song {item}"));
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
                            if TAKES.get() {
                                answered().await;
                                return Ok(());
                            }
                            let reason = refused(item.clone()).await;
                            sends(&item, false);
                            Err(RefusedRequest {
                                reason,
                                is_for_another: KEEPS_ANOTHER.get(),
                            })
                        })
                            as Pin<Box<dyn Future<Output = Result<(), RefusedRequest>>>>
                    }),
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
                    .map(|card| transfer_row(Translator(Locale::En), card))
                    .collect();
                rsx! {
                    if TWICE.get() {
                        TransferList { rows: rows.clone(), handlers, on_clear: |_| () }
                    }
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

    /// Imported, and the library shows it.
    fn listed(row: DownloadProgress) -> DownloadProgress {
        DownloadProgress {
            index: Some(shared::download::IndexState::Listed),
            ..row.with_state(State::Imported)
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
            let cell = page[..at].rfind("col-start-1 row-start-1");
            // What is read out is no button.
            cell > page[..at].rfind("role=\"status\"")
                && !page[cell.unwrap()..at].contains("invisible")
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
            listed(song("Listed.flac", State::Queued)),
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
            listed(track("Night Garden/01 Cold Frame.flac", State::Queued)),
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
            job: None,
            files: None,
        };
        let (mut dom, button) = choose(Some(Ok(found)));
        let page = html(&dom);
        assert!(says(&page, "Hide matches"), "{page}");
        assert!(!says(&page, "Choose match"), "{page}");
        crate::click_later(&mut dom, button);
        let page = html(&dom);
        assert!(says(&page, "Choose match"), "{page}");
        assert!(!says(&page, "Hide matches"), "{page}");
    }

    /// What the card has read out besides its reasons.
    fn read_out(dom: &VirtualDom) -> String {
        let page = html(dom);
        let status = after(&page, "<p class=\"sr-only\" role=\"status\"");
        texts(status.split("</p>").next().unwrap()).concat()
    }

    #[test]
    fn what_the_card_begins_to_do_is_read_out_once() {
        let (mut dom, button) = choose(None);
        assert_eq!(read_out(&dom), "Finding matches…");
        answer(&mut dom);
        assert_eq!(read_out(&dom), "", "the reason says it");

        CHOICES.set(Some(Ok(editions())));
        crate::click_later(&mut dom, button);
        assert_eq!(read_out(&dom), "");
        let (mut dom, clicks) = waiting(vec![unsure()]);
        assert_eq!(read_out(&dom), "");
        import_as_is(&mut dom, &clicks);
        assert_eq!(read_out(&dom), "Importing…");
        // What else changes on the card does not say it again.
        let mut row = unsure();
        row.import_sent = true;
        change(
            &mut dom,
            vec![row.clone(), song("Other.flac", State::Queued)],
        );
        assert_eq!(read_out(&dom), "Importing…");

        // Built anew, as in another list or section, the card said it before.
        let mut dom = list(vec![row]);
        dom.rebuild_in_place();
        assert!(says(&html(&dom), "Importing…"), "{}", html(&dom));
        assert_eq!(read_out(&dom), "");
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
            job: None,
            files: None,
        };
        CHOICES.with(|choices| *choices.borrow_mut() = Some(Ok(found)));
        let (mut dom, clicks) = waiting(vec![kept(song("Unsure.flac", State::ImportSkipped))]);
        let picker = crate::click_and_find(&mut dom, clicks[0], "click");
        asked();
        let ways: Vec<_> = (picker.into_iter())
            .flat_map(|button| crate::click_and_find(&mut dom, button, "click"))
            .collect();
        for way in ways {
            crate::click_later(&mut dom, way);
        }
        assert_eq!(asked(), ["import Unsure.flac AsSingletons"]);
        answer(&mut dom);
        let page = html(&dom);
        assert_eq!(page.matches("The files are gone.").count(), 1, "{page}");
        let reason = after(&page, "Import tracks separately");
        assert!(reason.contains("The files are gone."), "{page}");
    }

    const PICKED: &str = r#"import Unsure.flac Candidate { data_source: "MusicBrainz", id: "r2" }"#;

    fn editions() -> MatchChoices {
        let edition = |id: &str| shared::download::MatchCandidate {
            data_source: "MusicBrainz".into(),
            id: id.into(),
            artist: "Hollow Pines".into(),
            title: "Night Garden".into(),
            album: None,
            year: None,
            country: None,
            disambig: None,
            per_mille: 700,
            differs: vec![],
            length_secs: None,
            tracks: None,
        };
        MatchChoices {
            kind: MatchKind::Album,
            candidates: vec![edition("r1"), edition("r2")],
            missing_tags: false,
            job: None,
            files: None,
        }
    }

    /// A row whose matches are open with the second one picked: its button, and what can be
    /// clicked in the picker.
    fn picked(rows: Vec<DownloadProgress>) -> (VirtualDom, ElementId, Vec<ElementId>) {
        CHOICES.set(Some(Ok(editions())));
        let (mut dom, clicks) = waiting(rows);
        let picker = crate::click_and_find(&mut dom, clicks[0], "click");
        dom.in_scope(ScopeId::ROOT, || {
            edit_draft("Unsure.flac", |draft| {
                draft.picked = draft.found.as_ref().map(|found| found.candidates[1].key());
            })
        });
        crate::settle_and_find(&mut dom, "click");
        assert_eq!(asked(), ["matches Unsure.flac"]);
        // Its listener reads them first.
        std::thread::sleep(std::time::Duration::from_millis(500));
        (dom, clicks[0], picker)
    }

    fn unsure() -> DownloadProgress {
        kept(song("Unsure.flac", State::ImportSkipped))
    }

    fn picks(page: &str) -> usize {
        page.matches("checked=true").count()
    }

    #[test]
    fn the_picker_can_be_hidden_while_it_imports_and_sends_nothing_twice() {
        let (mut dom, button, picker) = picked(vec![unsure()]);
        for _ in 0..2 {
            for target in &picker {
                crate::click(&mut dom, *target);
            }
        }
        assert_eq!(asked(), [PICKED]);
        let page = html(&dom);
        assert!(says(&page, "Hide matches"), "{page}");
        crate::click_later(&mut dom, button);
        let page = html(&dom);
        assert!(says(&page, "Importing…"), "{page}");
        assert!(!page.contains("radiogroup"), "{page}");
        crate::click_later(&mut dom, button);
        assert_eq!(asked(), [] as [&str; 0]);

        // Hidden, the reason stands at the button of the card.
        answer(&mut dom);
        let page = html(&dom);
        assert_eq!(page.matches("The files are gone.").count(), 1, "{page}");
        assert!(says(&page, "Choose match"), "{page}");
        // Shown again, the listener finds the choice as it was.
        asked();
        CHOICES.set(Some(Ok(editions())));
        crate::click_later(&mut dom, button);
        assert_eq!(picks(&html(&dom)), 1, "{}", html(&dom));
    }

    #[test]
    fn a_second_press_never_means_what_the_first_one_put_there() {
        CHOICES.set(Some(Ok(editions())));
        let (mut dom, clicks) = waiting(vec![kept(failed(song("Unsure.flac", State::Queued)))]);
        // Under Failed the matches are behind the dots, and the button tries again by itself.
        let menu = crate::click_and_find(&mut dom, clicks[1], "click");
        crate::click(&mut dom, menu[2]);
        assert_eq!(asked(), ["matches Unsure.flac"]);
        assert!(says(&html(&dom), "Hide matches"), "{}", html(&dom));
        // Not read yet either.
        crate::click(&mut dom, clicks[0]);
        assert!(html(&dom).contains("radiogroup"), "{}", html(&dom));

        crate::click_later(&mut dom, clicks[0]);
        crate::click(&mut dom, clicks[0]);
        let page = html(&dom);
        assert!(!page.contains("radiogroup"), "{page}");
        assert!(says(&page, "Try again"), "{page}");
        assert_eq!(asked(), [] as [&str; 0]);

        crate::click_later(&mut dom, clicks[0]);
        crate::click(&mut dom, clicks[0]);
        assert_eq!(asked(), ["import Unsure.flac Auto"]);
        // The words change by themselves here, which is as new to the listener.
        std::thread::sleep(std::time::Duration::from_millis(500));
        answer(&mut dom);
        assert!(says(&html(&dom), "Try again"), "{}", html(&dom));
        asked();
        crate::click(&mut dom, clicks[0]);
        assert_eq!(asked(), [] as [&str; 0]);
    }

    #[test]
    fn a_refused_choice_stays_with_its_reason_in_the_picker() {
        let (mut dom, _, picker) = picked(vec![unsure()]);
        for target in &picker {
            crate::click(&mut dom, *target);
        }
        answer(&mut dom);
        let page = html(&dom);
        assert_eq!(picks(&page), 1, "{page}");
        assert_eq!(page.matches("The files are gone.").count(), 1, "{page}");
        let reason = after(&page, ">Import selected edition<");
        assert!(reason.contains("The files are gone."), "{page}");
    }

    #[test]
    fn a_choice_for_another_import_is_dropped_and_the_matches_of_what_is_kept_open() {
        let (mut dom, button, picker) = picked(vec![unsure()]);
        KEEPS_ANOTHER.set(true);
        for target in &picker {
            crate::click(&mut dom, *target);
        }
        assert_eq!(asked(), [PICKED]);
        let mut song = editions();
        song.kind = MatchKind::Track;
        song.candidates.truncate(1);
        CHOICES.set(Some(Ok(song)));
        answer(&mut dom);
        assert_eq!(asked(), ["refused Unsure.flac", "matches Unsure.flac"]);
        let page = html(&dom);
        assert_eq!(page.matches("The files are gone.").count(), 1, "{page}");
        assert!(page.contains(">Import selected song<"), "{page}");
        assert!(says(&page, "Hide matches"), "{page}");
        assert_eq!(picks(&page), 0, "{page}");

        // Everything the row offers is still there.
        crate::click_later(&mut dom, button);
        assert!(says(&html(&dom), "Choose match"), "{}", html(&dom));
        crate::click_later(&mut dom, button);
        assert_eq!(asked(), ["matches Unsure.flac"]);
    }

    /// What is read out, wherever it stands.
    fn all_read_out(dom: &VirtualDom) -> Vec<String> {
        let page = html(dom);
        (page.split("role=\"status\"").skip(1))
            .filter_map(|status| status.split_once('>')?.1.split('<').next())
            .filter(|said| !said.is_empty())
            .map(str::to_string)
            .collect()
    }

    /// Two lists of one download that waits: its button and its dots in each.
    fn twice(rows: Vec<DownloadProgress>) -> (VirtualDom, [[ElementId; 2]; 2]) {
        TWICE.set(true);
        let mut dom = list(rows);
        let clicks = crate::listeners(&mut dom, "click");
        let half = clicks.len() / 2;
        // The dots are built first.
        let of = |clicks: &[ElementId]| [clicks[1], clicks[0]];
        (dom, [of(&clicks[..half]), of(&clicks[half..])])
    }

    #[test]
    fn what_is_asked_in_one_of_two_lists_is_read_out_there_alone() {
        for nth in [0, 1] {
            let (mut dom, lists) = twice(vec![unsure()]);
            import_as_is(&mut dom, &lists[nth]);
            assert_eq!(all_read_out(&dom), ["Importing…"]);
            answer(&mut dom);
            let page = html(&dom);
            assert_eq!(page.matches("The files are gone.").count(), 2, "{page}");
            assert_eq!(all_read_out(&dom), ["The files are gone."]);
        }
    }

    #[test]
    fn an_import_that_comes_back_closes_its_matches_in_each_of_two_lists() {
        for nth in [0, 1] {
            let (mut dom, lists) = twice(vec![unsure()]);
            TAKES.set(true);
            CHOICES.set(Some(Ok(editions())));
            let picker = crate::click_and_find(&mut dom, lists[nth][0], "click");
            dom.in_scope(ScopeId::ROOT, || {
                edit_draft("Unsure.flac", |draft| {
                    draft.picked = draft.found.as_ref().map(|found| found.candidates[1].key());
                })
            });
            crate::settle_and_find(&mut dom, "click");
            std::thread::sleep(std::time::Duration::from_millis(500));
            for target in picker {
                crate::click(&mut dom, target);
            }
            assert_eq!(asked(), ["matches Unsure.flac", PICKED]);
            answer(&mut dom);
            // The connection was lost over what became of it.
            change(&mut dom, vec![]);
            change(&mut dom, vec![unsure()]);
            let page = html(&dom);
            assert!(!says(&page, "Hide matches"), "{page}");
            assert!(!page.contains("radiogroup"), "{page}");
        }
    }

    #[test]
    fn a_button_under_matches_that_just_opened_does_not_import_yet() {
        CHOICES.set(Some(Ok(editions())));
        let mut dom = list(vec![
            unsure(),
            kept(failed(song("Zenith.flac", State::Queued))),
        ]);
        let clicks = crate::listeners(&mut dom, "click");
        let (choose, again) = (clicks[1], clicks[3]);
        crate::click(&mut dom, choose);
        assert!(html(&dom).contains("radiogroup"), "{}", html(&dom));
        crate::click(&mut dom, again);
        assert_eq!(asked(), ["matches Unsure.flac"]);
        crate::click_later(&mut dom, again);
        assert_eq!(asked(), ["import Zenith.flac Auto"]);
    }

    #[test]
    fn a_choice_outlives_a_lost_connection_and_a_move_but_not_its_download() {
        let (mut dom, _, _) = picked(vec![unsure()]);
        // The list is empty while its connection is made again.
        change(&mut dom, vec![]);
        change(&mut dom, vec![unsure()]);
        let page = html(&dom);
        assert!(says(&page, "Hide matches"), "{page}");
        assert_eq!(picks(&page), 1, "{page}");

        // It moved to In progress, and came back unsure.
        change(&mut dom, vec![song("Unsure.flac", State::Importing)]);
        assert!(!html(&dom).contains("radiogroup"));
        CHOICES.set(Some(Ok(editions())));
        change(&mut dom, vec![unsure()]);
        assert!(!html(&dom).contains("radiogroup"), "opened by itself");
        let picked = |dom: &VirtualDom| {
            dom.in_scope(ScopeId::ROOT, || {
                peek_draft("Unsure.flac", |draft| draft.picked.is_some())
            })
        };
        assert_eq!(picked(&dom), Some(true));

        // The same file is downloaded once more, which is another import.
        change(&mut dom, vec![song("Unsure.flac", State::Queued)]);
        assert_eq!(picked(&dom), None);
    }

    #[test]
    fn a_song_of_an_album_that_was_split_starts_without_the_choices_for_the_album() {
        for missed_the_import in [false, true] {
            let (mut dom, button, _) = picked(vec![unsure()]);
            TAKES.set(true);
            let ways = |dom: &VirtualDom| {
                dom.in_scope(ScopeId::ROOT, || {
                    edit_draft("Unsure.flac", MatchDraft::toggle_ways)
                })
            };
            ways(&dom);
            let clicks = crate::settle_and_find(&mut dom, "click");
            crate::click_later(&mut dom, *clicks.last().unwrap());
            assert_eq!(asked(), ["import Unsure.flac AsSingletons"]);
            answer(&mut dom);
            // Until its row moves on, the picker stays as it was.
            assert_eq!(picks(&html(&dom)), 1, "{}", html(&dom));

            if !missed_the_import {
                change(&mut dom, vec![song("Unsure.flac", State::Importing)]);
            }
            let built = change(&mut dom, vec![unsure()]);
            let page = html(&dom);
            assert!(says(&page, "Choose match"), "{page}");
            let is_kept = dom.in_scope(ScopeId::ROOT, || peek_draft("Unsure.flac", |_| ()));
            assert_eq!(is_kept, None);

            // The song itself has other matches, and nobody chose one of the old ones for it.
            let mut song = editions();
            song.kind = MatchKind::Track;
            song.candidates.truncate(1);
            CHOICES.set(Some(Ok(song)));
            // In another section it is a new row, whose dots are built first.
            let button = if missed_the_import { button } else { built[1] };
            crate::click_later(&mut dom, button);
            let page = html(&dom);
            assert!(page.contains(">Import selected song<"), "{page}");
            assert!(!page.contains("Choose another match."), "{page}");
        }
    }

    #[test]
    fn what_was_found_and_typed_is_still_there_after_a_look_at_another_tab() {
        let (mut dom, _, _) = picked(vec![unsure()]);
        dom.in_scope(ScopeId::ROOT, || {
            edit_draft("Unsure.flac", |draft| {
                draft.show_way(ImportWay::Link);
                draft.link = "a typed link".into();
            })
        });
        crate::settle_and_find(&mut dom, "click");
        assert!(html(&dom).contains("a typed link"));

        let mut is_there = PAGE.with(|page| page.borrow().unwrap())[0];
        dom.in_scope(ScopeId::ROOT, || is_there.set(false));
        crate::settle_and_find(&mut dom, "click");
        assert!(!html(&dom).contains("Unsure"), "{}", html(&dom));
        dom.in_scope(ScopeId::ROOT, || is_there.set(true));
        let clicks = crate::settle_and_find(&mut dom, "click");

        // The matches do not load again, so what is seen was kept. The dots are built first.
        crate::click(&mut dom, clicks[1]);
        answer(&mut dom);
        let page = html(&dom);
        assert_eq!(page.matches("type=\"radio\"").count(), 2, "{page}");
        assert_eq!(picks(&page), 1, "{page}");
        assert!(page.contains("value=\"a typed link\""), "{page}");
    }

    #[test]
    fn matches_that_do_not_load_again_stay_and_say_why_in_their_place() {
        let (mut dom, button, _) = picked(vec![unsure()]);
        crate::click_later(&mut dom, button);
        crate::click_later(&mut dom, button);
        assert!(says(&html(&dom), "Finding matches…"));
        answer(&mut dom);
        let page = html(&dom);
        assert!(says(&page, "Hide matches"), "{page}");
        assert_eq!(picks(&page), 1, "{page}");
        assert_eq!(page.matches("The files are gone.").count(), 1, "{page}");
        let reason = after(&page, "The files are gone.");
        assert!(reason.contains(">Try again<"), "{page}");
        assert!(reason.contains("radiogroup"), "above the matches: {page}");
    }

    #[test]
    fn matches_that_still_load_do_not_open_again_once_they_are_hidden() {
        let (mut dom, button, _) = picked(vec![unsure()]);
        crate::click_later(&mut dom, button);
        crate::click_later(&mut dom, button);
        let again = answer(&mut dom);
        let page = html(&dom);
        assert!(page.contains(">Try again<"), "{page}");
        asked();
        crate::click(&mut dom, *again.last().unwrap());
        assert_eq!(asked(), ["matches Unsure.flac"]);
        crate::click_later(&mut dom, button);
        assert!(says(&html(&dom), "Choose match"), "{}", html(&dom));
        answer(&mut dom);
        let page = html(&dom);
        assert!(says(&page, "Choose match"), "{page}");
        assert!(!page.contains("radiogroup"), "{page}");
        assert!(!page.contains("The files are gone."), "{page}");
    }

    #[test]
    fn matches_that_load_twice_show_what_the_newest_load_says() {
        let (mut dom, button, _) = picked(vec![unsure()]);
        crate::click_later(&mut dom, button);
        crate::click_later(&mut dom, button);
        let again = answer(&mut dom);
        // Asked for again, hidden, and opened while that is still on its way.
        crate::click(&mut dom, *again.last().unwrap());
        crate::click_later(&mut dom, button);
        crate::click_later(&mut dom, button);
        answer(&mut dom);
        let page = html(&dom);
        assert!(says(&page, "Finding matches…"), "{page}");
        assert!(!page.contains("The files are gone."), "{page}");
        answer(&mut dom);
        let page = html(&dom);
        assert!(says(&page, "Hide matches"), "{page}");
        assert!(page.contains("The files are gone."), "{page}");
    }

    #[test]
    fn a_pick_that_is_no_longer_found_is_taken_back_and_said() {
        let (mut dom, button, _) = picked(vec![unsure()]);
        crate::click_later(&mut dom, button);
        let mut fewer = editions();
        fewer.candidates.truncate(1);
        CHOICES.set(Some(Ok(fewer)));
        crate::click_later(&mut dom, button);
        let page = html(&dom);
        assert_eq!(picks(&page), 0, "{page}");
        let reason = after(&page, ">Import selected edition<");
        assert!(reason.contains("Choose another match."), "{page}");
    }

    #[test]
    fn a_download_that_was_not_stopped_and_a_refused_import_say_so_side_by_side() {
        let (mut dom, _, picker) = picked(vec![
            kept(track("Unsure.flac", State::ImportSkipped)),
            track("Zenith.flac", State::Queued),
        ]);
        for target in &picker {
            crate::click(&mut dom, *target);
        }
        answer(&mut dom);
        dom.in_scope(ScopeId::ROOT, || {
            REFUSED.write().insert(
                ("batch:b1".into(), Asked::Stop),
                "The source is busy.".into(),
            )
        });
        crate::settle_and_find(&mut dom, "click");
        let page = html(&dom);
        let stop = page
            .find("The source is busy.")
            .unwrap_or_else(|| panic!("{page}"));
        let import = page
            .find("The files are gone.")
            .unwrap_or_else(|| panic!("{page}"));
        let picker = page.find("radiogroup").unwrap();
        assert!(stop < picker && picker < import, "{page}");
    }

    fn failed(row: DownloadProgress) -> DownloadProgress {
        row.with_state(State::Failed("raw words".into()))
    }

    fn gone_offline(row: DownloadProgress) -> DownloadProgress {
        use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};
        let code = FailureCode::PeerOffline;
        DownloadProgress {
            failure: Some(Failure::new(
                code,
                Stage::Transfer,
                RetryAdvice::OtherSource,
                "raw words",
            )),
            ..failed(row)
        }
    }

    /// Five songs of one album: two in the library, one on its way, one that waits and one that
    /// failed.
    fn mixed_album() -> Vec<DownloadProgress> {
        let track = |name: &str| track(&format!("Night Garden/{name}.flac"), State::Queued);
        vec![
            listed(track("01 Cold Frame")),
            listed(track("02 Greenhouse Radio")),
            track("03 Moth Lantern"),
            kept(track("04 Wisteria").with_state(State::ImportSkipped)),
            gone_offline(track("05 Last Frost")),
        ]
    }

    /// Opens the songs of the only album. Returns what can be clicked in them.
    fn open_songs(rows: Vec<DownloadProgress>) -> (VirtualDom, Vec<ElementId>) {
        let (mut dom, clicks) = waiting(rows);
        let lead = *clicks.last().unwrap();
        let songs = crate::click_and_find(&mut dom, lead, "click");
        (dom, songs)
    }

    #[test]
    fn a_mixed_album_counts_every_song_once_and_each_song_says_its_own_state() {
        let (mut dom, songs) = open_songs(mixed_album());
        let page = html(&dom);
        assert!(says(&page, "Choose match"), "{page}");
        let line = texts(after(&page, "5 tracks"));
        assert_eq!(
            line[..3],
            [
                "2 already in your library ·",
                "1 still downloading ·",
                "1 failed"
            ],
            "{page}"
        );
        assert_eq!(
            texts(after(&page, "<ul")),
            [
                "Cold Frame",
                "In library",
                "Greenhouse Radio",
                "In library",
                "Moth Lantern",
                "Queued",
                "Wisteria",
                "Needs a match",
                "Last Frost",
                "The source went offline",
                "Failed"
            ],
            "{page}"
        );

        // The ring of the third song, and the dots of the fifth. The others need nobody.
        let [ring, dots] = songs[..] else {
            panic!("{page}")
        };
        crate::click(&mut dom, ring);
        assert_eq!(asked(), ["stop Night Garden/03 Moth Lantern.flac"]);
        let items = crate::click_and_find(&mut dom, dots, "click");
        let page = html(&dom);
        let menu = texts(after(&page, "role=\"menu\""));
        assert_eq!(menu[..2], ["Details", "Remove from list"], "{page}");
        crate::click(&mut dom, *items.last().unwrap());
        assert_eq!(
            asked(),
            ["RemoveFromList song Night Garden/05 Last Frost.flac"]
        );
    }

    #[test]
    fn a_failed_song_is_tried_again_by_itself_only_where_no_other_song_goes_with_it() {
        let own = vec![
            listed(track("Night Garden/01 Cold Frame.flac", State::Queued)),
            kept(failed(track(
                "Night Garden/02 Moth Lantern.flac",
                State::Queued,
            ))),
        ];
        let (mut dom, songs) = open_songs(own.clone());
        let items = crate::click_and_find(&mut dom, songs[0], "click");
        let page = html(&dom);
        let menu = texts(after(&page, "role=\"menu\""));
        assert_eq!(menu[..2], ["Try again", "Details"], "{page}");
        // Details end the menu.
        crate::click(&mut dom, items[items.len() - 2]);
        assert_eq!(asked(), ["import Night Garden/02 Moth Lantern.flac Auto"]);
        // On its way, neither its dots nor the button of the card send it again.
        crate::settle_and_find(&mut dom, "click");
        assert!(says(&html(&dom), "Importing…"));
        let items = crate::click_and_find(&mut dom, songs[0], "click");
        assert!(html(&dom).contains("disabled=true"), "{}", html(&dom));
        crate::click(&mut dom, items[items.len() - 2]);
        assert_eq!(asked(), Vec::<String>::new());

        // Two songs share the kept import, so only the card asks for it.
        let mut shared = own;
        shared.push(kept(failed(track(
            "Night Garden/03 Wisteria.flac",
            State::Queued,
        ))));
        let (mut dom, songs) = open_songs(shared);
        assert_eq!(songs.len(), 2);
        for dots in songs {
            crate::click(&mut dom, dots);
            let page = html(&dom);
            let menu = texts(after(&page, "role=\"menu\""));
            assert_eq!(menu[0], "Details", "{page}");
            assert!(!menu.contains(&"Try again"), "{page}");
            crate::click(&mut dom, dots);
        }
    }

    #[test]
    fn an_album_on_its_way_stops_only_what_still_downloads() {
        let track = |name: &str, state| track(&format!("Night Garden/{name}.flac"), state);
        let mut dom = list(vec![
            listed(track("01 Cold Frame", State::Queued)),
            track("02 Greenhouse Radio", State::Importing),
            track("03 Moth Lantern", State::InProgress),
            track("04 Wisteria", State::Queued),
            track("05 Last Frost", State::Completed),
        ]);
        let ring = crate::listeners(&mut dom, "click")[0];
        crate::click(&mut dom, ring);
        answer(&mut dom);
        assert_eq!(
            asked(),
            [
                "stop Night Garden/03 Moth Lantern.flac",
                "stop Night Garden/04 Wisteria.flac"
            ]
        );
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
                "Organizing"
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
