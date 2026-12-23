//! The Transfers list of every client that renders with Dioxus: what needs its listener, then
//! what is moving, then what is over.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};

use dioxus::core::spawn_forever;
use dioxus::prelude::*;
use shared::download::{ImportChoice, MatchChoices};
use shared::freshness::Freshness;
use shared::matching::ImportWay;
use shared::transfers::{
    open_menu, CheckOffer, LookEnd, LooksSeen, SongStatus, TransferAction, TransferSection,
};
use soulbeet_i18n::{use_i18n, Translator};

use super::focus;
use super::picker::{
    edit_draft, forget_drafts, peek_draft, picker_shapes, AskedHere, ChoicesLoader, FactLine,
    PickerBody, PickerNotice, Reason, Reload, Shape,
};
use super::presses::{self, Held, Spot};
use super::rows::{ImportTarget, ListRow, RowEnd, SongRow};
use super::status::use_is_settling;
use super::{use_freshness, use_held, HELD_LOOK};
use crate::{
    button_classes, use_press_place, ButtonShape, ButtonSize, ButtonVariant, ChangingWords, IconAlertCircle,
    IconAlertTriangle, IconCheck, IconChevronDown, IconChevronUp, IconDisc3, IconFolderInput,
    IconInfo, IconListMusic, IconMusic, IconRefreshCw, IconSlidersHorizontal, IconTrash2, IconX,
    LossyChip, MenuTone, Notices, StudioMenuButton, StudioMenuDivider, StudioMenuItem, HELD,
};

/// From this width on, the main button of a row fits beside its text.
pub(crate) const WIDE_LIST_PX: f64 = 560.0;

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
pub type StopHandler = Callback<Vec<String>, Answer>;

/// Looks in the library again for these items. Resolves to Ok once the server took it on, or to
/// why it did not.
pub type CheckHandler = StopHandler;

/// What a list asks its client to do.
#[derive(Clone, Copy, PartialEq)]
pub struct ListHandlers {
    /// Every action on the row with this key that is no import of its kept download.
    pub on_action: Callback<(String, TransferAction)>,
    /// None where nothing on the list can be stopped.
    pub stop: Option<StopHandler>,
    /// None where nothing on the list says that it misses in the library.
    pub check: Option<CheckHandler>,
    pub load_choices: ChoicesLoader,
    pub import: ImportHandler,
    /// Shows the sources of the row with this key inside its card, in place of
    /// `TransferAction::PickSource`.
    pub sources: Option<Callback<String, Element>>,
}

fn action_label(t: Translator, action: TransferAction) -> &'static str {
    match action {
        TransferAction::EditTags => t.downloads_picker_edit_tags(),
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
        TransferAction::ChooseMatch | TransferAction::EditTags => {
            rsx! { IconListMusic { size: 16 } }
        }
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
static ASKED_BY: GlobalSignal<HashMap<(String, Asked), usize>> = Signal::global(HashMap::new);
/// The number and the rows of every list. Those of a list that is gone cannot be read any more.
static LISTS: GlobalSignal<Vec<(usize, CopyValue<Vec<ListRow>>)>> = Signal::global(Vec::new);

fn list_has(list: CopyValue<Vec<ListRow>>, has: impl Fn(&[ListRow]) -> bool) -> bool {
    list.try_peek().is_ok_and(|rows| has(&rows))
}

/// Whether one of these is the row, or the song of an album, with this key.
fn has_key(rows: &[ListRow], key: &str) -> bool {
    (rows.iter()).any(|row| row.key == key || row.songs.iter().any(|song| song.key == key))
}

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
    Check,
    Matches(String),
    Import(String),
}

impl Asked {
    /// Whether the row still offers it. Otherwise it says itself how that went.
    fn is_offered(&self, row: &ListRow) -> bool {
        match self {
            Self::Stop => !row.stoppable.is_empty(),
            Self::Check => (row.check.as_ref())
                .is_some_and(|check| matches!(check.offer, CheckOffer::Ready | CheckOffer::Asked)),
            Self::Matches(item) | Self::Import(item) => {
                row.import.as_ref().is_some_and(|kept| kept.item == *item)
            }
        }
    }

    /// The same of the row, or of the song in an album, with this key.
    fn is_offered_by(&self, key: &str, rows: &[ListRow]) -> bool {
        rows.iter().any(|row| match row.key == key {
            true => self.is_offered(row),
            false => (row.songs.iter()).any(|song| {
                song.key == key
                    && song.menu.contains(&TransferAction::TryAgain)
                    && *self == Self::Import(song.item.clone())
            }),
        })
    }
}

/// What was asked for the row, or the song of an album, with this key.
type AskedFor = (String, Asked);

fn forget(place: &AskedFor) {
    if REFUSED.peek().contains_key(place) {
        REFUSED.write().remove(place);
    }
}

/// Forgets what was chosen for this kept song, and what it was refused.
pub(crate) fn forget_song(item: &str) {
    forget_drafts(|known, _| known == item);
    let is_about = |(_, asked): &AskedFor| match asked {
        Asked::Matches(about) | Asked::Import(about) => about == item,
        Asked::Stop | Asked::Check => false,
    };
    if REFUSED.peek().keys().any(is_about) {
        REFUSED.write().retain(|place, _| !is_about(place));
    }
    if ASKED_BY.peek().keys().any(is_about) {
        ASKED_BY.write().retain(|place, _| !is_about(place));
    }
}

/// Gives a picker that was opened before the matches that were found since.
pub(crate) fn refill(t: Translator, key: String, target: &ImportTarget, choices: MatchChoices) {
    let is_old = peek_draft(&target.item, |draft| {
        draft.found.as_ref().is_some_and(|found| *found != choices)
    });
    if is_old == Some(true) {
        fill(t, key, target, choices, None);
    }
}

/// Fills the picker of a kept song, and says so where what was picked is not among its matches.
/// `list` is the one that asked for them.
fn fill(
    t: Translator,
    key: String,
    target: &ImportTarget,
    choices: MatchChoices,
    list: Option<usize>,
) {
    let is_pick_gone = edit_draft(&target.item, |draft| {
        draft.fill(choices, &target.item, target.batch_label.as_deref())
    });
    if is_pick_gone {
        let place = (key, Asked::Import(target.item.clone()));
        if let Some(list) = list {
            ASKED_BY.write().insert(place.clone(), list);
        }
        (REFUSED.write()).insert(place, t.downloads_refused_match().to_string());
    }
}

/// Whether it was asked in a list that is still there, with the row or without it.
fn has_its_list(place: &AskedFor) -> bool {
    let asked_by = ASKED_BY.peek().get(place).copied();
    (LISTS.peek().iter()).any(|(list, rows)| {
        list_has(*rows, |rows| {
            asked_by == Some(*list) || has_key(rows, &place.0)
        })
    })
}

/// Whether the answer to it is read out in this list.
fn is_asked_in(list: usize, place: &AskedFor) -> bool {
    (ASKED_BY.read().get(place)).is_none_or(|asked| *asked == list)
}

/// Where a row stands. In another place it is built anew.
type Place = (String, TransferSection, bool, Option<String>);

fn place(row: &ListRow) -> Place {
    let import = row.import.as_ref().map(|import| import.item.clone());
    (row.key.clone(), row.section, row.main.is_some(), import)
}

/// The section whose heading is read next once the row with the focus left: where a song missed,
/// that one while another misses, else the one it went to. None where the list itself is.
fn heading_after(left: &Place, rows: &[ListRow]) -> Option<TransferSection> {
    let (key, section, ..) = left;
    let still_misses = rows.iter().find(|row| row.section == *section);
    (still_misses.or_else(|| rows.iter().find(|row| row.key == *key)))
        .map(|row| row.section)
        .filter(|_| *section == TransferSection::NeedsAttention)
}

/// Every list and every load of matches has a number of its own.
static NUMBERS: AtomicUsize = AtomicUsize::new(0);

fn new_number() -> usize {
    NUMBERS.fetch_add(1, Ordering::Relaxed)
}

/// Where the keyboard focus goes when what had it leaves the list.
enum FocusOn<'a> {
    List,
    Heading(TransferSection),
    Song(&'a str),
}

impl FocusOn<'_> {
    fn id(&self, list: usize) -> String {
        match self {
            Self::List => format!("transfers-{list}"),
            Self::Heading(section) => format!("transfers-{list}-{}", section_id(*section)),
            Self::Song(item) => format!("transfers-{list}-song-{item}"),
        }
    }

    /// Once it is drawn, and without scrolling to it: the listener may be reading elsewhere.
    fn take(&self, list: usize) {
        let id = serde_json::Value::from(self.id(list));
        document::eval(&format!(
            "requestAnimationFrame(() => document.getElementById({id})?.focus({{ preventScroll: true }}))"
        ));
    }
}

/// What the rows of one list share. A row in another place is built anew and goes on with it.
#[derive(Clone, Copy, PartialEq)]
struct Shared {
    /// Tells it from another list on the page.
    list: usize,
    /// The rows it shows.
    rows: CopyValue<Vec<ListRow>>,
    /// The rows whose songs are shown, by key.
    open: Signal<HashSet<String>>,
    /// Whose matches, or sources, are shown inside their card.
    panels: Signal<HashSet<String>>,
    /// Whose matches load, with the number of the load whose answer counts.
    loading: Signal<HashMap<String, usize>>,
    /// The kept imports whose matches were found once.
    drafted: Memo<HashMap<String, Shape>>,
    /// The downloads another import is kept for than the one that was chosen for. Its matches are
    /// still to be loaded.
    changed: Signal<HashSet<String>>,
    /// The row with the keyboard focus.
    focused: CopyValue<Option<Place>>,
    /// Asks something of the server for the row with this key.
    ask: Callback<(String, Asked, Request)>,
    /// None for a list that is in sight as long as it is there.
    is_shown: Option<Signal<bool>>,
}

/// Resolves to why the server refused, if it did.
pub type Request = Pin<Box<dyn Future<Output = Result<(), RefusedRequest>>>>;

/// The same in words alone.
pub type Answer = Pin<Box<dyn Future<Output = Result<(), String>>>>;

pub(crate) fn as_request(answer: Answer) -> Request {
    Box::pin(async move { answer.await.map_err(RefusedRequest::from) })
}

