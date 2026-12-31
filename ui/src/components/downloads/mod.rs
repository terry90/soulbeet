use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;

use api::CancelDownloadRequest;
use dioxus::prelude::*;
use shared::download::{
    apply_check, apply_discard, begin_check, begin_import, clear_history, dismiss_rows,
    note_checks, undo_check, undo_import, DownloadProgress, DownloadState, ImportChoice,
    KeptImport, LibraryLookAnswer, MatchChoices, MAX_LIBRARY_LOOKS,
};
use shared::failure::Failure;
use shared::transfers::{
    can_stop, find_card, history_items, moved_row, transfer_cards, TransferCard, TransferRefusal,
};
pub use shared::transfers::{TransferAction, TransferSection};
use soulbeet_i18n::{use_i18n, Translator};

mod details;
mod diagnostics;
mod discard;
mod list;
mod picker;
mod presses;
mod rows;
mod status;
pub(crate) use details::{clock_time, tries_again_text};
pub use details::{DetailsDialog, LiveDetails, RowDetails, SourceFile};
pub use diagnostics::{DiagnosticsLoader, JobDiagnosticsPanel};
pub use discard::{
    read_discard, read_preview, DiscardAnswer, DiscardRequests, DiscardReview, DiscardTarget,
};
use list::ACCOUNT;
pub(crate) use list::{as_request, forget_song, refill, Answer, Request, WIDE_LIST_PX};
pub use list::{
    forget_transfers, CheckHandler, ImportHandler, ListHandlers, MainButtonRoom, RefusedRequest,
    SingleRow, StopHandler, TransferAccount, TransferList,
};
use picker::job_of;
pub use picker::{
    edit_draft as edit_match_draft, ChoicesLoader, MatchPicker, PickerBody, Reason, Reload,
};
pub use rows::{
    problem_text, refusal_text, transfer_row, AcquireStage, AcquireTransferRow, ImportTarget,
    ListRow, RowEnd,
};
pub use status::{
    use_freshness, use_held, use_list_title, use_outdated_page_provider,
    use_transfers_link_provider, Attempt, ListByItself, TransfersStatus, HELD_LOOK,
};

use crate::{
    button_classes, download_failure, friendly_error_in, Auth, ButtonShape, ButtonSize,
    ButtonVariant, IconArrowRight, IconDownload, IconX, Notices,
};

async fn call_with_auth<T>(
    auth: Option<Auth>,
    fut: impl Future<Output = Result<T, ServerFnError>>,
) -> Result<T, ServerFnError> {
    match auth {
        Some(auth) => auth.call(fut).await,
        None => fut.await,
    }
}

type Panel = Signal<HashMap<String, DownloadProgress>>;

/// The dialog over the list.
#[derive(Debug, Clone, PartialEq)]
enum OpenDialog {
    /// By the key of the row, or of a song of an album.
    Details(String),
    Discard(DiscardTarget),
}

/// A kept download to import again.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportRequest {
    pub item: String,
    pub choice: ImportChoice,
    /// The import whose matches were in front of the listener. None for what the row asks for.
    pub job: Option<String>,
}

type ImportRequester =
    Callback<ImportRequest, Pin<Box<dyn Future<Output = Result<(), RefusedRequest>>>>>;

/// What a list asks the server, in the way of its client.
#[derive(Clone, Copy, PartialEq)]
pub struct TransferRequests {
    pub stop: StopHandler,
    pub check: CheckHandler,
    pub load_choices: ChoicesLoader,
    pub import: ImportRequester,
    pub discard: DiscardRequests,
    /// Takes failures with nothing kept off the list.
    pub dismiss: Callback<Vec<String>>,
    /// Takes finished songs off the list.
    pub clear: Callback<Vec<String>>,
    /// None asks the server of the page.
    pub diagnostics: Option<DiagnosticsLoader>,
}

/// What the page does with an Instant Play request, by its key.
#[derive(Clone, Copy, Default, PartialEq)]
pub struct AcquireHandlers {
    pub on_pick_source: Option<EventHandler<String>>,
    pub on_retry: Option<EventHandler<String>>,
    pub on_dismiss: Option<EventHandler<String>>,
}

/// A list with what it needs around it, so the drawer and Activity stay the same.
#[derive(Clone, PartialEq)]
pub struct HostedList {
    cards: Memo<Vec<TransferCard>>,
    acquire_items: Vec<AcquireTransferRow>,
    handlers: ListHandlers,
    requests: TransferRequests,
    dialog: Signal<Option<OpenDialog>>,
}

impl HostedList {
    fn is_empty(&self) -> bool {
        self.acquire_items.is_empty() && self.cards.read().is_empty()
    }
}

pub fn use_hosted_list(
    cards: Memo<Vec<TransferCard>>,
    acquire_items: Vec<AcquireTransferRow>,
    acquire: AcquireHandlers,
    requests: TransferRequests,
) -> HostedList {
    let mut dialog = use_signal(|| None::<OpenDialog>);
    let asked = acquire_items.clone();
    let on_action = use_callback(move |(key, action): (String, TransferAction)| {
        if action == TransferAction::Details {
            dialog.set(Some(OpenDialog::Details(key)));
            return;
        }
        if let Some(item) = asked.iter().find(|item| item.list_key() == key) {
            let handler = match action {
                TransferAction::PickSource => acquire.on_pick_source,
                TransferAction::TryAgain => acquire.on_retry,
                TransferAction::RemoveFromList => acquire.on_dismiss,
                _ => None,
            };
            if let Some(handler) = handler {
                handler.call(item.key.clone());
                // The download behind it goes too, or it would come forward in its place.
                if let Some(card) = item.listed(&cards.peek()) {
                    requests.dismiss.call(card.removable());
                }
            }
            return;
        }
        let Some(card) = find_card(&cards.peek(), &key) else {
            return;
        };
        match action {
            TransferAction::RemoveFromList => requests.dismiss.call(card.removable()),
            TransferAction::Discard => dialog.set(card.kept().map(|row| {
                OpenDialog::Discard(DiscardTarget {
                    item: row.item.clone(),
                    title: card.title.clone(),
                })
            })),
            _ => {}
        }
    });
    let import = use_callback(move |(item, choice): (String, ImportChoice)| {
        let job = job_of(&item, &choice);
        requests.import.call(ImportRequest { item, choice, job })
    });
    HostedList {
        cards,
        acquire_items,
        handlers: ListHandlers {
            on_action,
            stop: Some(requests.stop),
            check: Some(requests.check),
            load_choices: requests.load_choices,
            import,
            sources: None,
        },
        requests,
        dialog,
    }
}

type ServerAnswer<T> = Pin<Box<dyn Future<Output = Result<T, ServerFnError>>>>;

/// The server functions behind an import.
#[derive(Clone, Copy)]
struct ImportServer {
    import: fn(ImportRequest) -> ServerAnswer<()>,
    choices: fn(String) -> ServerAnswer<MatchChoices>,
}

const PAGE_SERVER: ImportServer = ImportServer {
    import: |ImportRequest { item, choice, job }| Box::pin(api::retry_import(item, choice, job)),
    choices: |item| Box::pin(api::import_choices(item)),
};

/// The requests of the web, which go to the server of the page.
fn use_page_requests(downloads: Panel) -> TransferRequests {
    use_requests_to(PAGE_SERVER, downloads)
}