fn use_shared(is_shown: Option<Signal<bool>>) -> Shared {
    let list = use_hook(new_number);
    let rows = use_hook(|| {
        let rows = CopyValue::new(Vec::new());
        let mut lists = LISTS.write();
        lists.retain(|(_, rows)| rows.try_peek().is_ok());
        lists.push((list, rows));
        rows
    });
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
                        // Looking again without a choice takes none away.
                        edit_draft(item, |draft| draft.is_sent = draft.asked.is_some());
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
            let offers = |list| list_has(list, |rows| place.1.is_offered_by(&place.0, rows));
            let in_sight = is_shown.is_none_or(|shown| shown.try_peek().is_ok_and(|shown| *shown));
            if let Some(notices) = notices.filter(|_| !(in_sight && offers(rows))) {
                notices.show(reason.clone());
            }
            if LISTS.peek().iter().any(|(_, rows)| offers(*rows)) {
                REFUSED.write().insert(place, reason);
            }
        });
    });
    Shared {
        list,
        rows,
        open: use_signal(HashSet::new),
        panels,
        loading: use_signal(HashMap::new),
        drafted: use_memo(picker_shapes),
        changed,
        focused: use_hook(|| CopyValue::new(None)),
        ask,
        is_shown,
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
    let t = use_i18n();
    // The width of the list itself decides: the drawer is narrow on a wide screen.
    let mut wide = use_signal(|| None::<bool>);
    let shared = use_shared(is_shown);
    // The buttons that take rows off the list go with them.
    let asked = handlers.on_action;
    let on_action = use_callback(move |(key, action): (String, TransferAction)| {
        asked.call((key, action));
        if action == TransferAction::RemoveFromList {
            FocusOn::List.take(shared.list);
        }
    });
    let handlers = ListHandlers {
        on_action,
        ..handlers
    };
    let mut focused = shared.focused;
    let gone = (focused.peek().clone()).filter(|had| !rows.iter().any(|r| place(r) == *had));
    if let Some(left) = gone {
        focused.set(None);
        let next = heading_after(&left, &rows).map_or(FocusOn::List, FocusOn::Heading);
        next.take(shared.list);
    }
    let mut looks = use_hook(|| CopyValue::new(LooksSeen::default()));
    let mut rows = rows;
    if is_shown.is_none_or(|shown| shown()) {
        for row in &mut rows {
            match &mut row.check {
                Some(check) => {
                    let (offer, last, cut_short) = (Some(check.offer), check.last, check.cut_short);
                    check.ended = looks.write().see(&row.key, offer, last, cut_short);
                }
                None => _ = looks.write().see(&row.key, None, None, None),
            }
        }
    } else {
        looks.set(LooksSeen::default());
    }
    rows.sort_by_key(|row| row.section);
    let Shared {
        mut panels,
        loading,
        drafted,
        ..
    } = shared;
    let held = presses::use_held(
        &rows,
        &shared.open.read(),
        |row, song| {
            let told = RowTold::of(t, row, shared.list);
            match song {
                Some(song) => usize::from(told.of_song(song).is_some()),
                None => told.lines(),
            }
        },
        |row| {
            let kept = (row.import.as_ref()).filter(|kept| panels.read().contains(&kept.item))?;
            drafted.read().get(&kept.item).cloned()
        },
    );
    // A download that starts over starts without the reasons and the picks of the last one.
    let mut listed = shared.rows;
    use_effect(use_reactive((&rows,), move |(rows,)| {
        let (drafted, loading) = (drafted.read(), loading.read());
        // It stays while its row is not on the list.
        let is_over = |place: &AskedFor| {
            has_key(&rows, &place.0)
                && !(place.1.is_offered_by(&place.0, &rows) && has_its_list(place))
        };
        if REFUSED.peek().keys().any(is_over) {
            REFUSED.write().retain(|place, _| !is_over(place));
        }
        let over: Vec<_> = (ASKED_BY.peek().keys()).filter(|place| is_over(place)).cloned().collect();
        if !over.is_empty() {
            ASKED_BY.write().retain(|place, _| !over.contains(place));
        }
        let has_answered = |item: &str| rows.iter().any(|row| row.has_answered(item));
        // Another list can have dropped what was chosen.
        let has_no_matches =
            |item: &String| !drafted.contains_key(item) && !loading.contains_key(item);
        // A row that shows its sources has nothing to import. One that is only not on the list, as
        // while there is none, keeps what was chosen for it.
        let is_closed = |item: &String| {
            (rows.iter()).any(|row| match &row.import {
                Some(kept) if kept.item == *item => has_no_matches(item),
                _ => row.main != Some(TransferAction::PickSource) && row.has_moved_on(item),
            })
        };
        if panels.peek().iter().any(is_closed) {
            panels.write().retain(|item| !is_closed(item));
        }
        forget_drafts(|item, draft| {
            draft.is_sent && has_answered(item) || rows.iter().any(|row| row.needs_no_import(item))
        });
        listed.set(rows);
    }));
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
            id: FocusOn::List.id(shared.list),
            tabindex: "-1",
            "data-focus-list": "",
            onresize: move |e: Event<ResizeData>| {
                let width = e.get_border_box_size().map_or(0.0, |size| size.width);
                // Behind another tab it has none, and keeps the look it comes back with.
                if width > 0.0 && *wide.peek() != Some(width >= WIDE_LIST_PX) {
                    wide.set(Some(width >= WIDE_LIST_PX));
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
                    held: held.clone(),
                    on_clear: move |()| {
                        on_clear.call(());
                        FocusOn::List.take(shared.list);
                    },
                    clearing,
                }
            }
        }
    }
}

/// How it goes with a row by itself.
#[derive(Clone, Copy, PartialEq)]
struct Alone {
    /// Whether the server was asked to take it off its list.
    removing: bool,
    /// The seconds until its button works.
    not_before: Option<u64>,
    held: Option<&'static str>,
}

/// One row by itself, on a card of another kind.
#[component]
pub fn SingleRow(
    row: ListRow,
    wide: bool,
    handlers: ListHandlers,
    /// Takes it off its list. Resolves to why the server refused, if it did.
    remove: Callback<(), Request>,
    #[props(default)] removing: bool,
    /// The seconds until its button works.
    #[props(default)]
    not_before: Option<u64>,
    /// Why nothing about it can be changed now.
    #[props(default)]
    held: Option<&'static str>,
) -> Element {
    let shared = use_shared(None);
    let mut listed = shared.rows;
    if *listed.peek() != [row.clone()] {
        listed.set(vec![row.clone()]);
    }
    let target = row.import.clone();
    let on_action =
        use_callback(
            move |(key, action): (String, TransferAction)| match (action, &target) {
                (TransferAction::RemoveFromList, Some(target)) => {
                    let asked = Asked::Import(target.item.clone());
                    // Why it stays is not about a way to import it.
                    if peek_draft(&target.item, |draft| draft.asked.is_some()) == Some(true) {
                        edit_draft(&target.item, |draft| draft.asked = None);
                    }
                    let place = (key, asked);
                    forget(&place);
                    shared.ask.call((place.0, place.1, remove.call(())));
                }
                _ => handlers.on_action.call((key, action)),
            },
        );
    let handlers = ListHandlers {
        on_action,
        ..handlers
    };
    let alone = Alone {
        removing,
        not_before,
        held,
    };
    rsx! {
        Row { row, wide, handlers, shared, held: Held::default(), alone }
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
    held: Held,
    on_clear: EventHandler,
    clearing: bool,
) -> Element {
    let t = use_i18n();
    let why_held = use_held();
    let section = rows[0].section;
    let is_held = held.has(Spot::Heading(section));
    let title = section_title(t, section);
    let hint = match section {
        TransferSection::NeedsSource => Some(t.downloads_needs_source_hint().to_string()),
        TransferSection::NeedsMatch => Some(t.downloads_needs_match_hint().to_string()),
        TransferSection::NeedsAttention => {
            let missing = (rows.iter().filter_map(|row| row.check.as_ref())).map(|c| c.missing);
            let hint = match missing.sum::<usize>() {
                1 => t.downloads_song_not_listed_hint(),
                _ => t.downloads_songs_not_listed_hint(),
            };
            Some(hint.to_string())
        }
        TransferSection::Completed => Some(t.downloads_clear_history_hint().to_string()),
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
                div {
                    class: "flex items-center justify-between gap-[12px]",
                    class: if is_held { "{HELD}" },
                    onmousedown: move |e| keep_focus(is_held, e),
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
                                "text-[15px] font-semibold leading-[1.3] text-beet-text-primary outline-none"
                            } else {
                                "text-[18px] font-semibold tracking-[-0.015em] leading-[1.25] text-beet-text-primary outline-none"
                            },
                            id: FocusOn::Heading(section).id(shared.list),
                            tabindex: "-1",
                            "{title}"
                        }
                    }
                    if section == TransferSection::Completed {
                        button {
                            r#type: "button",
                            // The target is taller than the line it is on.
                            class: "-my-[12px] -mr-[8px] inline-flex items-center min-h-[44px] px-[8px] rounded-[8px] text-[13px] font-medium text-right text-beet-text-secondary hover:text-beet-text-primary transition-colors cursor-pointer disabled:opacity-50 disabled:cursor-wait",
                            class: if why_held.is_some() { "{HELD_LOOK}" },
                            disabled: clearing,
                            aria_disabled: why_held.is_some(),
                            title: why_held,
                            onclick: move |_| {
                                if why_held.is_none() {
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
                            held: held.clone(),
                        }
                    }
                }
            }
        }
    }
}

/// A press that does not count leaves the keyboard focus where it is.
fn keep_focus(is_held: bool, press: Event<MouseData>) {
    if is_held {
        press.prevent_default();
    }
}

#[component]
fn Row(
    row: ListRow,
    wide: bool,
    handlers: ListHandlers,
    shared: Shared,
    held: Held,
    /// None in a list.
    #[props(default)]
    alone: Option<Alone>,
) -> Element {
    use TransferAction as Action;
    let t = use_i18n();
    let (of_list, list_held) = (use_freshness(), use_held());
    // The card around a row by itself has a connection of its own.
    let (freshness, why_held) = match alone {
        Some(Alone { held: None, .. }) => (Freshness::Live, None),
        Some(Alone { held, .. }) => (Freshness::Stale, held),
        None => (of_list, list_held.filter(|_| !row.is_own)),
    };
    let AskedHere(mut asked_here) = use_context_provider(|| AskedHere(CopyValue::new(false)));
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
        asked_here.set(true);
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
            fill(t, place.0, &target, choices, Some(shared.list));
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
        let Some(target) = target.clone().filter(|_| !is_busy && why_held.is_none()) else {
            return;
        };
        loading.write().remove(&target.item);
        asked_here.set(true);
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
        let Some(stop) = (handlers.stop).filter(|_| !items.is_empty() && why_held.is_none()) else {
            return;
        };
        forget(&(key.clone(), Asked::Stop));
        STOPPING.write().extend(items.iter().cloned());
        asked_here.set(true);
        let answer = stop.call(items.clone());
        let request = Box::pin(async move {
            let answer = answer.await;
            STOPPING.write().retain(|item| !items.contains(item));
            answer.map_err(RefusedRequest::from)
        });
        shared.ask.call((key.clone(), Asked::Stop, request));
    });
    let (key, to_check) = (row.key.clone(), row.check.clone());
    let check = use_callback(move |()| {
        let Some((check, asked)) = handlers.check.zip(to_check.clone()) else {
            return;
        };
        if asked.offer == CheckOffer::Ready {
            asked_here.set(true);
            forget(&(key.clone(), Asked::Check));
            let request = as_request(check.call(asked.items));
            shared.ask.call((key.clone(), Asked::Check, request));
        }
    });
    let (key, target) = (row.key.clone(), row.import.clone());
    let (stoppable, own_panel) = (row.stoppable.clone(), panel.clone());
    let act = use_callback(move |action: TransferAction| match (action, &target) {
        _ if why_held.is_some() && !freshness.allows(action) => {}
        (Action::ChooseMatch | Action::EditTags, Some(target)) => load.call(target.clone()),
        (Action::TryAgain | Action::MatchAgain, Some(_)) => import.call(ImportChoice::Auto),
        (Action::CurrentTags, Some(_)) => import.call(ImportChoice::AsIs),
        (Action::StopDownloads, _) => stop.call(stoppable.clone()),
        (Action::CheckLibrary, _) => check.call(()),
        (Action::PickSource, _) if handlers.sources.is_some() => {
            panels.write().insert(own_panel.clone());
        }
        _ => handlers.on_action.call((key.clone(), action)),
    });
    let act_on_song = use_callback(
        move |(song, action): (SongRow, TransferAction)| match action {
            _ if why_held.is_some() && !freshness.allows(action) => {}
            Action::CheckLibrary => check.call(()),
            Action::TryAgain if song.busy => {}
            Action::TryAgain => {
                let place = (song.key, Asked::Import(song.item.clone()));
                forget(&place);
                let request = handlers.import.call((song.item, ImportChoice::Auto));
                shared.ask.call((place.0, place.1, request));
            }
            action => handlers.on_action.call((song.key, action)),
        },
    );

    // While its matches load or show, the button is about them.
    let main = match row.main {
        Some(_) if row.import.is_some() && (is_loading || is_open) => Some(Action::ChooseMatch),
        main => main,
    };
    let mut menu = row.menu.clone();
    menu.retain(|action| Some(*action) != main);
    let button = main.zip(row.main).map(|(action, own)| {
        let has_panel = match action {
            Action::ChooseMatch | Action::EditTags => true,
            Action::PickSource => handlers.sources.is_some(),
            _ => false,
        };
        let (word, own_key) = (action_label(t, own), row.key.clone());
        let (finding, importing) = (t.downloads_finding_matches(), t.downloads_importing());
        let checking = t.downloads_checking_library();
        let is_checking = (row.check.as_ref()).is_some_and(|check| check.offer.is_on_its_way());
        let leaving = alone.map(|_| t.downloads_dismiss());
        let (waits, open_word) = match own {
            Action::CheckLibrary => (vec![checking], None),
            _ if row.import.is_some() => (
                [finding, importing].into_iter().chain(leaving).collect(),
                Some(t.downloads_hide_matches()),
            ),
            Action::TryAgain | Action::PickSource => (vec![word], has_panel.then_some(word)),
            _ => (vec![], None),
        };
        rsx! {
            MainButton {
                word,
                waits,
                // What is open can be hidden also while it is imported or loads again.
                waiting: match row.import {
                    _ if own == Action::CheckLibrary => is_checking.then_some(checking),
                    Some(_) if alone.is_some_and(|alone| alone.removing) => leaving,
                    Some(_) if is_open => None,
                    Some(_) if is_busy => Some(importing),
                    Some(_) if is_loading => Some(finding),
                    None if is_busy => Some(word),
                    _ => None,
                },
                open_word,
                gold: !is_open
                    && matches!(
                        own,
                        Action::ChooseMatch | Action::EditTags | Action::PickSource | Action::CheckLibrary
                    ),
                wide,
                held: why_held.filter(|_| !(is_open && has_panel)),
                expanded: has_panel.then_some(is_open),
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
    let doing = match &row.import {
        Some(kept) if is_busy => {
            let place = (row.key.clone(), Asked::Import(kept.item.clone()));
            is_asked_in(shared.list, &place).then(|| t.downloads_importing())
        }
        Some(_) if is_loading => Some(t.downloads_finding_matches()),
        _ => None,
    };
    let told = RowTold::of(t, &row, shared.list);
    // While the picker is open, an answer to what was asked in it stands in it.
    let picker = row.import.clone().filter(|_| is_open);
    let (mut below, mut in_picker, mut reload) = (None, None, None);
    let (not_found, not_imported) = (told.not_found.clone(), told.not_imported.clone());
    match picker.clone() {
        Some(target) => {
            let asked_inside = peek_draft(&target.item, |draft| draft.asked.is_some());
            reload = not_found.map(|reason| Reload {
                reason,
                loading: is_loading,
                on_again: Callback::new(move |()| load.call(target.clone())),
            });
            match asked_inside {
                Some(true) => in_picker = not_imported,
                _ => below = not_imported,
            }
        }
        None => below = not_imported.or(not_found),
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
    // How far it is came over the connection, whoever asked for it.
    let is_old = why_held.is_some() || freshness.is_reconnecting() || freshness == Freshness::Off;
    let is_moving = row.section == TransferSection::InProgress || !row.stoppable.is_empty();
    let note_tone = match is_moving && is_old {
        true => "text-beet-text-secondary",
        false => "text-beet-text-primary",
    };
    let is_stopping = |item: &String| STOPPING.read().contains(item);
    let stops_all = !row.stoppable.is_empty() && row.stoppable.iter().all(is_stopping);
    let room = use_end_room(ROW_TEXT_PX);
    let end = match row.end {
        RowEnd::InLibrary => Some((t.downloads_state_in_library(), EndMark::Check)),
        RowEnd::AlreadyInLibrary => Some((t.downloads_state_already_in_library(), EndMark::Check)),
        RowEnd::Imported => Some((t.downloads_state_imported(), EndMark::None)),
        _ => None,
    };
    let lead = rsx! {
        span { class: "w-[44px] h-[44px] shrink-0 rounded-[8px] bg-beet-surface-high inline-flex items-center justify-center text-beet-text-secondary",
            if has_songs || row.is_album {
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
                                    "\u{a0}· "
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
                    if let Some(other) = &row.other_note {
                        ChangingWords {
                            words: vec![other.clone()],
                            showing: row.note.join(" · "),
                            align: "justify-items-start",
                        }
                    } else {
                        FactLine { facts: row.note.clone() }
                    }
                }
            }
            if let Some((words, mark)) = end.filter(|_| !(room.fits)()) {
                span { class: "block text-[13px] leading-[1.5] {mark.tone_below()}", "{words}" }
            }
        }
    };
    let lead_class =
        "grow shrink basis-[160px] min-w-0 flex items-center gap-[12px] text-left rounded-[8px]";
    // What is seen ends as far from the right edge of the card as it starts from the left one, and
    // so do the lines between the rows.
    let margins = if wide { "mx-[16px]" } else { "mx-[14px]" };
    let (mut focused, stands) = (shared.focused, place(&row));
    let is_held = held.has(Spot::Row(row.key.clone()));
    rsx! {
        div {
            role: "group",
            aria_label: "{row.title}",
            "data-testid": "transfer-row",
            "data-focus-row": "",
            class: "py-[14px] {margins}",
            class: if is_held { "{HELD}" },
            onmousedown: move |e| keep_focus(is_held, e),
            onfocusin: move |_| focused.set(Some(stands.clone())),
            onfocusout: move |_| focused.set(None),
            if row.import.is_some() {
                ReadOut { doing }
            }
            div {
                class: "flex items-center gap-x-[12px]",
                // In a narrow list the button goes below.
                class: if row.main.is_some() { "flex-wrap" },
                div {
                    class: "relative grow shrink basis-0 min-w-0 flex items-center gap-[12px]",
                    onresize: move |e| measure(room.line, e),
                    if has_songs {
                        button {
                            r#type: "button",
                            class: "{lead_class} cursor-pointer",
                            aria_expanded: songs_open,
                            onclick: toggle_songs,
                            {lead}
                        }
                    } else if row.opens_details {
                        button {
                            r#type: "button",
                            class: "{lead_class} cursor-pointer",
                            aria_haspopup: "dialog",
                            onclick: move |_| act.call(Action::Details),
                            {lead}
                        }
                    } else {
                        div { class: lead_class, {lead} }
                    }
                    if let Some((label, mark)) = end {
                        EndWords { label, mark, room }
                    }
                }
                if let Some(seconds) = alone.and_then(|alone| alone.not_before).filter(|_| !is_open) {
                    NotYet { seconds, wide }
                } else {
                    {button}
                }
                match row.end {
                    RowEnd::None => rsx! {},
                    RowEnd::Stop(percent) => rsx! {
                        StopButton {
                            percent,
                            label: format!(
                                "{}: {}",
                                if has_songs { t.downloads_cancel_album() } else { t.downloads_cancel_download() },
                                row.title,
                            ),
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
                    RowEnd::Over(label) => rsx! {
                        span { class: "shrink-0 text-[13px] text-beet-text-secondary", "{label}" }
                    },
                    RowEnd::InLibrary | RowEnd::AlreadyInLibrary | RowEnd::Imported => rsx! {},
                }
                RowMenu {
                    title: row.title.clone(),
                    artist: row.artist.clone(),
                    actions: menu,
                    is_held,
                    is_shown: shared.is_shown,
                    held: asked_already(stops_all, is_busy),
                    why_held,
                    on_action: act,
                }
            }
            div { class: if wide { "pl-[56px]" } else { "" },
                PickerNotice { reason: told.not_stopped.clone() }
                PickerNotice { reason: below.clone() }
                if told.looks_here {
                    PickerNotice {
                        quiet: told.under_button().is_some_and(|told| told.quiet),
                        reason: told.under_button().map(|told| Reason {
                            text: told.text.clone(),
                            is_read_out: is_asked_in(shared.list, &(row.key.clone(), Asked::Check)),
                        }),
                    }
                } else if row.check.is_some() {
                    // Each song that misses shows it, and one look was for all of them.
                    span { class: "sr-only", role: "status", aria_live: "polite",
                        if let Some(looked) = &told.looked { "{looked.text}" }
                    }
                }
            }
            if let Some(ImportTarget { item, .. }) = picker {
                PickerBody {
                    key: "{item}",
                    item,
                    busy: is_busy,
                    held_back: why_held.is_some(),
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
                ul { class: "mt-[14px] -mb-[14px] py-[4px] border-t border-beet-border-subtle",
                    for song in row.songs.iter().cloned() {
                        Song {
                            key: "{song.item}",
                            stopping: is_stopping(&song.item),
                            told: told.of_song(&song),
                            is_held: held.has(Spot::Song(song.item.clone())),
                            why_held,
                            is_shown: shared.is_shown,
                            list: shared.list,
                            song,
                            on_stop: move |item| stop.call(vec![item]),
                            on_action: act_on_song,
                        }
                    }
                }
            }
        }
    }
}

/// What the server was asked for already.
fn asked_already(stops_all: bool, is_importing: bool) -> Vec<TransferAction> {
    use TransferAction as Action;
    let mut asked = Vec::new();
    if stops_all {
        asked.push(Action::StopDownloads);
    }
    if is_importing {
        asked.extend([
            Action::TryAgain,
            Action::MatchAgain,
            Action::ChooseMatch,
            Action::EditTags,
            Action::CurrentTags,
        ]);
    }
    asked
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

/// Everything a button says in turn lies in this cell of its grid.
const CELL: &str = "col-start-1 row-start-1 place-items-center";

/// All that the main buttons of a list say, alone and beside an icon, unseen. Buttons with it in
/// their grid are as wide as the longest of it, so that they all start on one line.
#[component]
pub fn MainButtonRoom() -> Element {
    use TransferAction as Action;
    let t = use_i18n();
    let alone = [
        Action::ChooseMatch,
        Action::CheckLibrary,
        Action::RemoveFromList,
    ];
    let beside_icon = [
        action_label(t, Action::TryAgain),
        action_label(t, Action::PickSource),
        t.downloads_finding_matches(),
        t.downloads_importing(),
        t.downloads_checking_library(),
        t.downloads_hide_matches(),
    ];
    let alone = alone.map(|action| action_label(t, action).to_string());
    rsx! {
        ChangingWords { words: alone.to_vec(), showing: "", align: CELL }
        for word in beside_icon {
            ChangingWords { words: vec![], working: word, showing: "", align: CELL }
        }
    }
}

/// Stands where the main button comes back.
#[component]
fn NotYet(seconds: u64, wide: bool) -> Element {
    let t = use_i18n();
    rsx! {
        button {
            r#type: "button",
            class: "min-h-[44px] px-5 rounded-full border border-transparent bg-beet-surface-high text-[14px] font-semibold text-beet-text-tertiary tabular-nums cursor-default",
            class: if wide { "shrink-0" } else { "order-last basis-full mt-[14px]" },
            aria_disabled: "true",
            span { class: "grid",
                span { class: "{CELL}", "{t.downloads_try_again_in(seconds)}" }
                if wide {
                    MainButtonRoom {}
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
    onmounted: EventHandler<Rc<MountedData>>,
    onclick: EventHandler,
) -> Element {
    // Both have a border, so that they are of one size.
    let (variant, border) = match gold {
        true => (ButtonVariant::Gold, "border border-transparent"),
        false => (ButtonVariant::Secondary, ""),
    };
    let busy = waiting.is_some();
    let held = held.filter(|_| !busy);
    let says_open = !busy && expanded == Some(true);
    let now = |word: &'static str, is_said: bool| if is_said { word } else { "" };
    // Hide matches and Try again stand in one place. A press right after the words changed was
    // meant for the ones before.
    let mut place = use_press_place();
    let says = (word, waiting, expanded);
    let mut said = use_hook(|| CopyValue::new(says));
    if said.replace(says) != says {
        place.press();
    }
    rsx! {
        button {
            r#type: "button",
            class: format!(
                "{} {border} font-semibold {} {}",
                button_classes(variant, ButtonSize::Lg, ButtonShape::Pill),
                if wide { "shrink-0" } else { "order-last basis-full mt-[14px]" },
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
            onmounted: move |e| onmounted.call(e.data()),
            onclick: move |_| {
                if place.press() && !busy && held.is_none() {
                    onclick.call(());
                }
            },
            // Everything it can say lies in one cell, so its size never changes.
            span { class: "grid",
                if wide {
                    MainButtonRoom {}
                }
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

/// What stands before the words at the end of a row or a song.
#[derive(Debug, Clone, Copy, PartialEq)]
enum EndMark {
    None,
    /// The library has it.
    Check,
    Alert,
}

impl EndMark {
    /// The tone of the words under the title, where the mark stays behind.
    fn tone_below(self) -> &'static str {
        match self {
            Self::None => "text-beet-text-secondary",
            Self::Check => "text-beet-text-primary",
            Self::Alert => "text-beet-crimson-text",
        }
    }
}

/// What a row and a song keep for their text before `EndWords`, with the gap between them.
const ROW_TEXT_PX: f64 = 160.0 + 12.0;
const SONG_TEXT_PX: f64 = 128.0 + 12.0;

/// The room `EndWords` have on their line.
#[derive(Clone, Copy, PartialEq)]
struct EndRoom {
    /// How wide the line is that they share with the text.
    line: Signal<f64>,
    words: Signal<f64>,
    fits: Memo<bool>,
}

fn use_end_room(text: f64) -> EndRoom {
    let line = use_signal(|| f64::INFINITY);
    let words = use_signal(|| 0.0);
    EndRoom {
        line,
        words,
        // Sizes are rounded to fractions of a pixel.
        fits: use_memo(move || text + words() <= line() + 0.5),
    }
}

/// The desktop app hands the event on, and what is around it would take the width for its own.
fn measure(mut width: Signal<f64>, e: Event<ResizeData>) {
    e.stop_propagation();
    if let Ok(size) = e.get_border_box_size() {
        width.set(size.width);
    }
}

/// How a row or a song stands. The words give way before the text beside them does: only the mark
/// stays, and the words go under the title.
#[component]
fn EndWords(#[props(into)] label: String, mark: EndMark, room: EndRoom) -> Element {
    let fits = (room.fits)();
    let (tone, gap) = match mark {
        EndMark::None => ("min-w-0 text-beet-text-secondary", ""),
        EndMark::Check => ("min-w-[14px] text-beet-leaf-text", "gap-x-[8px]"),
        EndMark::Alert => ("min-w-[16px] text-beet-crimson-text", "gap-x-[6px]"),
    };
    let sign = || match mark {
        // The check ends 2 px inside its icon.
        EndMark::Check => rsx! {
            span { class: "-mr-[2px] h-[20px] inline-flex items-center", IconCheck { size: 16 } }
        },
        EndMark::Alert => rsx! {
            span { class: "h-[20px] inline-flex items-center", IconAlertCircle { size: 16 } }
        },
        // What the words wrap behind.
        EndMark::None => rsx! {
            span { class: "h-[20px]" }
        },
    };
    rsx! {
        // What it takes with its words, measured and never shown. They are not in the page twice.
        span { class: "absolute inset-x-0 top-0 h-0 overflow-hidden invisible", aria_hidden: "true",
            span {
                class: "w-max flex text-[13px] {gap}",
                onresize: move |e| measure(room.words, e),
                {sign()}
                span {
                    class: "whitespace-nowrap before:content-[attr(data-words)]",
                    "data-words": "{label}",
                }
            }
        }
        if fits || mark != EndMark::None {
            span {
                title: "{label}",
                // Until it is measured, words without room wrap into a line that is not shown.
                class: "shrink-[999] h-[20px] overflow-hidden text-[13px] leading-[20px] {tone}",
                span { class: "flex flex-wrap justify-end {gap}",
                    {sign()}
                    if fits {
                        span { class: "whitespace-nowrap", "{label}" }
                    }
                }
            }
        }
    }
}

/// What a card or a song says under itself of what was asked last.
#[derive(Debug, Clone, PartialEq)]
struct Told {
    text: String,
    /// Nothing went wrong.
    quiet: bool,
}

impl Told {
    fn reason(text: String) -> Self {
        Self { text, quiet: false }
    }

    fn look(t: Translator, end: LookEnd) -> Self {
        match end {
            LookEnd::NotThere => Self {
                text: t.downloads_still_not_listed().to_string(),
                quiet: true,
            },
            LookEnd::NoAnswer => Self::reason(t.downloads_library_no_answer().to_string()),
            LookEnd::Failed => Self::reason(t.errors_try_again().to_string()),
        }
    }
}

/// What a card says of what was asked of it last.
struct RowTold {
    /// Whether its own button looks for the songs that miss.
    looks_here: bool,
    /// How the last look for them went.
    looked: Option<Told>,
    not_stopped: Option<Reason>,
    /// Why its matches did not load.
    not_found: Option<Reason>,
    not_imported: Option<Reason>,
}

impl RowTold {
    fn of(t: Translator, row: &ListRow, list: usize) -> Self {
        let refused = |asked: Asked| {
            let is_offered = asked.is_offered(row);
            let place = (row.key.clone(), asked);
            let text = (REFUSED.read().get(&place).cloned()).filter(|_| is_offered)?;
            let is_read_out = is_asked_in(list, &place);
            Some(Reason { text, is_read_out })
        };
        let of_kept = |asked: fn(String) -> Asked| {
            (row.import.as_ref()).and_then(|kept| refused(asked(kept.item.clone())))
        };
        let check = (row.check.as_ref()).filter(|check| check.offer == CheckOffer::Ready);
        Self {
            looks_here: row.main == Some(TransferAction::CheckLibrary),
            looked: check.and_then(|check| match refused(Asked::Check) {
                Some(reason) => Some(Told::reason(reason.text)),
                None => check.ended.map(|end| Told::look(t, end)),
            }),
            not_stopped: refused(Asked::Stop),
            not_found: of_kept(Asked::Matches),
            not_imported: of_kept(Asked::Import),
        }
    }

    /// How many lines of the card say so, before those of its songs.
    fn lines(&self) -> usize {
        [&self.not_stopped, &self.not_found, &self.not_imported]
            .into_iter()
            .flatten()
            .count()
            + usize::from(self.under_button().is_some())
    }

    /// How the look went stands where it was asked for: here, or under each song it is about.
    fn under_button(&self) -> Option<&Told> {
        self.looked.as_ref().filter(|_| self.looks_here)
    }

    fn of_song(&self, song: &SongRow) -> Option<Told> {
        if song.menu.is_empty() {
            return None;
        }
        match song.status {
            SongStatus::NeedsAttention if !self.looks_here => self.looked.clone(),
            _ => {
                let place = (song.key.clone(), Asked::Import(song.item.clone()));
                REFUSED.read().get(&place).cloned().map(Told::reason)
            }
        }
    }
}

#[component]
fn Song(
    song: SongRow,
    list: usize,
    stopping: bool,
    is_held: bool,
    why_held: Option<&'static str>,
    is_shown: Option<Signal<bool>>,
    told: Option<Told>,
    on_stop: EventHandler<String>,
    on_action: Callback<(SongRow, TransferAction)>,
) -> Element {
    use TransferAction as Action;
    let t = use_i18n();
    let (label, percent) = match song.status {
        SongStatus::NeedsMatch => (t.downloads_state_needs_match().to_string(), None),
        _ if song.busy => (t.downloads_importing().to_string(), None),
        _ if song.checking => (t.downloads_checking_library().to_string(), None),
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
    let held = match (song.busy, song.checking) {
        (true, _) => vec![Action::TryAgain],
        (_, true) => vec![Action::CheckLibrary],
        _ => vec![],
    };
    let mark = match song.status {
        SongStatus::InLibrary | SongStatus::AlreadyInLibrary => EndMark::Check,
        SongStatus::Failed if !song.busy => EndMark::Alert,
        _ => EndMark::None,
    };
    let room = use_end_room(SONG_TEXT_PX);
    let is_missed = song.status == SongStatus::NeedsAttention;
    let (own, menu) = (song.clone(), song.menu);
    let SongRow { item, title, .. } = song;
    let own_id = FocusOn::Song(&item).id(list);
    let on_gone = {
        let item = item.clone();
        move |()| FocusOn::Song(&item).take(list)
    };
    rsx! {
        li {
            id: own_id,
            tabindex: "-1",
            class: "flex items-center gap-[12px] min-h-[52px] py-[4px] outline-none",
            class: if is_held { "{HELD}" },
            onmousedown: move |e| keep_focus(is_held, e),
            div {
                class: "relative grow shrink basis-0 min-w-0 flex items-center gap-[12px]",
                onresize: move |e| measure(room.line, e),
                span { class: "grow shrink basis-[128px] min-w-0 [overflow-wrap:anywhere]",
                    span { class: "block text-[14px] leading-snug text-beet-text-primary", "{title}" }
                    if !(room.fits)() {
                        span { class: "block text-[13px] leading-[1.5] {mark.tone_below()}", "{label}" }
                    }
                    if let Some(reason) = song.reason {
                        span { class: "block text-[13px] leading-[1.5] text-beet-text-secondary", "{reason}" }
                    }
                    if !menu.is_empty() {
                        SongNotice { told, said_by_card: is_missed }
                    }
                }
                EndWords { label, mark, room }
            }
            if let Some(percent) = percent {
                StopButton {
                    percent,
                    label: "{t.downloads_cancel_download()}: {title}",
                    busy: stopping,
                    onclick: move |()| on_stop.call(item.clone()),
                }
            }
            RowMenu {
                title,
                actions: menu,
                is_held,
                is_shown,
                held,
                why_held,
                on_action: move |action| on_action.call((own.clone(), action)),
                on_gone,
            }
        }
    }
}

/// It is there before it has text, so it is read out, unless its card says it for all its songs.
#[component]
fn SongNotice(told: Option<Told>, said_by_card: bool) -> Element {
    let class = match &told {
        Some(told) if told.quiet => "block text-[13px] leading-[1.5] text-beet-text-secondary",
        Some(_) => "block text-[13px] leading-[1.5] text-beet-crimson-text",
        None => "sr-only",
    };
    rsx! {
        span {
            class,
            role: (!said_by_card).then_some("status"),
            aria_live: (!said_by_card).then_some("polite"),
            if let Some(told) = told { "{told.text}" }
        }
    }
}

/// Nothing without actions, once it is closed.
#[component]
fn RowMenu(
    title: String,
    #[props(default)] artist: String,
    actions: Vec<TransferAction>,
    /// Its row cannot be pressed. The open menu stays in front, and takes the press for nothing.
    is_held: bool,
    is_shown: Option<Signal<bool>>,
    /// What the server was asked for already.
    held: Vec<TransferAction>,
    /// Why what changes something cannot be picked now.
    why_held: Option<&'static str>,
    on_action: Callback<TransferAction>,
    /// It left with the keyboard focus.
    on_gone: Option<EventHandler>,
) -> Element {
    let t = use_i18n();
    let mut open = use_signal(|| false);
    // It goes with its list.
    use_effect(move || {
        if is_shown.is_some_and(|shown| !shown()) {
            open.set(false);
        }
    });
    // The actions it was opened with.
    let mut opened = use_hook(|| CopyValue::new(None::<Vec<TransferAction>>));
    let mut focused = use_hook(|| CopyValue::new(false));
    if !open() {
        opened.set(None);
    } else if opened.peek().is_none() {
        opened.set(Some(actions.clone()));
    }
    let entries = opened.peek().as_ref().map(|had| open_menu(had, &actions));
    if entries.is_none() && actions.is_empty() {
        if focused.replace(false) {
            if let Some(on_gone) = on_gone {
                on_gone.call(());
            }
        }
        return rsx! {};
    }
    rsx! {
        div {
            class: "shrink-0 inline-flex",
            onfocusin: move |_| focused.set(true),
            onfocusout: move |_| focused.set(false),
            StudioMenuButton {
                label: t.track_row_actions_for(&title),
                // The dots, not their target, end where the text of other rows does. The target ends
                // with the card, so the dots sit 1 px off its middle.
                class: "-ml-[12px] -mr-[14px] w-[44px] h-[44px] pl-[2px] rounded-full text-beet-text-secondary hover:text-beet-text-primary aria-expanded:text-beet-text-primary",
                title,
                subtitle: artist,
                open,
                for (nth , (action , is_offered)) in entries.into_iter().flatten().enumerate() {
                    // It is always the last one.
                    if action == TransferAction::Discard && nth > 0 {
                        StudioMenuDivider {}
                    }
                    RowMenuItem {
                        action,
                        is_held,
                        off: !is_offered || held.contains(&action),
                        why_held: why_held.filter(|_| !Freshness::Stale.allows(action)),
                        on_action,
                    }
                }
            }
        }
    }
}

#[component]
fn RowMenuItem(
    action: TransferAction,
    is_held: bool,
    /// It keeps its place, and the keyboard focus.
    off: bool,
    why_held: Option<&'static str>,
    on_action: Callback<TransferAction>,
) -> Element {
    let t = use_i18n();
    rsx! {
        StudioMenuItem {
            icon: action_icon(action),
            label: action_label(t, action),
            hint: action_hint(t, action).map(str::to_string),
            tone: if action == TransferAction::Discard { MenuTone::Danger } else { MenuTone::Plain },
            is_held,
            off: off || why_held.is_some(),
            title: why_held,
            on_pick: move |()| on_action.call(action),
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
    use shared::download::{
        DownloadProgress, DownloadState as State, IndexState, LibraryCheck, MatchChoices,
        MatchKind, SkipKind,
    };
    use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};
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
        static SCRIPTS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }

    /// A page that writes down what it is asked to run.
    struct Page;

    impl document::Document for Page {
        fn eval(&self, script: String) -> document::Eval {
            SCRIPTS.with(|scripts| scripts.borrow_mut().push(script));
            document::NoOpDocument.eval(String::new())
        }
    }

    /// What was asked to take the keyboard focus, all of it without scrolling.
    fn focused(page: &str) -> Vec<String> {
        SCRIPTS.with(|scripts| {
            (scripts.borrow_mut().drain(..))
                .filter(|script| script.contains("focus("))
                .map(|script| {
                    assert!(script.contains("preventScroll: true"), "{script}");
                    let id = script.split('"').nth(1).unwrap();
                    let its = after(page, &format!("id=\"{id}\""));
                    texts(&format!("<{its}"))[0].to_string()
                })
                .collect()
        })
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

    /// The same of another look at the library.
    fn looks(items: &[String], sent: bool) {
        for row in shown_rows().write().iter_mut() {
            if items.contains(&row.item) {
                row.check_sent = sent;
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
        SCRIPTS.take();
        let dom = VirtualDom::new_with_props(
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
                    check: Some(use_callback(|items: Vec<String>| {
                        ask(format!("check {}", items.join(" ")));
                        looks(&items, true);
                        Box::pin(async move {
                            answered().await;
                            looks(&items, false);
                            Err("Could not reach the server.".to_string())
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
                    .map(|card| transfer_row(Translator(Locale::En), card, use_freshness()))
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
        );
        dom.provide_root_context(std::rc::Rc::new(Page) as std::rc::Rc<dyn document::Document>);
        dom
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
            index: Some(IndexState::Listed),
            ..row.with_state(State::Imported)
        }
    }

    /// Imported, and not listed by the library the last time it was looked through.
    fn missed(row: DownloadProgress, check: Option<LibraryCheck>) -> DownloadProgress {
        DownloadProgress {
            job_id: Some("j1".into()),
            index: Some(IndexState::Failed(Failure::new(
                FailureCode::IndexNotFoundAfterScan,
                Stage::Index,
                RetryAdvice::SameSourceLater,
                "raw words",
            ))),
            library_check: check,
            ..row.with_state(State::Imported)
        }
    }

    fn missed_at(row: DownloadProgress, at: i64) -> DownloadProgress {
        missed(row, Some(LibraryCheck::Missed { at: Some(at) }))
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

    /// The text of the element whose opening tag `html` starts in.
    fn first_text(html: &str) -> &str {
        let (_, text) = html.split_once('>').unwrap();
        text.split('<').next().unwrap().trim()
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
        crate::settle_and_find(&mut dom, "click");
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

    #[test]
    fn an_open_menu_goes_with_its_list() {
        let (mut dom, clicks) = waiting(vec![kept(song("Unsure.flac", State::ImportSkipped))]);
        crate::click(&mut dom, clicks[1]);
        assert!(html(&dom).contains("role=\"menu\""), "{}", html(&dom));
        let [_, mut is_shown] = PAGE.with(|page| page.borrow().unwrap());
        for shown in [false, true] {
            dom.in_scope(ScopeId::ROOT, || is_shown.set(shown));
            crate::settle_and_find(&mut dom, "click");
            assert!(
                !html(&dom).contains("role=\"menu\""),
                "{shown} {}",
                html(&dom)
            );
        }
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

    #[test]
    fn a_reason_waits_while_its_download_is_not_on_the_list() {
        let waits = || vec![kept(song("Unsure.flac", State::ImportSkipped))];
        let (mut dom, clicks) = waiting(waits());
        import_as_is(&mut dom, &clicks);
        answer(&mut dom);
        change(&mut dom, vec![]);
        assert!(!html(&dom).contains("The files are gone."), "{}", html(&dom));
        change(&mut dom, waits());
        assert!(html(&dom).contains("The files are gone."), "{}", html(&dom));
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

    #[tokio::test]
    async fn a_song_that_ended_and_starts_again_has_no_reason_of_the_last_time() {
        const REASON: &str = "The source is busy.";
        let moves = || vec![song("Low Water.flac", State::InProgress)];
        let ended = || vec![song("Low Water.flac", State::Imported)];
        let is_told = |dom: &VirtualDom| {
            let page = html(dom);
            let (list, notice) = page.split_at(page.find("beet-notice").unwrap_or(page.len()));
            (list.contains(REASON), notice.contains(REASON))
        };

        let mut dom = list(moves());
        let ring = crate::listeners(&mut dom, "click")[0];
        crate::click(&mut dom, ring);
        assert_eq!(asked(), ["stop Low Water.flac"]);
        change(&mut dom, ended());
        answer(&mut dom);
        assert_eq!(is_told(&dom), (false, true), "{}", html(&dom));
        change(&mut dom, moves());
        assert_eq!(is_told(&dom), (false, true), "{}", html(&dom));

        // The list was left, and is opened again.
        let mut dom = list(moves());
        let ring = crate::listeners(&mut dom, "click")[0];
        crate::click(&mut dom, ring);
        answer(&mut dom);
        assert_eq!(is_told(&dom), (true, false), "{}", html(&dom));
        let [mut is_there, _] = PAGE.with(|page| page.borrow().unwrap());
        for there in [false, true] {
            dom.in_scope(ScopeId::ROOT, || is_there.set(there));
            crate::settle_and_find(&mut dom, "click");
        }
        assert_eq!(is_told(&dom), (false, false), "{}", html(&dom));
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
        let line = ["Hollow Pines\u{a0}·", "2 tracks", "LOSSY · YOUTUBE MUSIC"];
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
            page.contains("aria-label=\"Cancel album downloads: Night Garden\""),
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
            page.contains(">The download did not finish\u{a0}·</span> <span class=\"inline-block max-w-full\">2 still downloading<"),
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

    const NOT_THERE: &str = "Checked again. Not there yet.";
    const UNREACHABLE: &str = "Could not reach the server.";

    #[test]
    fn a_missed_song_is_looked_for_once_and_says_so_where_it_stands() {
        let lost = || song("Moth Lantern.flac", State::Queued);
        let (mut dom, clicks) = waiting(vec![missed_at(lost(), 5)]);
        let page = html(&dom);
        assert!(page.contains(">Needs attention</h3>"), "{page}");
        let hint = "This song was imported, but it hasn’t appeared in your library.";
        assert_eq!(page.matches(hint).count(), 1, "{page}");
        assert!(says(&page, "Check library again"), "{page}");
        assert!(page.contains("bg-beet-gold"), "{page}");
        assert_eq!(
            texts(after(&page, ">Moth Lantern<"))[0],
            "Check library again"
        );

        for _ in 0..2 {
            crate::click(&mut dom, clicks[0]);
        }
        assert_eq!(asked(), ["check Moth Lantern.flac"]);
        let is_checking = |dom: &VirtualDom| {
            let page = html(dom);
            assert!(page.contains(">Needs attention</h3>"), "{page}");
            assert!(page.contains("aria-busy=true"), "{page}");
            assert!(says(&page, "Checking library…"), "{page}");
        };
        is_checking(&dom);
        // The server took it on, and nothing moves. Another tap asks for nothing.
        let again = LibraryCheck::Again { last: Some(5) };
        change(&mut dom, vec![missed(lost(), Some(again))]);
        is_checking(&dom);
        crate::click(&mut dom, clicks[0]);
        assert_eq!(asked(), [] as [&str; 0]);

        change(&mut dom, vec![missed_at(lost(), 9)]);
        let page = html(&dom);
        assert!(says(&page, "Check library again"), "{page}");
        let told = after(&page, "text-beet-text-secondary break-words");
        assert_eq!(texts(told)[0], NOT_THERE, "{page}");

        // The next tap takes it away.
        crate::click_later(&mut dom, clicks[0]);
        assert_eq!(asked(), ["check Moth Lantern.flac"]);
        assert!(!html(&dom).contains(NOT_THERE));
        change(&mut dom, vec![listed(lost())]);
        let page = html(&dom);
        assert!(page.contains(">Completed</h3>"), "{page}");
        assert!(page.contains(">In library<"), "{page}");
        assert!(!page.contains("Needs attention"), "{page}");
    }

    #[test]
    fn a_look_the_server_did_not_take_on_leaves_the_button_and_the_reason() {
        let lost = || missed_at(song("Moth Lantern.flac", State::Queued), 5);
        let (mut dom, clicks) = waiting(vec![lost()]);
        crate::click(&mut dom, clicks[0]);
        answer(&mut dom);
        let page = html(&dom);
        assert!(says(&page, "Check library again"), "{page}");
        let told = after(&page, "text-beet-crimson-text break-words");
        assert_eq!(texts(told)[0], UNREACHABLE, "{page}");

        crate::click_later(&mut dom, clicks[0]);
        assert!(!html(&dom).contains(UNREACHABLE));
        for (code, words) in [
            (
                FailureCode::NavidromeUnreachable,
                "Your library didn’t answer. Try again later.",
            ),
            (FailureCode::ScanFailed, "Something went wrong. Try again."),
        ] {
            let again = LibraryCheck::Again { last: Some(5) };
            change(&mut dom, vec![missed(lost(), Some(again))]);
            let why = Failure::new(
                code,
                Stage::Index,
                RetryAdvice::SameSourceLater,
                "raw words",
            );
            change(
                &mut dom,
                vec![DownloadProgress {
                    index: Some(IndexState::Failed(why)),
                    ..lost()
                }],
            );
            let page = html(&dom);
            let told = after(&page, "text-beet-crimson-text break-words");
            assert_eq!(texts(told)[0], words, "{page}");
        }
    }

    #[test]
    fn how_a_look_ended_is_forgotten_once_the_list_is_opened_anew() {
        let lost = |check| missed(song("Moth Lantern.flac", State::Queued), Some(check));
        let mut dom = list(vec![lost(LibraryCheck::Again { last: None })]);
        dom.rebuild_in_place();
        change(&mut dom, vec![lost(LibraryCheck::Missed { at: Some(9) })]);
        assert!(html(&dom).contains(NOT_THERE));
        let mut is_shown = PAGE.with(|page| page.borrow().unwrap())[1];
        for shown in [false, true] {
            dom.in_scope(ScopeId::ROOT, || is_shown.set(shown));
            crate::settle_and_find(&mut dom, "click");
            assert!(!html(&dom).contains(NOT_THERE), "{shown}");
        }
    }

    #[test]
    fn nothing_offers_a_look_the_server_cannot_do() {
        for (check, why) in [
            (None, "Update Soulbeet on your server to check again."),
            (
                Some(LibraryCheck::Gone),
                "Soulbeet can’t check this song any more. Look for it in your library.",
            ),
        ] {
            let mut dom = list(vec![missed(
                song("Moth Lantern.flac", State::Queued),
                check,
            )]);
            let clicks = crate::listeners(&mut dom, "click");
            let page = html(&dom);
            assert!(page.contains(">Needs attention</h3>"), "{page}");
            assert!(page.contains(why), "{page}");
            assert!(!page.contains("Check library again"), "{page}");
            // Only its dots are left.
            assert_eq!(clicks.len(), 1, "{page}");
            crate::click(&mut dom, clicks[0]);
            let page = html(&dom);
            let menu = texts(after(&page, "role=\"menu\""));
            assert_eq!(menu, ["Details", "Remove from list"], "{page}");
        }
    }

    /// An album with songs in every place, and what can be clicked in it once it is open.
    fn mixed() -> (VirtualDom, Vec<ElementId>, Vec<ElementId>) {
        let (mut dom, clicks) = waiting(vec![
            listed(track("Night Garden/01 Cold Frame.flac", State::Queued)),
            missed_at(track("Night Garden/02 Moth Lantern.flac", State::Queued), 5),
            DownloadProgress {
                index: Some(IndexState::Waiting),
                ..track("Night Garden/03 Greenhouse Radio.flac", State::Imported)
            },
            DownloadProgress {
                skip: Some(SkipKind::AlreadyInLibrary),
                ..track("Night Garden/04 Wisteria.flac", State::ImportSkipped)
            },
            kept(track(
                "Night Garden/05 Low Lamps.flac",
                State::Failed("beets exited".into()),
            )),
            missed_at(track("Night Garden/06 Fernlight.flac", State::Queued), 7),
        ]);
        let songs = crate::click_and_find(&mut dom, clicks[2], "click");
        (dom, clicks, songs)
    }

    #[test]
    fn an_album_has_one_button_for_all_that_misses_and_a_word_for_every_song() {
        let (mut dom, clicks, _) = mixed();
        let page = html(&dom);
        let hint = "These songs were imported, but they haven’t appeared in your library.";
        assert_eq!(page.matches(hint).count(), 1, "{page}");
        for part in [
            ">2 need attention\u{a0}·<",
            ">2 already in your library\u{a0}·<",
            ">1 adding\u{a0}·<",
            ">1 failed<",
        ] {
            assert!(page.contains(part), "{part} in {page}");
        }
        assert_eq!(
            texts(after(&page, "<ul")),
            [
                "Cold Frame",
                "In library",
                "Moth Lantern",
                "Needs attention",
                "Greenhouse Radio",
                "Adding to library",
                "Wisteria",
                "Already in library",
                "Low Lamps",
                "Could not be added to your library",
                "Failed",
                "Fernlight",
                "Needs attention",
            ]
        );
        crate::click(&mut dom, clicks[0]);
        assert_eq!(
            asked(),
            ["check Night Garden/02 Moth Lantern.flac Night Garden/06 Fernlight.flac"]
        );
        let page = html(&dom);
        let songs = texts(after(&page, "<ul")).join(" ");
        assert_eq!(songs.matches("Checking library…").count(), 2, "{page}");
    }

    #[test]
    fn a_song_that_failed_beside_a_missed_one_goes_on_from_its_own_dots() {
        let (mut dom, _, songs) = mixed();
        // Every other song is what the button of the album is about, or needs nothing.
        assert_eq!(songs.len(), 1);
        let open = |dom: &mut VirtualDom| {
            let items = crate::click_and_find(dom, songs[0], "click");
            let menu = html(dom);
            let menu = after(&menu, "role=\"menu\"");
            assert_eq!(texts(menu)[..2], ["Try again", "Details"], "{menu}");
            items
        };
        // The first two are what is around the entries.
        let items = open(&mut dom);
        crate::click(&mut dom, items[3]);
        assert_eq!(asked(), ["Details item:Night Garden/05 Low Lamps.flac"]);
        for _ in 0..2 {
            let items = open(&mut dom);
            crate::click(&mut dom, items[2]);
        }
        assert_eq!(asked(), ["import Night Garden/05 Low Lamps.flac Auto"]);
        assert!(html(&dom).contains(">Importing…<"));
        answer(&mut dom);
        let page = html(&dom);
        let song = after(&page, ">Low Lamps<");
        assert_eq!(texts(song)[1], "The files are gone.", "{song}");
    }

    #[test]
    fn a_missed_song_behind_one_that_needs_a_match_is_looked_for_from_its_own_dots() {
        let album = |check| {
            vec![
                kept(track(
                    "Night Garden/01 Cold Frame.flac",
                    State::ImportSkipped,
                )),
                missed(
                    track("Night Garden/02 Moth Lantern.flac", State::Queued),
                    Some(check),
                ),
            ]
        };
        let before = LibraryCheck::Missed { at: Some(5) };
        let (mut dom, clicks) = waiting(album(before));
        let page = html(&dom);
        assert!(page.contains(">Needs a match</h3>"), "{page}");
        assert!(page.contains(">1 needs attention<"), "{page}");
        let songs = crate::click_and_find(&mut dom, clicks[2], "click");
        assert_eq!(songs.len(), 1, "{}", html(&dom));
        let items = crate::click_and_find(&mut dom, songs[0], "click");
        let page = html(&dom);
        let menu = texts(after(&page, "role=\"menu\""));
        assert_eq!(menu[..2], ["Check library again", "Details"], "{page}");
        crate::click(&mut dom, items[2]);
        assert_eq!(asked(), ["check Night Garden/02 Moth Lantern.flac"]);
        let of_song = |dom: &VirtualDom| {
            let page = html(dom);
            let song = after(&page, ">Moth Lantern<");
            texts(song)
                .iter()
                .map(|text| text.to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(of_song(&dom), ["Checking library…"]);
        // The button of the album goes on with its match.
        assert!(says(&html(&dom), "Choose match"));

        change(&mut dom, album(LibraryCheck::Again { last: Some(5) }));
        change(&mut dom, album(LibraryCheck::Missed { at: Some(9) }));
        assert_eq!(of_song(&dom), [NOT_THERE, "Needs attention"]);
    }

    #[test]
    fn an_open_menu_keeps_its_entries_in_their_places() {
        let album = |second| {
            vec![
                missed_at(track("Night Garden/01 Cold Frame.flac", State::Queued), 5),
                track("Night Garden/02 Moth Lantern.flac", second),
            ]
        };
        /// Each entry of the open menu, with whether it is off.
        fn entries(dom: &VirtualDom) -> Vec<(String, bool)> {
            let page = html(dom);
            let menu = after(&page, "role=\"menu\"");
            (menu.split("<button").skip(1))
                .map(|entry| {
                    (
                        texts(entry)[0].to_string(),
                        entry.contains("aria-disabled=true"),
                    )
                })
                .collect()
        }
        let entry = |word: &str, off| (word.to_string(), off);
        let (mut dom, clicks) = waiting(album(State::InProgress));
        let items = crate::click_and_find(&mut dom, clicks[1], "click");
        let opened = [
            entry("Cancel album downloads", false),
            entry("Details", false),
        ];
        assert_eq!(entries(&dom), opened);

        change(&mut dom, album(State::Failed("offline".into())));
        let off = [
            entry("Cancel album downloads", true),
            entry("Details", false),
        ];
        assert_eq!(entries(&dom), off);
        crate::click(&mut dom, items[2]);
        assert!(asked().is_empty());
        crate::click(&mut dom, items[3]);
        assert_eq!(asked(), ["Details batch:b1"]);
        // Opened again, it offers what there is now.
        crate::click(&mut dom, clicks[1]);
        let now = [entry("Details", false), entry("Remove from list", false)];
        assert_eq!(entries(&dom), now);
    }

    #[test]
    fn the_words_at_the_end_of_a_row_go_below_its_name_where_they_have_no_room() {
        let owned = DownloadProgress {
            skip: Some(SkipKind::AlreadyInLibrary),
            ..song("Cinder Psalm.flac", State::ImportSkipped)
        };
        let unchecked = DownloadProgress {
            library_check: Some(LibraryCheck::NotNeeded),
            ..song("Night Swim.flac", State::Imported)
        };
        for (row, words, tone) in [
            (owned, "Already in library", "text-beet-text-primary"),
            (unchecked, "Imported", "text-beet-text-secondary"),
        ] {
            let mut dom = list(vec![row]);
            let [_, line, ends] = crate::listeners(&mut dom, "resize")[..] else {
                panic!("{}", html(&dom))
            };
            let said = |dom: &VirtualDom| {
                let page = html(dom);
                let below =
                    format!("<span class=\"block text-[13px] leading-[1.5] {tone}\">{words}<");
                let beside = format!("nowrap\">{words}<");
                (page.contains(&below), page.contains(&beside))
            };
            crate::resize(&mut dom, ends, 100.0);
            let room = ROW_TEXT_PX + 100.0;
            for (width, below) in [(room, false), (room - 1.0, true), (room, false)] {
                crate::resize(&mut dom, line, width);
                assert_eq!(
                    said(&dom),
                    (below, !below),
                    "{words} {width}: {}",
                    html(&dom)
                );
            }
        }
    }

    #[test]
    fn a_song_in_an_album_ends_as_a_row_of_its_own_does() {
        let owned = |row: DownloadProgress| DownloadProgress {
            skip: Some(SkipKind::AlreadyInLibrary),
            ..row.with_state(State::ImportSkipped)
        };
        let mut dom = list(vec![owned(song("Wisteria.flac", State::Queued))]);
        dom.rebuild_in_place();
        let page = html(&dom);
        let of_row = crate::opening_tag(&page, "title=\"Already in library\"").to_string();
        let (mut dom, clicks) = waiting(vec![
            owned(track("Night Garden/01 Wisteria.flac", State::Queued)),
            missed_at(track("Night Garden/02 Moth Lantern.flac", State::Queued), 5),
        ]);
        let ends = crate::click_and_find(&mut dom, clicks[2], "resize");
        let page = html(&dom);
        let songs = after(&page, "<ul");
        assert_eq!(
            crate::opening_tag(songs, "title=\"Already in library\""),
            of_row
        );
        // Without the room the words go under the title and never break inside one of them.
        let [_, _, line, words] = ends[..] else {
            panic!("{page}")
        };
        crate::resize(&mut dom, words, 100.0);
        crate::resize(&mut dom, line, SONG_TEXT_PX + 90.0);
        let page = html(&dom);
        let song = after(&page, ">Moth Lantern<");
        let below = "<span class=\"block text-[13px] leading-[1.5] text-beet-text-secondary\">Needs attention<";
        assert!(song.contains(below), "{song}");
        assert_eq!(page.matches(below).count(), 1, "{page}");
    }

    #[test]
    fn one_look_for_the_songs_of_an_album_is_read_out_once() {
        let album = |check: LibraryCheck| {
            let missing = ["02 Moth Lantern", "03 Wisteria"].map(|name| {
                let item = format!("Night Garden/{name}.flac");
                missed(track(&item, State::Queued), Some(check))
            });
            let unsure = track("Night Garden/01 Cold Frame.flac", State::ImportSkipped);
            [&[kept(unsure)], &missing[..]].concat()
        };
        let (mut dom, clicks) = waiting(album(LibraryCheck::Missed { at: Some(5) }));
        crate::click(&mut dom, clicks[2]);
        change(&mut dom, album(LibraryCheck::Again { last: Some(5) }));
        change(&mut dom, album(LibraryCheck::Missed { at: Some(9) }));
        let page = html(&dom);
        assert_eq!(page.matches(NOT_THERE).count(), 3, "{page}");
        let spoken = (page.match_indices("role=\"status\""))
            .filter(|(at, _)| first_text(&page[*at..]) == NOT_THERE);
        assert_eq!(spoken.count(), 1, "{page}");
    }

    #[test]
    fn what_takes_the_focus_after_a_row_or_its_dots_left_does_not_scroll() {
        // The dots of a song leave with what they were for.
        let album = |second: DownloadProgress| {
            vec![
                missed_at(track("Night Garden/01 Cold Frame.flac", State::Queued), 5),
                second,
            ]
        };
        let failed = || {
            let row = track("Night Garden/02 Moth Lantern.flac", State::Queued);
            kept(row.with_state(State::Failed("offline".into())))
        };
        let found = || listed(track("Night Garden/02 Moth Lantern.flac", State::Queued));
        for has_focus in [false, true] {
            let (mut dom, clicks) = waiting(album(failed()));
            let dots = crate::click_and_find(&mut dom, clicks[2], "focusin")[0];
            focused(&html(&dom));
            if has_focus {
                crate::focus_in(&mut dom, dots);
            }
            change(&mut dom, album(found()));
            let song = if has_focus {
                &["Moth Lantern"][..]
            } else {
                &[]
            };
            assert_eq!(focused(&html(&dom)), song);
        }

        // The row leaves with its button.
        let lost = || song("Glass Meadow.flac", State::Queued);
        let mut dom = list(vec![missed_at(lost(), 5)]);
        let button = crate::listeners(&mut dom, "focusin")[0];
        crate::focus_in(&mut dom, button);
        change(&mut dom, vec![listed(lost())]);
        assert_eq!(focused(&html(&dom)), ["Completed"]);
    }

    #[test]
    fn the_focus_goes_to_a_heading_once_a_missed_song_is_found() {
        let rows = |downloads: &[DownloadProgress]| -> Vec<ListRow> {
            (transfer_cards(downloads).iter())
                .map(|card| transfer_row(Translator(Locale::En), card, Freshness::Live))
                .collect()
        };
        let [a, b] = ["a.flac", "b.flac"].map(|item| song(item, State::Queued));
        let before = rows(&[missed_at(a.clone(), 5)]);
        let left = place(&before[0]);
        let after = |downloads: &[DownloadProgress]| heading_after(&left, &rows(downloads));
        use TransferSection::*;
        assert_eq!(
            after(&[listed(a.clone()), missed_at(b.clone(), 5)]),
            Some(NeedsAttention)
        );
        assert_eq!(
            after(&[listed(a.clone()), listed(b.clone())]),
            Some(Completed)
        );
        assert_eq!(after(&[listed(b.clone())]), None);
        // Elsewhere the list itself takes it, as before.
        let undecided = rows(&[kept(song("a.flac", State::ImportSkipped))]);
        let left = place(&undecided[0]);
        assert_eq!(heading_after(&left, &rows(&[listed(a)])), None);
    }

    /// What stands in the list, from the top down, that pointer and finger pass over.
    fn held(dom: &VirtualDom) -> Vec<String> {
        let page = html(dom);
        (page.split('<'))
            .zip(1..)
            .filter(|(tag, _)| tag.contains("*]:pointer-events-none"))
            .map(|(_, nth)| {
                let inside: Vec<&str> = page.split('<').skip(nth).collect();
                texts(&format!("<{}", inside.join("<")))[0].to_string()
            })
            .collect()
    }

    #[tokio::test(start_paused = true)]
    async fn what_moved_cannot_be_pressed_for_half_a_second() {
        let passes = |ms| tokio::time::advance(std::time::Duration::from_millis(ms));
        let [a, b] = ["Cinder Psalm.flac", "Glass Meadow.flac"].map(|i| song(i, State::Queued));
        let loads = |percent| DownloadProgress {
            percent,
            ..song("Salt Choir.flac", State::InProgress)
        };
        let misses = |row: &DownloadProgress| missed_at(row.clone(), 5);
        let mut dom = list(vec![misses(&a), misses(&b), loads(10.0)]);
        let rows = crate::listeners(&mut dom, "mousedown");
        assert!(held(&dom).is_empty(), "{:?}", held(&dom));

        change(&mut dom, vec![misses(&a), listed(b.clone()), loads(10.0)]);
        // The song above it did not move.
        let below = ["In progress", "Salt Choir", "Completed", "Glass Meadow"];
        assert_eq!(held(&dom), below);
        // The keyboard focus stays where it is.
        let pressed: Vec<bool> = rows
            .iter()
            .map(|row| crate::press(&mut dom, *row))
            .collect();
        assert!(
            pressed.contains(&true) && pressed.contains(&false),
            "{pressed:?}"
        );

        // Progress moves nothing, and a second move does not end the first hold.
        passes(300).await;
        change(&mut dom, vec![misses(&a), listed(b.clone()), loads(40.0)]);
        assert_eq!(held(&dom), below);
        change(&mut dom, vec![misses(&a), listed(b.clone())]);
        assert_eq!(held(&dom), below[2..]);
        for (ms, still) in [(199, true), (300, true), (2, false)] {
            passes(ms).await;
            crate::settle_and_find(&mut dom, "click");
            let held = held(&dom);
            assert_eq!(held, if still { &below[2..] } else { &[] });
        }
        change(&mut dom, vec![misses(&a), listed(b)]);
        assert!(held(&dom).is_empty(), "{:?}", held(&dom));
    }

    #[tokio::test(start_paused = true)]
    async fn an_open_menu_stays_in_front_and_takes_no_press_while_its_row_is_held() {
        let album = || {
            vec![
                missed_at(track("Night Garden/01 Cold Frame.flac", State::Queued), 5),
                track("Night Garden/02 Moth Lantern.flac", State::InProgress),
            ]
        };
        let (mut dom, clicks) = waiting(album());
        crate::click(&mut dom, clicks[1]);
        let layers = |dom: &VirtualDom| {
            let page = html(dom);
            let has = |marker| {
                let tag = crate::opening_tag(&page, marker).to_string();
                (
                    tag.contains("pointer-events-auto"),
                    tag.contains("pointer-events-none"),
                )
            };
            (
                has("fixed inset-0"),
                has("data-menu-surface"),
                has("role=\"menuitem\"").1,
            )
        };
        let in_front = (true, false);
        // The surface takes presses as its layer does.
        let within = (false, false);
        assert_eq!(layers(&dom), (in_front, within, false));
        let above = missed_at(song("Cinder Psalm.flac", State::Queued), 5);
        change(&mut dom, [vec![above], album()].concat());
        assert_eq!(held(&dom), ["Cinder Psalm", "Night Garden"]);
        assert_eq!(layers(&dom), (in_front, within, true));
        tokio::time::advance(std::time::Duration::from_millis(501)).await;
        crate::settle_and_find(&mut dom, "click");
        assert_eq!(layers(&dom), (in_front, within, false));
    }

    #[tokio::test]
    async fn a_button_with_another_action_cannot_be_pressed_for_half_a_second() {
        let broken = song("Ash Window.flac", State::Failed("offline".into()));
        let mut dom = list(vec![kept(broken.clone())]);
        dom.rebuild_in_place();
        assert!(says(&html(&dom), "Try again"));
        change(&mut dom, vec![broken]);
        assert!(says(&html(&dom), "Remove from list"), "{}", html(&dom));
        assert_eq!(held(&dom), ["Ash Window"]);
    }

    #[tokio::test]
    async fn the_line_under_a_button_holds_what_it_moves() {
        let album = |check| {
            vec![
                missed(
                    track("Night Garden/01 Cold Frame.flac", State::Queued),
                    Some(check),
                ),
                track("Night Garden/02 Moth Lantern.flac", State::InProgress),
                missed_at(song("Paper Lanterns.flac", State::Queued), 5),
            ]
        };
        let (mut dom, _) = waiting(album(LibraryCheck::Missed { at: Some(5) }));
        change(&mut dom, album(LibraryCheck::Again { last: Some(5) }));
        change(&mut dom, album(LibraryCheck::Missed { at: Some(9) }));
        assert!(html(&dom).contains(NOT_THERE), "{}", html(&dom));
        // The album and its button stand where they stood.
        assert_eq!(held(&dom), ["Paper Lanterns"]);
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
            assert_eq!(page.contains("order-last basis-full"), !beside, "{page}");
            // Beside the text it is as wide as every other button of the list.
            for word in [
                "Pick source",
                "Try again",
                "Check library again",
                "Remove from list",
            ] {
                assert_eq!(page.contains(word), beside, "{word} in {page}");
                assert!(!says(&page, word), "{word} in {page}");
            }
        }
        // It is the same button all along, so it keeps the keyboard focus.
        crate::click(&mut dom, button);
        assert_eq!(asked(), ["matches Unsure.flac"]);
    }

    #[test]
    fn a_word_at_the_end_of_a_row_does_not_pass_for_the_width_of_the_list() {
        let mut dom = list(vec![listed(song("Listed.flac", State::Queued))]);
        let [observed, line, words] = crate::listeners(&mut dom, "resize")[..] else {
            panic!("{}", html(&dom))
        };
        crate::resize(&mut dom, observed, WIDE_LIST_PX);
        assert!(html(&dom).contains("py-[14px] mx-[16px]"));
        // The desktop app hands every event on to what is around it.
        for inside in [words, line] {
            crate::resize(&mut dom, inside, 90.0);
        }
        let page = html(&dom);
        assert!(page.contains("py-[14px] mx-[16px]"), "{page}");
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
            missed_at(track("03 Not there.flac", State::Imported), 100),
            song("Adding.flac", State::Importing),
            kept(song("Unsure.flac", State::ImportSkipped)),
            missed_at(song("Not there either.flac", State::Imported), 100),
            song("Broken.flac", State::Failed("timed out".into())),
            listed(song("Listed.flac", State::Imported)),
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
            "check Not there either.flac",
            "check 03 Not there.flac",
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
            is_album: false,
        };
        let handlers = ListHandlers {
            on_action: use_callback(|(key, action): (String, TransferAction)| {
                ask(format!("{action:?} {key}"));
            }),
            stop: None,
            check: None,
            load_choices: use_callback(|_| {
                Box::pin(async { Err(String::new()) })
                    as Pin<Box<dyn Future<Output = Result<MatchChoices, String>>>>
            }),
            import: use_callback(|_| {
                Box::pin(async { Ok(()) })
                    as Pin<Box<dyn Future<Output = Result<(), RefusedRequest>>>>
            }),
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
        let mut rows = every_row();
        rows.push(DownloadProgress {
            percent: 21.0,
            ..song("Moving.flac", State::InProgress)
        });
        let mut dom = list(rows);
        dom.rebuild_in_place();
        let live = html(&dom);
        becomes(&mut dom, Freshness::Stale);
        let old = html(&dom);
        let titles = |page: &str| page.matches("data-testid=\"transfer-row\"").count();
        assert_eq!(titles(&old), titles(&live));
        assert!(texts(&live).contains(&"Downloading 21%"), "{live}");
        assert!(texts(&old).contains(&"Last update · 21%"), "{old}");
        // The text of a row that does not move stays as strong as it was.
        for still in ["Organizing", "Last update · 21%"] {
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
    fn an_open_picker_keeps_what_was_chosen_and_imports_nothing_from_an_old_list() {
        let (mut dom, button, picker) = picked(vec![unsure()]);
        becomes(&mut dom, Freshness::Stale);
        for target in &picker {
            crate::click(&mut dom, *target);
        }
        assert_eq!(asked(), Vec::<String>::new());
        let page = html(&dom);
        assert!(says(&page, "Hide matches"), "{page}");
        assert_eq!(picks(&page), 1, "{page}");
        // What only hides something still works, and what would load it again does not.
        crate::click_later(&mut dom, button);
        assert!(says(&html(&dom), "Choose match"));
        crate::click_later(&mut dom, button);
        assert!(says(&html(&dom), "Choose match"));
        assert_eq!(asked(), Vec::<String>::new());

        let (mut dom, _, picker) = picked(vec![unsure()]);
        becomes(&mut dom, Freshness::Stale);
        becomes(&mut dom, Freshness::Live);
        for target in &picker {
            crate::click(&mut dom, *target);
        }
        assert_eq!(asked(), [PICKED]);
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
    fn matching_again_keeps_the_one_that_was_picked() {
        let (mut dom, clicks) = waiting(vec![unsure()]);
        dom.in_scope(ScopeId::ROOT, || {
            edit_draft("Unsure.flac", |draft| {
                draft.fill(editions(), "Unsure.flac", None);
                draft.picked = Some(editions().candidates[1].key());
            })
        });
        TAKES.set(true);
        let items = crate::click_and_find(&mut dom, clicks[1], "click");
        crate::click(&mut dom, items[2]);
        assert_eq!(asked(), ["import Unsure.flac Auto"]);
        answer(&mut dom);

        // It is as unsure as before.
        change(&mut dom, vec![song("Unsure.flac", State::Importing)]);
        let clicks = change(&mut dom, vec![unsure()]);
        CHOICES.set(Some(Ok(editions())));
        for button in clicks {
            crate::click_later(&mut dom, button);
            if html(&dom).contains("radiogroup") {
                break;
            }
        }
        assert_eq!(picks(&html(&dom)), 1, "{}", html(&dom));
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
            .map(|status| texts(&format!("<p {}", status.split("</p>").next().unwrap())).concat())
            .filter(|said| !said.is_empty())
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

    #[tokio::test]
    async fn a_button_under_matches_that_just_opened_does_not_import_yet() {
        CHOICES.set(Some(Ok(editions())));
        let mut dom = list(vec![
            unsure(),
            kept(failed(song("Zenith.flac", State::Queued))),
        ]);
        let choose = crate::listeners(&mut dom, "click")[1];
        assert!(held(&dom).is_empty(), "{:?}", held(&dom));
        crate::click(&mut dom, choose);
        assert!(html(&dom).contains("radiogroup"), "{}", html(&dom));
        assert_eq!(held(&dom), ["Failed", "Zenith"]);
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
        DownloadProgress {
            failure: Some(Failure::new(
                FailureCode::PeerOffline,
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
                "2 already in your library\u{a0}·",
                "1 still downloading\u{a0}·",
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
            ["RemoveFromList item:Night Garden/05 Last Frost.flac"]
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
}