fn use_requests_to(server: ImportServer, mut downloads: Panel) -> TransferRequests {
    let t = use_i18n();
    let auth = try_use_context::<Auth>();
    let notices = try_use_context::<Notices>();
    let stop = use_callback(
        move |items: Vec<String>| -> Pin<Box<dyn Future<Output = Result<(), String>>>> {
            Box::pin(async move {
                let mut refused = Ok(());
                let asked: Vec<DownloadProgress> = (downloads.try_peek().iter())
                    .flat_map(|rows| items.iter().filter_map(|item| rows.get(item).cloned()))
                    .collect();
                let mut known: HashSet<String> = (downloads.try_peek().iter())
                    .flat_map(|rows| rows.keys().cloned())
                    .collect();
                for row in asked {
                    // It can end or move to another source while the songs before it are stopped,
                    // or the list itself can go.
                    let Some(row) = (downloads.try_peek().ok()).and_then(|rows| {
                        let now = (rows.get(&row.item)).or_else(|| moved_row(&rows, &row, &known));
                        now.filter(|row| can_stop(row)).cloned()
                    }) else {
                        continue;
                    };
                    let item = row.item.clone();
                    known.insert(item.clone());
                    let request = CancelDownloadRequest {
                        id: row.id,
                        source: row.source,
                        backend: row.backend,
                    };
                    if let Err(error) = call_with_auth(auth, api::cancel_download(request)).await {
                        refused = Err(transfer_refusal(&error, t));
                    } else if let Ok(mut rows) = downloads.try_write() {
                        // It can have ended before the answer was here.
                        if let Some(row) = rows.get_mut(&item).filter(|row| can_stop(row)) {
                            row.state = DownloadState::Cancelled;
                        }
                    }
                }
                refused
            })
        },
    );
    let check = use_callback(
        move |items: Vec<String>| -> Pin<Box<dyn Future<Output = Result<(), String>>>> {
            Box::pin(async move {
                let looks = (downloads.try_write())
                    .map_or_else(|_| vec![], |mut rows| begin_check(&mut rows, &items));
                if looks.is_empty() {
                    return Ok(());
                }
                let mut answer = Ok(LibraryLookAnswer::default());
                for part in looks.chunks(MAX_LIBRARY_LOOKS) {
                    let part = call_with_auth(auth, api::check_library(part.to_vec())).await;
                    answer = answer.and_then(|mut all: LibraryLookAnswer| {
                        all.join(part?);
                        Ok(all)
                    });
                    if answer.is_err() {
                        break;
                    }
                }
                let Ok(mut rows) = downloads.try_write() else {
                    return answer
                        .map(|_| ())
                        .map_err(|error| transfer_refusal(&error, t));
                };
                match answer {
                    Ok(answer) => {
                        apply_check(&mut rows, answer);
                        Ok(())
                    }
                    // An open page can meet an older server. The rows say so in place of their button.
                    Err(ServerFnError::ServerError {
                        code: 404 | 405, ..
                    }) => {
                        note_checks(&mut rows, false);
                        Ok(())
                    }
                    Err(error) => {
                        undo_check(&mut rows, &looks);
                        Err(transfer_refusal(&error, t))
                    }
                }
            })
        },
    );
    let mut refused = move |item: &str, choice: &ImportChoice, error: &ServerFnError| -> String {
        let reason = import_refusal(error, choice, t);
        if let Ok(mut rows) = downloads.try_write() {
            note_refusal(&mut rows, item, error, &reason);
        }
        // A row whose files are gone starts over with what is left to do, and cannot say why.
        if let Some(notices) = notices.filter(|_| kept_after(error) == Some(KeptImport::Gone)) {
            notices.show(reason.clone());
        }
        reason
    };
    let import = use_callback(
        move |request: ImportRequest| -> Pin<Box<dyn Future<Output = Result<(), RefusedRequest>>>> {
            let account = TransferAccount::now();
            let (item, choice) = (request.item.clone(), request.choice.clone());
            Box::pin(async move {
                // One that is on its way already says what becomes of it.
                if !(downloads.try_write()).is_ok_and(|mut rows| begin_import(&mut rows, &item)) {
                    return Ok(());
                }
                let answer = call_with_auth(auth, (server.import)(request)).await;
                // The rows are those of another listener by now.
                if !account.is_current() {
                    return Ok(());
                }
                answer.map_err(|error| {
                    if let Ok(mut rows) = downloads.try_write() {
                        undo_import(&mut rows, &item);
                    }
                    RefusedRequest {
                        reason: refused(&item, &choice, &error),
                        is_for_another: refusal_of(&error) == Some(TransferRefusal::Changed),
                    }
                })
            })
        },
    );
    let load_choices = use_callback(
        move |item: String| -> Pin<Box<dyn Future<Output = Result<MatchChoices, String>>>> {
            let account = TransferAccount::now();
            Box::pin(async move {
                let answer = call_with_auth(auth, (server.choices)(item.clone())).await;
                answer.map_err(|error| match account.is_current() {
                    true => refused(&item, &ImportChoice::Auto, &error),
                    false => transfer_refusal(&error, t),
                })
            })
        },
    );
    TransferRequests {
        stop,
        check,
        load_choices,
        import,
        discard: use_discard_requests(downloads),
        dismiss: use_callback(move |items: Vec<String>| {
            dismiss_rows(&mut downloads.write(), &items);
        }),
        clear: use_callback(move |items: Vec<String>| {
            clear_history(&mut downloads.write(), &items);
        }),
        diagnostics: None,
    }
}

fn use_discard_requests(mut downloads: Panel) -> DiscardRequests {
    let auth = try_use_context::<Auth>();
    let t = use_i18n();
    DiscardRequests {
        preview: use_callback(move |item: String| -> DiscardAnswer {
            Box::pin(async move {
                let answer = call_with_auth(auth, api::preview_discard(item.clone())).await;
                let reply = read_preview(answer)?;
                apply_discard(&mut downloads.write(), &item, &reply);
                Ok(reply)
            })
        }),
        discard: use_callback(move |(item, scope): (String, String)| -> DiscardAnswer {
            Box::pin(async move {
                let answer =
                    call_with_auth(auth, api::discard_downloads(item.clone(), scope)).await;
                let reply = read_discard(answer, t)?;
                // The list can be gone, as when the answer comes after signing out.
                if let Ok(mut rows) = downloads.try_write() {
                    apply_discard(&mut rows, &item, &reply);
                }
                Ok(reply)
            })
        }),
    }
}

/// The list, or `empty` while there is none, with its dialogs beside it: an update of a row does
/// not take them away.
#[component]
pub fn HostedTransfers(
    hosted: HostedList,
    empty: Element,
    /// Whether its tab is the chosen one. Behind another it stays as it is.
    shown: bool,
) -> Element {
    let mut is_shown = use_signal(|| shown);
    use_effect(use_reactive((&shown,), move |(shown,)| {
        if *is_shown.peek() != shown {
            is_shown.set(shown);
        }
    }));
    rsx! {
        TransfersBody { hosted: hosted.clone(), empty, is_shown }
        TransferDialogs { hosted, shown }
    }
}

#[component]
fn TransfersBody(
    hosted: HostedList,
    empty: Element,
    is_shown: Signal<bool>,
) -> Element {
    let t = use_i18n();
    let freshness = use_freshness();
    let cards = hosted.cards;
    rsx! {
        // Nothing that was opened for one account shows for the next.
        for account in [ACCOUNT()] {
            TransferList {
                key: "{account}",
                rows: rows::list_rows(t, &hosted.acquire_items, &cards.read(), freshness),
                empty: Some(empty.clone()),
                is_shown,
                handlers: hosted.handlers,
                on_clear: move |()| hosted.requests.clear.call(history_items(&cards.peek())),
            }
        }
    }
}

/// They go with their list: one that is hidden while it is open leaves a page that takes no press.
#[component]
fn TransferDialogs(hosted: HostedList, shown: bool) -> Element {
    let t = use_i18n();
    let freshness = use_freshness();
    let mut dialog = hosted.dialog;
    use_effect(use_reactive((&shown,), move |(shown,)| {
        if !shown && dialog.peek().is_some() {
            dialog.set(None);
        }
    }));
    match dialog().filter(|_| shown) {
        Some(OpenDialog::Discard(target)) => rsx! {
            DiscardReview { target, requests: hosted.requests.discard, on_close: move |_| dialog.set(None) }
        },
        Some(OpenDialog::Details(key)) => {
            let cards = hosted.cards.read();
            let details = find_card(&cards, &key)
                .map(|card| details::transfer_details(t, &card, freshness))
                .or_else(|| {
                    (hosted.acquire_items.iter())
                        .find(|item| item.list_key() == key)
                        .map(|item| match item.listed(&cards) {
                            Some(card) => details::transfer_details(t, card, freshness),
                            None => item.details(),
                        })
                });
            rsx! {
                LiveDetails {
                    key: "{key}",
                    details,
                    load_diagnostics: hosted.requests.diagnostics,
                    on_close: move |_| dialog.set(None),
                }
            }
        }
        None => rsx! {},
    }
}

/// What stands in for the list until it is known, and while nothing is on it.
#[component]
pub fn NoTransfers(
    hint: &'static str,
    /// Leaves the words for screen readers to the list over this one.
    #[props(default)]
    is_covered: bool,
) -> Element {
    let t = use_i18n();
    if !use_freshness().has_list() {
        return rsx! { status::FirstList { is_covered } };
    }
    rsx! {
        // With its border, the icon and the title are where those of the message before it were.
        div { class: "flex flex-col items-center justify-center text-center py-[47px] px-[23px] rounded-[12px] bg-beet-surface border border-beet-border-subtle",
            div { class: "w-[44px] h-[44px] rounded-full bg-beet-surface-high border border-beet-border-subtle flex items-center justify-center text-beet-text-tertiary mb-[12px]",
                IconDownload { size: 18 }
            }
            p { class: "text-[14px] font-medium leading-[20px] text-beet-text-primary",
                "{t.downloads_none_active()}"
            }
            p { class: "mt-[4px] text-[13px] text-beet-text-secondary max-w-[384px] leading-relaxed",
                "{hint}"
            }
        }
    }
}

#[derive(Props, Clone, PartialEq)]
pub struct DownloadsProps {
    pub is_open: Signal<bool>,
    pub downloads: Signal<HashMap<String, DownloadProgress>>,
    /// Where focus goes back to once the drawer closes: the toggle that
    /// opened it.
    #[props(into)]
    pub return_focus_to: ReadSignal<Option<Rc<MountedData>>>,
    /// Active or attention-needing Instant Play items rendered inline so the drawer never
    /// shows "No active transfers" beneath an attention banner.
    #[props(default)]
    pub acquire_items: Vec<AcquireTransferRow>,
    #[props(default)]
    pub on_pick_acquire_source: Option<EventHandler<String>>,
    #[props(default)]
    pub on_retry_acquire: Option<EventHandler<String>>,
    #[props(default)]
    pub on_dismiss_acquire: Option<EventHandler<String>>,
    #[props(default)]
    pub on_open_activity: Option<EventHandler<()>>,
}

fn use_page_list(
    downloads: Panel,
    acquire_items: Vec<AcquireTransferRow>,
    acquire: AcquireHandlers,
) -> HostedList {
    let cards = use_memo(move || transfer_cards(downloads.read().values()));
    use_hosted_list(cards, acquire_items, acquire, use_page_requests(downloads))
}

/// The drawer of the web.
#[component]
pub fn Downloads(props: DownloadsProps) -> Element {
    let t = use_i18n();
    let hosted = use_page_list(
        props.downloads,
        props.acquire_items,
        AcquireHandlers {
            on_pick_source: props.on_pick_acquire_source,
            on_retry: props.on_retry_acquire,
            on_dismiss: props.on_dismiss_acquire,
        },
    );
    rsx! {
        TransfersDrawer {
            is_open: props.is_open,
            return_focus_to: props.return_focus_to,
            on_open_activity: props.on_open_activity,
            hosted,
            empty: rsx! { NoTransfers { hint: t.downloads_empty_drawer_hint() } },
        }
    }
}

/// The id of the heading of [`TransfersDrawer`].
pub const TRANSFERS_TITLE: &str = "transfers-title";

/// The Transfers list over the page, from the right.
#[component]
pub fn TransfersDrawer(
    mut is_open: Signal<bool>,
    /// Where focus goes back to once the drawer closes: the toggle that opened it.
    return_focus_to: ReadSignal<Option<Rc<MountedData>>>,
    #[props(default)] on_open_activity: Option<EventHandler<()>>,
    hosted: HostedList,
    /// What stands in for the list while nothing is on it.
    empty: Element,
) -> Element {
    let t = use_i18n();

    // Keys and screen readers start in the drawer once it opens, and go
    // back to the toggle when it closes (including via external Escape):
    // focus left inside an inert drawer falls to the top of the page.
    let mut close_button = use_signal(|| None::<Rc<MountedData>>);
    let mut title = use_list_title();
    let has_rows = !hosted.is_empty();
    let mut was_open = use_signal(|| false);
    use_effect(move || {
        let now_open = is_open();
        let prev_open = *was_open.peek();
        if now_open && !prev_open {
            focus(close_button.peek().clone());
        } else if !now_open && prev_open {
            focus(return_focus_to.peek().clone());
        }
        was_open.set(now_open);
    });
    let mut close_drawer = move || {
        is_open.set(false);
        focus(return_focus_to.peek().clone());
    };

    let open = is_open();
    // Closed, it turns hidden once the fade ends, so browsers neither paint
    // nor composite it, and inert right away, so clicks, keys and screen
    // readers pass it by while it fades. Opening shows it at once, so its
    // close button can take focus.
    let (modal_opacity, panel_translate, visibility) = if open {
        ("opacity-100", "translate-x-0", "visible transition-opacity")
    } else {
        (
            "opacity-0",
            "translate-x-full",
            "invisible transition-[opacity,visibility]",
        )
    };

    rsx! {
      div {
        // Below the title bar of the desktop window.
        class: "fixed top-[var(--beet-window-top,0px)] right-[var(--beet-window-edge,0px)] bottom-[var(--beet-window-edge,0px)] left-[var(--beet-window-edge,0px)] z-50 flex justify-end duration-200 ease-out {modal_opacity} {visibility}",
        "inert": (!open).then_some(true),
        onkeydown: move |evt: KeyboardEvent| {
            if open && evt.key() == Key::Escape {
                evt.prevent_default();
                evt.stop_propagation();
                close_drawer();
            }
        },
        // Backdrop
        div {
          class: "absolute inset-0 bg-beet-sunken/75 backdrop-blur-xs cursor-pointer",
          onclick: move |_| close_drawer(),
        }

        // Panel (only advertises role="dialog" while open so closed mounted drawer never blocks global shortcuts)
        div {
          "data-testid": "downloads-drawer-panel",
          "inert": (!open).then_some(true),
          role: open.then_some("dialog"),
          aria_modal: open.then_some("true"),
          aria_label: "{t.activity_tab_transfers()}",
          class: "relative w-full max-w-md bg-beet-surface-low border-l border-beet-border-subtle h-full transform transition-transform duration-200 ease-out flex flex-col safe-top safe-bottom safe-right {panel_translate}",
          // Header
          div { class: "px-[16px] py-[12px] border-b border-beet-border-subtle flex items-center shrink-0",
            h2 {
              id: TRANSFERS_TITLE,
              class: "min-w-0 text-[17px] font-semibold tracking-tight text-beet-text-primary leading-snug outline-none",
              tabindex: "-1",
              onmounted: move |e| title.set(Some(e.data())),
              "{t.activity_tab_transfers()}"
            }
            // Its target ends where that of the cross starts.
            TransfersStatus { title, has_rows, class: "ml-[12px] mr-[6px]" }
            button {
              r#type: "button",
              class: "group/close -mr-[16px] w-[44px] h-[44px] rounded-full inline-flex items-center justify-center text-beet-text-secondary hover:text-beet-text-primary transition-colors cursor-pointer shrink-0",
              aria_label: "{t.downloads_close_aria()}",
              onmounted: move |e| close_button.set(Some(e.data())),
              onclick: move |_| close_drawer(),
              // The cross, not its target, ends where the cards do.
              span { class: "w-[32px] h-[32px] rounded-full inline-flex items-center justify-center group-hover/close:bg-beet-surface-high transition-colors",
                IconX { size: 18 }
              }
            }
          }

          // Content
          div { class: "flex-1 overflow-y-auto studio-scrollbar px-[16px] py-[20px]",
            TransfersBody { hosted: hosted.clone(), empty, is_shown: is_open }
          }

          if let Some(open_activity) = on_open_activity {
            div { class: "px-[16px] py-[12px] border-t border-beet-border-subtle shrink-0 flex",
              button {
                r#type: "button",
                class: format!(
                  "flex-1 {}",
                  button_classes(ButtonVariant::Secondary, ButtonSize::Lg, ButtonShape::Pill),
                ),
                onclick: move |_| {
                  close_drawer();
                  open_activity.call(());
                },
                span { "{t.nav_activity()}" }
                IconArrowRight { size: 14 }
              }
            }
          }
        }
      }
      // Outside the drawer, whose Escape would close it as well.
      TransferDialogs { hosted, shown: open }
    }
}

/// The Transfers list on the Activity page of the web.
#[component]
pub fn InlineTransfers(
    downloads: Panel,
    #[props(default)] acquire_items: Vec<AcquireTransferRow>,
    #[props(default)] on_pick_acquire_source: Option<EventHandler<String>>,
    #[props(default)] on_retry_acquire: Option<EventHandler<String>>,
    #[props(default)] on_dismiss_acquire: Option<EventHandler<String>>,
    /// Whether the drawer is open over it.
    #[props(default)]
    is_covered: bool,
    shown: bool,
) -> Element {
    let t = use_i18n();
    let hosted = use_page_list(
        downloads,
        acquire_items,
        AcquireHandlers {
            on_pick_source: on_pick_acquire_source,
            on_retry: on_retry_acquire,
            on_dismiss: on_dismiss_acquire,
        },
    );
    rsx! {
        HostedTransfers {
            hosted,
            empty: rsx! { NoTransfers { hint: t.downloads_empty_inline_hint(), is_covered } },
            shown,
        }
    }
}

/// Moves keyboard focus to `element`, once it is mounted.
pub(crate) fn focus(element: Option<Rc<MountedData>>) {
    if let Some(element) = element {
        spawn(async move {
            let _ = element.set_focus(true).await;
        });
    }
}

/// What a refusal says the server still keeps for the row. None when the
/// request was not refused, or the refusal does not say.
fn kept_after(error: &ServerFnError) -> Option<KeptImport> {
    match error {
        ServerFnError::ServerError {
            code: api::REFUSAL_CODE,
            details: Some(details),
            ..
        } => KeptImport::of(details),
        _ => None,
    }
}

/// Why the server refused. None when it did not, as when it cannot be reached.
fn refusal_of(error: &ServerFnError) -> Option<TransferRefusal> {
    match error {
        ServerFnError::ServerError {
            code: api::REFUSAL_CODE,
            details,
            ..
        } => Some((details.as_ref()).map_or(TransferRefusal::Other, TransferRefusal::of)),
        _ => None,
    }
}

/// Why a request about a download failed.
pub fn transfer_refusal(error: &ServerFnError, t: Translator) -> String {
    import_refusal(error, &ImportChoice::Auto, t)
}

/// Why a source could not be taken.
pub fn source_refusal(error: &ServerFnError, t: Translator) -> String {
    refusal_with(error, t, TransferRefusal::of_source)
}

/// Why an import with `choice` failed. The words a server sends with its refusal are English.
pub fn import_refusal(error: &ServerFnError, choice: &ImportChoice, t: Translator) -> String {
    refusal_with(error, t, |details| {
        TransferRefusal::of(details).of_choice(choice)
    })
}

fn refusal_with(
    error: &ServerFnError,
    t: Translator,
    read: impl Fn(&serde_json::Value) -> TransferRefusal,
) -> String {
    // It also logs the error itself.
    let friendly = friendly_error_in(error, t);
    match error {
        ServerFnError::ServerError {
            code: api::REFUSAL_CODE,
            details,
            ..
        } => {
            let refusal = (details.as_ref()).map_or(TransferRefusal::Other, read);
            refusal_text(t, refusal).to_string()
        }
        ServerFnError::ServerError { code, .. } if *code != 401 => t.errors_try_again().to_string(),
        _ => friendly,
    }
}

/// Why the server did not start a song that was asked for.
#[derive(Debug, Clone, PartialEq)]
pub struct AcquireRefusal {
    pub reason: String,
    /// The one the server named, whose own words belong in the details.
    pub failure: Option<Failure>,
}

pub fn acquire_refusal(error: &ServerFnError, t: Translator) -> AcquireRefusal {
    let failure: Option<Failure> = match error {
        ServerFnError::ServerError {
            details: Some(details),
            ..
        } => serde_json::from_value(details.clone()).ok(),
        _ => None,
    };
    let reason = match &failure {
        Some(failure) => download_failure(failure, t).to_string(),
        None => transfer_refusal(error, t),
    };
    AcquireRefusal { reason, failure }
}

/// The error in the answer of a server function, for a client that asks without one.
pub fn answered_error(status: u16, body: &str) -> ServerFnError {
    let told = serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|mut answer| serde_json::from_value(answer.get_mut("data")?.take()).ok());
    told.unwrap_or(ServerFnError::ServerError {
        message: String::new(),
        code: status,
        details: None,
    })
}

/// The server refused an import of `item`, which offers nothing more once its files are gone.
fn note_refusal(
    rows: &mut HashMap<String, DownloadProgress>,
    item: &str,
    error: &ServerFnError,
    reason: &str,
) {
    if kept_after(error) != Some(KeptImport::Gone) {
        return;
    }
    // It can be over by now, thanks to another device.
    if let Some(row) = rows.get_mut(item).filter(|row| row.keeps_download()) {
        row.retryable = false;
        row.error = Some(reason.to_string());
    }
}

#[cfg(test)]
pub(crate) use status::testing as list_that_is;

#[cfg(test)]
mod tests {
    use super::*;
    use dioxus::core::ElementId;
    use dioxus::fullstack::RequestError;
    use futures::channel::oneshot;
    use shared::download::{ImportRefusal, IndexState, LibraryCheck};
    use shared::failure::{FailureCode, RetryAdvice, Stage};
    use shared::freshness::Freshness;
    use std::cell::RefCell;

    const T: Translator = Translator(soulbeet_i18n::Locale::En);

    fn row(item: &str, state: DownloadState) -> DownloadProgress {
        DownloadProgress::queued(item.into(), "peer".into(), item.into(), 1).with_state(state)
    }

    fn kept(item: &str) -> DownloadProgress {
        DownloadProgress {
            retryable: true,
            ..row(item, DownloadState::ImportSkipped)
        }
    }

    fn panel(rows: Vec<DownloadProgress>) -> HashMap<String, DownloadProgress> {
        (rows.into_iter().map(|row| (row.item.clone(), row))).collect()
    }

    #[derive(Clone, PartialEq)]
    struct Shown {
        open: bool,
        rows: Vec<DownloadProgress>,
        requests: Vec<AcquireTransferRow>,
    }

    fn drawer(shown: Shown) -> String {
        let mut dom = VirtualDom::new_with_props(
            |shown: Shown| {
                let is_open = use_signal(|| shown.open);
                let downloads = use_signal(|| panel(shown.rows));
                let return_focus_to = use_signal(|| None);
                rsx! { Downloads { is_open, downloads, return_focus_to, acquire_items: shown.requests } }
            },
            shown,
        );
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    fn empty(open: bool) -> String {
        drawer(Shown {
            open,
            rows: vec![],
            requests: vec![],
        })
    }

    #[test]
    fn a_closed_drawer_is_hidden_and_inert_once_its_fade_ends() {
        let outer = |html: String| html[..html.find('>').unwrap()].to_string();
        let closed = outer(empty(false));
        assert!(closed.contains(" inert=true"), "{closed}");
        assert!(closed.contains(" invisible"), "{closed}");
        assert!(
            closed.contains("transition-[opacity,visibility]"),
            "{closed}"
        );
        let open = outer(empty(true));
        assert!(!open.contains("inert"), "{open}");
        assert!(!open.contains("invisible"), "{open}");
        // Shown at once, so its close button can take focus.
        assert!(open.contains(" transition-opacity"), "{open}");
        assert!(!open.contains("visibility"), "{open}");
    }

    #[test]
    fn the_drawer_leaves_the_title_bar_of_a_window_free_and_has_a_straight_edge() {
        let html = empty(true);
        assert!(html.contains("top-[var(--beet-window-top,0px)]"), "{html}");
        let panel = &html[html.find("downloads-drawer-panel").unwrap()..];
        let panel = &panel[..panel.find('>').unwrap()];
        assert!(panel.contains(" border-l "), "{panel}");
        assert!(!panel.contains("rounded"), "{panel}");
    }

    thread_local! {
        static TOGGLE_FOCUSED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }

    /// The navbar toggle, counting the times it is asked to take focus.
    struct Toggle;

    impl RenderedElementBacking for Toggle {
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }

        fn set_focus(
            &self,
            focus: bool,
        ) -> Pin<Box<dyn Future<Output = dioxus::html::MountedResult<()>>>> {
            if focus {
                TOGGLE_FOCUSED.with(|f| f.set(f.get() + 1));
            }
            Box::pin(async { Ok(()) })
        }
    }

    #[test]
    fn closing_from_inside_gives_focus_back_to_the_toggle() {
        let mut dom = VirtualDom::new(|| {
            let is_open = use_signal(|| true);
            let downloads = use_signal(HashMap::new);
            let return_focus_to = use_signal(|| Some(Rc::new(MountedData::new(Toggle))));
            rsx! { Downloads { is_open, downloads, return_focus_to } }
        });
        // The backdrop, the close button, then the one that asks for the list again.
        let clicks = crate::listeners(&mut dom, "click");
        assert_eq!(clicks.len(), 3);
        for (closer, focused) in [(clicks[1], 1), (clicks[0], 2)] {
            crate::click(&mut dom, closer);
            assert_eq!(TOGGLE_FOCUSED.with(|f| f.get()), focused);
            let html = dioxus_ssr::render(&dom);
            assert!(html.contains(" inert=true"), "{html}");
        }
    }

    #[test]
    fn only_an_open_drawer_is_a_dialog_so_shortcuts_work_beside_a_closed_one() {
        let open = empty(true);
        assert!(open.contains("role=\"dialog\""), "{open}");
        assert!(open.contains("aria-modal=\"true\""), "{open}");
        assert!(open.contains("aria-label=\"Transfers\""), "{open}");
        assert!(!empty(false).contains("role=\"dialog\""));
    }

    #[test]
    fn the_drawer_lists_instant_play_requests_that_wait_for_their_listener() {
        let request = |key: &str, title: &str, stage| AcquireTransferRow {
            key: key.into(),
            title: title.into(),
            artist: "Boards of Canada".into(),
            stage,
            service: None,
            job_id: None,
            is_album: false,
        };
        let failed = AcquireStage::Failed {
            reason: "No matching source found.".into(),
            told: None,
            can_pick_source: false,
        };
        let html = drawer(Shown {
            open: true,
            rows: vec![],
            requests: vec![
                request("k2", "Daydreaming", failed),
                request("k1", "Roygbiv", AcquireStage::NeedsSource),
            ],
        });
        assert!(!html.contains("No active transfers"), "{html}");
        let at = |text: &str| {
            html.find(text)
                .unwrap_or_else(|| panic!("{text} in {html}"))
        };
        assert!(at("Needs a source") < at("Roygbiv"), "{html}");
        assert!(at("Roygbiv") < at("Pick source"), "{html}");
        assert!(at("Pick source") < at("Daydreaming"), "{html}");
        assert!(at("No matching source found.") < at("Try again"), "{html}");
    }

    #[test]
    fn an_instant_play_song_the_library_does_not_show_is_not_offered_for_another_download() {
        let job_id = Some("j1".to_string());
        let missed = DownloadProgress {
            job_id: job_id.clone(),
            index: Some(IndexState::Failed(Failure::new(
                FailureCode::IndexNotFoundAfterScan,
                Stage::Index,
                RetryAdvice::SameSourceLater,
                "x",
            ))),
            library_check: Some(LibraryCheck::Missed { at: None }),
            ..row("Night Swim.flac", DownloadState::Imported)
        };
        let html = drawer(Shown {
            open: true,
            rows: vec![missed],
            requests: vec![AcquireTransferRow {
                key: "k1".into(),
                title: "Night Swim".into(),
                artist: "Mira Vale".into(),
                stage: AcquireStage::Failed {
                    reason: "Could not be added to your library".into(),
                    told: None,
                    can_pick_source: false,
                },
                service: None,
                job_id,
                is_album: false,
            }],
        });
        assert!(html.contains("Check library again"), "{html}");
        assert!(!html.contains("Try again"), "{html}");
        assert!(!html.contains("Could not be added"), "{html}");
    }

    thread_local! {
        static ASKED_AGAIN: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(vec![]) };
    }

    #[test]
    fn a_song_that_failed_is_on_the_list_once_and_its_new_try_takes_its_place() {
        let mut dom = VirtualDom::new(|| {
            let mut lost = row("Roygbiv.flac", DownloadState::Failed("offline".into()));
            lost.job_id = Some("j1".into());
            let downloads = use_signal(|| panel(vec![lost]));
            let request = AcquireTransferRow {
                key: "k1".into(),
                title: "Roygbiv".into(),
                artist: "Boards of Canada".into(),
                stage: AcquireStage::Failed {
                    reason: "The source went offline".into(),
                    told: None,
                    can_pick_source: false,
                },
                service: None,
                job_id: Some("j1".into()),
                is_album: false,
            };
            // The page forgets the old answer of a request once it asks again.
            let requests = if downloads.read().is_empty() {
                vec![]
            } else {
                vec![request]
            };
            rsx! {
                InlineTransfers {
                    downloads,
                    shown: true,
                    acquire_items: requests,
                    on_retry_acquire: |key| ASKED_AGAIN.with_borrow_mut(|asked| asked.push(key)),
                }
            }
        });
        // Its dots, then its button.
        let clicks = crate::listeners(&mut dom, "click");
        let html = dioxus_ssr::render(&dom);
        assert_eq!(
            html.matches("data-testid=\"transfer-row\"").count(),
            1,
            "{html}"
        );
        assert!(html.contains("Try again"), "{html}");
        crate::click(&mut dom, clicks[1]);
        assert_eq!(ASKED_AGAIN.take(), ["k1"]);
        let html = dioxus_ssr::render(&dom);
        assert!(!html.contains("transfer-row"), "{html}");
    }

    #[test]
    fn the_reason_and_the_words_of_a_new_try_lie_in_one_cell_and_one_is_read() {
        let (reason, asking) = ("Could not reach the server.", "Asking for it again…");
        let failed = AcquireStage::Failed {
            reason: reason.into(),
            told: None,
            can_pick_source: false,
        };
        let asked_again = AcquireStage::AskedAgain {
            reason: reason.into(),
            told: None,
        };
        for (stage, shown, hidden) in [(failed, reason, asking), (asked_again, asking, reason)] {
            let request = AcquireTransferRow {
                key: "k1".into(),
                title: "Roygbiv".into(),
                artist: "Boards of Canada".into(),
                stage,
                service: None,
                job_id: None,
                is_album: false,
            };
            let html = drawer(Shown {
                open: true,
                rows: vec![],
                requests: vec![request],
            });
            for (word, is_hidden) in [(shown, false), (hidden, true)] {
                assert_eq!(html.matches(word).count(), 1, "{word} in {html}");
                let before = &html[..html.find(word).unwrap()];
                let tag = &before[before.rfind("<span").unwrap()..];
                assert!(tag.contains("col-start-1 row-start-1"), "{word}: {tag}");
                assert_eq!(tag.contains("aria-hidden=\"true\""), is_hidden, "{word}: {tag}");
                assert_eq!(tag.contains("invisible"), is_hidden, "{word}: {tag}");
            }
        }
    }

    /// A refusal as the client gets it: built by the server's helper and
    /// sent through JSON.
    fn refused(code: FailureCode, message: &str, kept: KeptImport) -> ServerFnError {
        let refusal = ImportRefusal {
            failure: Failure::new(code, Stage::Input, RetryAdvice::NeedsDecision, message),
            kept,
        };
        let sent = serde_json::to_value(api::import_refusal_error(refusal)).unwrap();
        serde_json::from_value(sent).unwrap()
    }

    #[test]
    fn the_server_says_what_a_refusal_keeps() {
        let kept = KeptImport::Kept;
        let invalid = FailureCode::ImportChoiceInvalid;
        assert_eq!(kept_after(&refused(invalid, "x", kept)), Some(kept));
        let plain = api::failure_error(Failure::new(
            FailureCode::UnknownHandle,
            Stage::Input,
            RetryAdvice::NotRetryable,
            "Folder not found",
        ));
        assert_eq!(kept_after(&plain), None);
        let ServerFnError::ServerError {
            message, details, ..
        } = refused(invalid, "Nothing to retry", KeptImport::Gone)
        else {
            panic!("not a server error")
        };
        let back: ImportRefusal = serde_json::from_value(details.unwrap()).unwrap();
        assert_eq!(
            (message.as_str(), back.failure.message.as_str(), back.kept),
            ("Nothing to retry", "Nothing to retry", KeptImport::Gone)
        );
    }

    #[test]
    fn a_refusal_takes_the_actions_away_only_once_the_files_are_gone() {
        let offline = ServerFnError::Request(RequestError::Request("connection refused".into()));
        let unfit = || {
            refused(
                FailureCode::ImportChoiceInvalid,
                "Not a recording",
                KeptImport::Kept,
            )
        };
        let link = ImportChoice::MusicBrainz("a link to a release".into());
        let auto = ImportChoice::Auto;
        for (error, choice, reason, offers) in [
            (
                refused(
                    FailureCode::ImportFilesGone,
                    "The kept files are gone",
                    KeptImport::Gone,
                ),
                &link,
                "The downloaded files are gone or have changed. Download the music again.",
                false,
            ),
            (
                unfit(),
                &auto,
                "That release does not fit. Choose another match.",
                true,
            ),
            (
                unfit(),
                &link,
                "That link does not fit. A track needs a MusicBrainz recording, an album a release.",
                true,
            ),
            (
                offline,
                &link,
                "Could not reach the server. Check your connection.",
                true,
            ),
        ] {
            let mut rows = panel(vec![kept("a")]);
            let said = import_refusal(&error, choice, T);
            assert_eq!(said, reason);
            note_refusal(&mut rows, "a", &error, &said);
            assert_eq!(rows["a"].retryable, offers, "{reason}");
            assert_eq!(rows["a"].error.is_some(), !offers, "{reason}");
        }
    }

    #[test]
    fn a_song_that_was_not_started_says_what_is_missing() {
        use soulbeet_i18n::Locale;
        let t = Translator(Locale::De);
        let missing = Failure::new(
            FailureCode::BackendNotConfigured,
            Stage::SourceSearch,
            RetryAdvice::NeedsUser,
            "No download backend is set up",
        );
        let error = api::failure_error(missing.clone());
        let refused = acquire_refusal(&error, t);
        assert_eq!(refused.reason, t.errors_code_backend_not_configured());
        assert_eq!(refused.failure, Some(missing.clone()));

        // The apps read the same answer from its body.
        let body = serde_json::json!({
            "message": "error running server function: No download backend is set up (details: ..)",
            "code": 409,
            "data": { "ServerError": {
                "message": missing.message, "code": 409, "details": missing,
            }},
        });
        assert_eq!(
            acquire_refusal(&answered_error(409, &body.to_string()), t),
            refused
        );
        for (status, body, reason) in [
            (401, "", t.errors_session_expired()),
            (502, "<html>Bad gateway</html>", t.errors_try_again()),
        ] {
            let refused = acquire_refusal(&answered_error(status, body), t);
            assert_eq!((refused.reason.as_str(), refused.failure), (reason, None));
        }
    }

    #[test]
    fn a_refusal_is_told_in_the_language_of_the_listener() {
        use soulbeet_i18n::Locale;
        let gone = Failure::new(
            FailureCode::UnknownHandle,
            Stage::Input,
            RetryAdvice::NotRetryable,
            "Download not found",
        );
        let raw = |code| ServerFnError::ServerError {
            message: "already said by the server".into(),
            code,
            details: None,
        };
        for (locale, moved_on, again) in [
            (Locale::En, "already be finished", "Try again."),
            (Locale::De, "vielleicht schon fertig", "erneut"),
            (Locale::Es, "ya haya terminado", "Inténtalo"),
            (Locale::Fr, "peut-être déjà terminé", "Réessayez"),
            (Locale::Ru, "уже завершена", "раз"),
        ] {
            let told = |error: &ServerFnError| transfer_refusal(error, Translator(locale));
            let refused = told(&api::failure_error(gone.clone()));
            assert!(refused.contains(moved_on), "{refused}");
            for code in [403, 409, 429, 500, 502] {
                assert!(told(&raw(code)).contains(again), "{}", told(&raw(code)));
            }
        }
    }

    thread_local! {
        static LIST: std::cell::RefCell<Option<Panel>> = const { std::cell::RefCell::new(None) };
        /// Whether its tab, and its drawer, are in front.
        static SHOWN: std::cell::Cell<Option<Signal<bool>>> = const { std::cell::Cell::new(None) };
    }

    fn inline(rows: Vec<DownloadProgress>) -> VirtualDom {
        VirtualDom::new_with_props(
            |rows: Vec<DownloadProgress>| {
                let downloads = use_signal(|| panel(rows));
                let shown = use_signal(|| true);
                use_hook(|| {
                    LIST.with(|list| *list.borrow_mut() = Some(downloads));
                    SHOWN.set(Some(shown));
                });
                rsx! { InlineTransfers { downloads, shown: shown() } }
            },
            rows,
        )
    }

    fn in_drawer(rows: Vec<DownloadProgress>) -> VirtualDom {
        VirtualDom::new_with_props(
            |rows: Vec<DownloadProgress>| {
                let downloads = use_signal(|| panel(rows));
                let is_open = use_signal(|| true);
                let return_focus_to = use_signal(|| None);
                use_hook(|| SHOWN.set(Some(is_open)));
                rsx! { Downloads { is_open, downloads, return_focus_to } }
            },
            rows,
        )
    }

    /// One that stays open in a hidden part holds the whole page.
    #[test]
    fn details_go_with_the_list_they_were_opened_from() {
        for (place, page) in [("tab", inline as fn(_) -> _), ("drawer", in_drawer)] {
            let opened = |dom: &VirtualDom| dioxus_ssr::render(dom).contains("<dialog");
            let fresh = || {
                let mut dom = page(vec![row("Low Water.flac", DownloadState::InProgress)]);
                let clicks = crate::listeners(&mut dom, "click");
                (dom, clicks)
            };
            let mut dom = (0..fresh().1.len())
                .find_map(|nth| {
                    let (mut dom, clicks) = fresh();
                    crate::click(&mut dom, clicks[nth]);
                    opened(&dom).then_some(dom)
                })
                .expect(place);
            let mut shown = SHOWN.get().unwrap();
            for is_shown in [false, true] {
                dom.in_scope(ScopeId::ROOT, || shown.set(is_shown));
                crate::settle_and_find(&mut dom, "click");
                assert!(!opened(&dom), "{place} {is_shown}: {}", dioxus_ssr::render(&dom));
            }
        }
    }

    fn left(dom: &VirtualDom) -> Vec<String> {
        dom.in_runtime(|| {
            let list = LIST.with(|list| list.borrow().unwrap());
            let mut items: Vec<String> = list.peek().keys().cloned().collect();
            items.sort();
            items
        })
    }

    /// One album with a song listed, one waiting for a match and one failed, then single songs of
    /// every ending.
    fn every_ending() -> Vec<DownloadProgress> {
        use DownloadState::*;
        let of_album = |row: DownloadProgress| {
            row.with_batch("b1".into(), "Hollow Pines - Night Garden".into())
        };
        let listed = |item| DownloadProgress {
            index: Some(IndexState::Listed),
            ..row(item, Imported)
        };
        let missed = Failure::new(
            FailureCode::IndexNotFoundAfterScan,
            Stage::Index,
            RetryAdvice::SameSourceLater,
            "raw",
        );
        vec![
            of_album(listed("album/listed")),
            of_album(kept("album/match")),
            of_album(row("album/failed", Failed("peer offline".into()))),
            DownloadProgress {
                skip: Some(shared::download::SkipKind::AlreadyInLibrary),
                ..kept("owned copy kept")
            },
            DownloadProgress {
                index: Some(IndexState::Failed(missed)),
                ..row("scan missed", Imported)
            },
            row("downloading", InProgress),
            row("failed", Failed("peer offline".into())),
            listed("listed"),
            row("cancelled", Cancelled),
        ]
    }

    /// Every way to two clicks on the page, and every item gone after them.
    fn taken_by_two_clicks(rows: Vec<DownloadProgress>) -> Vec<Vec<String>> {
        let mut every: Vec<String> = rows.iter().map(|row| row.item.clone()).collect();
        every.sort();
        let fresh = || {
            let mut dom = inline(rows.clone());
            let clicks = crate::listeners(&mut dom, "click");
            (dom, clicks)
        };
        let mut taken = Vec::new();
        for nth in 0..fresh().1.len() {
            let (mut dom, clicks) = fresh();
            let opened = crate::click_and_find(&mut dom, clicks[nth], "click").len();
            for then in 0..opened.max(1) {
                let (mut dom, clicks) = fresh();
                let opened: Vec<ElementId> = crate::click_and_find(&mut dom, clicks[nth], "click");
                if let Some(target) = opened.get(then) {
                    crate::click(&mut dom, *target);
                }
                let left = left(&dom);
                let gone = |item: &&String| !left.contains(item);
                let gone: Vec<String> = every.iter().filter(gone).cloned().collect();
                if !gone.is_empty() && !taken.contains(&gone) {
                    taken.push(gone);
                }
            }
        }
        taken.sort_by_key(Vec::len);
        taken
    }

    #[test]
    fn why_a_song_is_missed_is_told_without_the_words_of_the_server() {
        let cards = transfer_cards(&every_ending());
        let missed = find_card(&cards, "item:scan missed").unwrap();
        assert_eq!(
            details::transfer_details(T, &missed, Freshness::Live).results,
            ["The imported tracks did not appear in Navidrome after scanning."]
        );
    }

    #[tokio::test]
    async fn no_click_takes_a_song_off_the_list_that_still_needs_someone() {
        // A failure goes by itself, history as a whole. The album waits, so all of it stays.
        assert_eq!(
            taken_by_two_clicks(every_ending()),
            [
                vec!["scan missed".to_string()],
                vec!["failed".into()],
                vec!["cancelled".into(), "listed".into()],
            ]
        );
    }

    #[test]
    fn removing_the_failed_song_of_a_finished_album_leaves_nothing_to_attend_to() {
        let rows = || {
            every_ending()
                .into_iter()
                .filter(|row| matches!(row.item.as_str(), "album/listed" | "album/failed"))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            shared::transfers::attention_count(&transfer_cards(&rows())),
            1
        );
        // First the failure, then what is history without it.
        assert_eq!(
            taken_by_two_clicks(rows()),
            [vec!["album/failed"], vec!["album/failed", "album/listed"]]
        );

        let mut dom = inline(rows());
        // The dots after it are built first.
        let remove = crate::listeners(&mut dom, "click")[1];
        crate::click(&mut dom, remove);
        let html = dioxus_ssr::render(&dom);
        assert!(!html.contains("Failed"), "{html}");
        assert!(html.contains("Completed"), "{html}");
        dom.in_runtime(|| {
            let list = LIST.with(|list| list.borrow().unwrap());
            let cards = transfer_cards(list.peek().values());
            assert_eq!(shared::transfers::attention_count(&cards), 0);
        });
    }

    #[test]
    fn discarding_opens_a_review_and_details_say_more_than_the_row() {
        let mut dom = inline(vec![DownloadProgress {
            error: Some("No close match (2 candidates)".into()),
            local_path: Some("/downloads/Night Garden".into()),
            ..kept("Hollow Pines\\Night Garden\\01 Cold Frame.flac")
        }]);
        let dots = crate::listeners(&mut dom, "click")[0];
        let plain = dioxus_ssr::render(&dom);
        for technical in ["No close match", "/downloads", ".flac"] {
            assert!(!plain.contains(technical), "{technical} in {plain}");
        }
        // Details, then the discard, end the menu.
        let items = crate::click_and_find(&mut dom, dots, "click");
        crate::click(&mut dom, items[items.len() - 2]);
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("Details for Cold Frame"), "{html}");
        for technical in ["No close match (2 candidates)", "/downloads/Night Garden"] {
            assert!(html.contains(technical), "{technical} in {html}");
        }

        let items = crate::click_and_find(&mut dom, dots, "click");
        crate::click(&mut dom, *items.last().unwrap());
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("Discard downloaded files</span>"), "{html}");
        assert_eq!(left(&dom).len(), 1);
    }

    #[test]
    fn details_say_in_the_language_of_the_listener_what_the_server_said_in_its_own() {
        let failed = |item: &str, said: &str| {
            let failure = Failure::new(
                FailureCode::PeerOffline,
                Stage::Transfer,
                RetryAdvice::OtherSource,
                said,
            );
            DownloadProgress {
                failure: Some(failure),
                batch_id: Some("b".into()),
                batch_label: Some("Hollow Pines - Night Garden".into()),
                backend: Some("ytdlp".into()),
                ..row(item, DownloadState::Failed(said.into()))
            }
        };
        let offline = "Die Quelle ist offline gegangen";
        for (rows, results) in [
            (
                vec![failed("Night Garden/01 Cold Frame.flac", "User offline")],
                vec![offline, "User offline"],
            ),
            (
                vec![
                    failed("Night Garden/01 Cold Frame.flac", "User offline"),
                    failed("Night Garden/02 Wisteria.flac", "Peer left"),
                ],
                vec![
                    "Cold Frame: Die Quelle ist offline gegangen",
                    "User offline",
                    "Wisteria: Die Quelle ist offline gegangen",
                    "Peer left",
                ],
            ),
        ] {
            let cards = transfer_cards(&rows);
            let t = Translator(soulbeet_i18n::Locale::De);
            let details = details::transfer_details(t, &cards[0], Freshness::Live);
            assert_eq!(details.results, results);
            let mut dom = VirtualDom::new_with_props(
                |details: RowDetails| {
                    use_context_provider(|| Signal::new(soulbeet_i18n::Locale::De));
                    rsx! { DetailsDialog { details, on_close: |()| {} } }
                },
                details,
            );
            dom.rebuild_in_place();
            let html = dioxus_ssr::render(&dom);
            let at = |text: &str| html.find(text).unwrap_or_else(|| panic!("{text}: {html}"));
            assert!(at(offline) < at("User offline"));
            // Which service it came from, and that it is a lossy one.
            assert!(at("Dienst") < at("YouTube Music"));
            assert!(html.to_uppercase().contains("LOSSY"), "{html}");
        }
    }

    #[test]
    fn a_choice_names_the_import_its_matches_are_of() {
        thread_local! {
            static ASKED: RefCell<Vec<ImportRequest>> = const { RefCell::new(Vec::new()) };
            static IMPORT: RefCell<Option<ImportHandler>> = const { RefCell::new(None) };
        }
        let mut dom = VirtualDom::new(|| {
            let import = use_callback(
                |request: ImportRequest| -> Pin<
                    Box<dyn Future<Output = Result<(), RefusedRequest>>>,
                > {
                    ASKED.with_borrow_mut(|asked| asked.push(request));
                    Box::pin(async { Ok(()) })
                },
            );
            let requests = TransferRequests {
                import,
                ..use_page_requests(use_signal(HashMap::new))
            };
            let cards = use_memo(Vec::<TransferCard>::new);
            let list = use_hosted_list(cards, vec![], AcquireHandlers::default(), requests);
            IMPORT.set(Some(list.handlers.import));
            rsx! {}
        });
        dom.rebuild_in_place();
        let ask = |item: &str, choice| {
            let import = IMPORT.with_borrow(|import| import.unwrap());
            drop(dom.in_scope(ScopeId::ROOT, || import.call((item.into(), choice))));
            ASKED.with_borrow(|asked| asked.last().unwrap().job.clone())
        };
        assert_eq!(
            ask("a", ImportChoice::AsSingletons),
            None,
            "nothing was loaded"
        );
        let found = MatchChoices {
            kind: shared::download::MatchKind::Album,
            candidates: vec![],
            missing_tags: false,
            job: Some("night-garden".into()),
            files: None,
        };
        dom.in_scope(ScopeId::ROOT, || {
            edit_match_draft("a", |draft| draft.fill(found, "a", None))
        });
        assert_eq!(
            ask("a", ImportChoice::AsSingletons).as_deref(),
            Some("night-garden")
        );
        assert_eq!(ask("b", ImportChoice::AsSingletons), None);
        // The row itself asks about whatever is kept now.
        assert_eq!(ask("a", ImportChoice::Auto), None);
    }

    #[test]
    fn nothing_of_one_account_is_left_for_the_next() {
        thread_local! {
            static ANSWER: RefCell<Option<oneshot::Receiver<()>>> = const { RefCell::new(None) };
        }
        for is_late in [false, true] {
            let mut dom = VirtualDom::new(|| {
                let downloads = use_signal(|| panel(vec![kept("Unsure.flac")]));
                let cards = use_memo(move || transfer_cards(downloads.read().values()));
                let load_choices = use_callback(
                    |_: String| -> Pin<Box<dyn Future<Output = Result<MatchChoices, String>>>> {
                        let found = MatchChoices {
                            kind: shared::download::MatchKind::Album,
                            candidates: vec![],
                            missing_tags: false,
                            job: None,
                            files: None,
                        };
                        Box::pin(async move { Ok(found) })
                    },
                );
                let import = use_callback(
                    |_: ImportRequest| -> Pin<Box<dyn Future<Output = Result<(), RefusedRequest>>>> {
                        let answer = ANSWER.take().unwrap();
                        Box::pin(async move {
                            answer.await.unwrap();
                            Err("That link does not fit.".to_string().into())
                        })
                    },
                );
                let requests = TransferRequests {
                    load_choices,
                    import,
                    ..use_page_requests(downloads)
                };
                let hosted = use_hosted_list(cards, vec![], AcquireHandlers::default(), requests);
                rsx! { HostedTransfers { hosted, empty: rsx! {}, shown: true } }
            });
            let html = |dom: &VirtualDom| dioxus_ssr::render(dom);
            let field = "MusicBrainz release link or ID";
            let refused = "That link does not fit.";
            // The dots are built before the button.
            let button = crate::listeners(&mut dom, "click")[1];
            let picker = crate::click_and_find(&mut dom, button, "click");
            dom.in_scope(ScopeId::ROOT, || {
                edit_match_draft("Unsure.flac", |draft| draft.link = "typed by A".into())
            });
            crate::settle_and_find(&mut dom, "click");
            let (server, answer) = oneshot::channel();
            ANSWER.set(Some(answer));
            // Its listener reads the matches first.
            std::thread::sleep(std::time::Duration::from_millis(500));
            for target in picker {
                crate::click(&mut dom, target);
            }
            assert!(ANSWER.take().is_none(), "it was sent: {}", html(&dom));
            let mut server = Some(server);
            if !is_late {
                server.take().unwrap().send(()).unwrap();
                crate::settle_and_find(&mut dom, "click");
                assert!(html(&dom).contains(refused), "{}", html(&dom));
            }

            dom.in_scope(ScopeId::ROOT, forget_transfers);
            let built = crate::settle_and_find(&mut dom, "click");
            let page = html(&dom);
            assert!(!page.contains(field) && !page.contains(refused), "{page}");
            if let Some(server) = server {
                server.send(()).unwrap();
                crate::settle_and_find(&mut dom, "click");
            }
            crate::click(&mut dom, built[1]);
            let page = html(&dom);
            assert!(page.contains(field), "{page}");
            assert!(
                !page.contains("typed by A") && !page.contains(refused),
                "{page}"
            );
        }
    }

    // A notice stays for as long as the timer of a runtime says.
    #[tokio::test]
    async fn only_the_account_that_asked_is_told_that_nothing_is_kept() {
        type Handlers = (ImportRequester, ChoicesLoader);
        thread_local! {
            static ANSWER: RefCell<Option<oneshot::Receiver<ServerFnError>>> =
                const { RefCell::new(None) };
            static HANDLERS: RefCell<Option<Handlers>> = const { RefCell::new(None) };
        }
        async fn refuse<T>() -> Result<T, ServerFnError> {
            Err(ANSWER.take().unwrap().await.unwrap())
        }
        const SERVER: ImportServer = ImportServer {
            import: |_| Box::pin(refuse()),
            choices: |_| Box::pin(refuse()),
        };
        for (imports, is_left) in [(false, false), (false, true), (true, false), (true, true)] {
            let mut dom = VirtualDom::new(|| {
                let notices = crate::use_notices();
                let downloads = use_signal(|| panel(vec![kept("a")]));
                let requests = use_requests_to(SERVER, downloads);
                use_hook(|| {
                    LIST.set(Some(downloads));
                    HANDLERS.set(Some((requests.import, requests.load_choices)));
                });
                rsx! { crate::FloatingNotice { notices } }
            });
            dom.rebuild_in_place();
            let (server, answer) = oneshot::channel();
            ANSWER.set(Some(answer));
            dom.in_scope(ScopeId::ROOT, || {
                let (import, load) = HANDLERS.with_borrow(|handlers| handlers.unwrap());
                spawn(async move {
                    if imports {
                        let request = ImportRequest {
                            item: "a".into(),
                            choice: ImportChoice::Auto,
                            job: None,
                        };
                        let _ = import.call(request).await;
                    } else {
                        let _ = load.call("a".into()).await;
                    }
                });
            });
            crate::settle_and_find(&mut dom, "click");
            assert!(ANSWER.with_borrow(Option::is_none), "asked nothing");
            if is_left {
                dom.in_scope(ScopeId::ROOT, || {
                    forget_transfers();
                    // The next one keeps something of the same name.
                    let mut rows = LIST.with_borrow(|list| list.unwrap());
                    rows.set(panel(vec![kept("a")]));
                });
            }
            let gone = refused(
                FailureCode::ImportFilesGone,
                "The kept files are gone",
                KeptImport::Gone,
            );
            assert!(server.send(gone).is_ok());
            crate::settle_and_find(&mut dom, "click");
            let page = dioxus_ssr::render(&dom);
            let is_told = page.contains("are gone or have changed");
            assert_eq!(is_told, !is_left, "imports {imports}: {page}");
            let is_kept = dom.in_runtime(|| {
                let rows = LIST.with_borrow(|list| list.unwrap());
                let is_kept = rows.peek()["a"].retryable;
                is_kept
            });
            assert_eq!(is_kept, is_left, "imports {imports}");
        }
    }

    #[test]
    fn the_dots_of_a_failed_song_are_about_that_song_alone() {
        let album = || {
            (every_ending().into_iter())
                .filter(|row| row.item.starts_with("album/"))
                .collect()
        };
        for (from_last, then) in [(2, "details"), (1, "gone")] {
            let mut dom = inline(album());
            let lead = *crate::listeners(&mut dom, "click").last().unwrap();
            let dots = crate::click_and_find(&mut dom, lead, "click");
            let items = crate::click_and_find(&mut dom, *dots.last().unwrap(), "click");
            assert_eq!(
                dioxus_ssr::render(&dom)
                    .matches("role=\"menuitem\"")
                    .count(),
                2
            );
            crate::click(&mut dom, items[items.len() - from_last]);
            let html = dioxus_ssr::render(&dom);
            if then == "details" {
                assert!(html.contains("Details for failed"), "{html}");
                assert!(!html.contains("Details for Night Garden"), "{html}");
                assert_eq!(left(&dom).len(), 3);
            } else {
                assert_eq!(left(&dom), ["album/listed", "album/match"]);
            }
        }
    }

    #[test]
    fn details_stay_until_they_are_closed_while_their_row_comes_and_goes() {
        let song = || {
            row(
                "Hollow Pines/Night Garden/01 Cold Frame.flac",
                DownloadState::InProgress,
            )
        };
        let show = |dom: &mut VirtualDom, rows: Vec<DownloadProgress>| {
            let mut list = LIST.with(|list| list.borrow().unwrap());
            dom.in_scope(ScopeId::ROOT, || list.set(panel(rows)));
            crate::settle_and_find(dom, "click")
        };
        let mut dom = inline(vec![song()]);
        let clicks = crate::listeners(&mut dom, "click");
        let opened = crate::click_and_find(&mut dom, *clicks.last().unwrap(), "click");
        let is_open = |dom: &VirtualDom| dioxus_ssr::render(dom).contains("Details for Cold Frame");
        assert!(is_open(&dom));
        show(&mut dom, vec![]);
        assert!(is_open(&dom));
        crate::click(&mut dom, *opened.last().unwrap());
        assert!(!is_open(&dom));
        show(&mut dom, vec![song()]);
        assert!(!is_open(&dom));
    }

    fn page_that_is(freshness: Freshness, rows: Vec<DownloadProgress>) -> VirtualDom {
        let mut dom = VirtualDom::new_with_props(
            |(freshness, rows): (Freshness, Vec<DownloadProgress>)| {
                status::testing::use_list_that_is(freshness);
                let downloads = use_signal(|| panel(rows));
                rsx! { InlineTransfers { downloads, shown: true } }
            },
            (freshness, rows),
        );
        dom.rebuild_in_place();
        dom
    }

    #[test]
    fn a_list_is_called_empty_only_once_a_whole_one_came() {
        let says = |freshness| {
            let html = dioxus_ssr::render(&page_that_is(freshness, vec![]));
            let known = [
                "Checking transfers…",
                "Reconnecting…",
                "Waiting for the latest transfer list.",
                "Retry now",
                "No active transfers",
            ];
            (known.into_iter())
                .filter(|words| html.contains(words))
                .collect::<Vec<_>>()
        };
        assert_eq!(says(Freshness::Asking), ["Checking transfers…"]);
        assert_eq!(
            says(Freshness::Unanswered),
            [
                "Reconnecting…",
                "Waiting for the latest transfer list.",
                "Retry now"
            ]
        );
        for known in [Freshness::Live, Freshness::Stale] {
            assert_eq!(says(known), ["No active transfers"], "{known:?}");
        }
        // A row of its own is shown before the list.
        let song = "Hollow Pines/Night Garden/01 Cold Frame.flac";
        let queued = vec![row(song, DownloadState::Queued)];
        let listed = dioxus_ssr::render(&page_that_is(Freshness::Asking, queued));
        assert!(listed.contains(">Cold Frame<"), "{listed}");
        assert!(!listed.contains(">Checking transfers…<"), "{listed}");
    }

    #[test]
    fn an_old_download_says_its_last_share_and_no_speed() {
        let song = DownloadProgress {
            percent: 41.0,
            speed: 2_000_000.0,
            ..row("Cold Frame.flac", DownloadState::InProgress)
        };
        let mut dom = page_that_is(Freshness::Live, vec![song]);
        let details = *crate::listeners(&mut dom, "click").last().unwrap();
        crate::click(&mut dom, details);
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("Downloading 41%"), "{html}");
        assert!(html.contains("MB/s"), "{html}");

        status::testing::becomes(&mut dom, Freshness::Stale);
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("Details for Cold Frame"), "{html}");
        assert!(html.contains("Last update · 41%"), "{html}");
        assert!(!html.contains("Downloading 41%"), "{html}");
        assert!(!html.contains("MB/s"), "{html}");
    }
}
