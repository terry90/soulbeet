use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;

use dioxus::prelude::*;
use shared::download::{
    apply_discard, batch_album, clear_history, dismiss_rows, DownloadProgress, DownloadState,
    ImportChoice, ImportRefusal, KeptImport, MatchChoices,
};
use soulbeet_i18n::use_i18n;

mod diagnostics;
mod discard;
mod item;
mod picker;
use api::CancelDownloadRequest;
pub use diagnostics::JobDiagnosticsPanel;
pub use discard::{
    read_discard, read_preview, DiscardAnswer, DiscardRequests, DiscardReview, DiscardTarget,
};
use item::{DownloadAlbumCard, DownloadItem};
pub use item::{ImportActions, ImportHandler};
pub use picker::{ChoicesLoader, MatchPicker};

use crate::{
    friendly_error, Auth, IconArrowRight, IconDownload, IconLoader, IconRefreshCw, IconShieldAlert,
    IconSparkles, IconX,
};

/// Lightweight UI representation of an active or attention-needing Instant Play (`Acquire & Play`)
/// request rendered inline inside both the top-bar Transfers drawer and Activity > Transfers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcquireTransferRow {
    pub key: String,
    pub title: String,
    pub artist: String,
    pub stage_label: String,
    pub needs_attention: bool,
    pub is_failed: bool,
    pub can_pick_source: bool,
    pub status_detail: Option<String>,
}

fn sort_acquire_rows(items: &[AcquireTransferRow]) -> Vec<AcquireTransferRow> {
    let mut rows = items.to_vec();
    rows.sort_by(|a, b| {
        let rank = |r: &AcquireTransferRow| -> u8 {
            if r.needs_attention {
                0
            } else if r.is_failed {
                1
            } else {
                2
            }
        };
        rank(a)
            .cmp(&rank(b))
            .then_with(|| a.artist.to_lowercase().cmp(&b.artist.to_lowercase()))
            .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
    });
    rows
}

#[component]
fn AcquireTransfersSection(
    items: Vec<AcquireTransferRow>,
    #[props(default)] on_pick_source: Option<EventHandler<String>>,
    #[props(default)] on_retry: Option<EventHandler<String>>,
    #[props(default)] on_dismiss: Option<EventHandler<String>>,
) -> Element {
    let t = use_i18n();
    if items.is_empty() {
        return rsx! {};
    }
    let sorted = sort_acquire_rows(&items);
    rsx! {
        div { class: "space-y-2",
            div { class: "flex items-center justify-between gap-2 px-0.5",
                span { class: "inline-flex items-center gap-1.5 tabular-nums-mono text-[11px] font-semibold uppercase tracking-wider text-beet-text-tertiary",
                    IconSparkles { size: 12, class: "text-beet-accent-text".to_string() }
                    "{t.downloads_instant_play()}"
                }
                span { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary",
                    "{sorted.len()}"
                }
            }
            for item in sorted {
                {
                    let card_cls = if item.needs_attention {
                        "rounded-[12px] bg-beet-surface border border-beet-gold/45 p-3 space-y-2.5"
                    } else if item.is_failed {
                        "rounded-[12px] bg-beet-surface border border-beet-crimson-text/35 p-3 space-y-2.5"
                    } else {
                        "rounded-[12px] bg-beet-surface border border-beet-accent/30 p-3 space-y-2.5"
                    };
                    let badge_cls = if item.needs_attention {
                        "bg-beet-gold-surface border border-beet-gold/35 text-beet-gold"
                    } else if item.is_failed {
                        "bg-beet-crimson-surface border border-beet-crimson-text/35 text-beet-crimson-text"
                    } else {
                        "bg-beet-accent-surface border border-beet-accent/30 text-beet-accent-text"
                    };
                    let key_pick = item.key.clone();
                    let key_retry = item.key.clone();
                    let key_dismiss = item.key.clone();
                    rsx! {
                        div {
                            key: "acq-{item.key}",
                            class: "{card_cls}",
                            div { class: "flex items-start justify-between gap-2 min-w-0",
                                div { class: "min-w-0 flex-1",
                                    p { class: "text-[13px] font-semibold text-beet-text-primary truncate leading-snug",
                                        "{item.title}"
                                    }
                                    p { class: "text-[12px] text-beet-text-secondary truncate",
                                        "{item.artist}"
                                    }
                                }
                                span { class: "inline-flex items-center gap-1 px-2 py-0.5 rounded-full tabular-nums-mono text-[10px] font-semibold shrink-0 {badge_cls}",
                                    if !item.needs_attention && !item.is_failed {
                                        IconLoader { size: 10 }
                                    }
                                    "{item.stage_label}"
                                }
                            }
                            if let Some(detail) = item.status_detail.as_deref().filter(|d| !d.trim().is_empty()) {
                                p { class: "text-[12px] text-beet-text-secondary leading-relaxed",
                                    "{detail}"
                                }
                            }
                            if item.needs_attention || item.is_failed {
                                div { class: "flex flex-wrap items-center gap-2 pt-0.5",
                                    if item.can_pick_source {
                                        if let Some(pick_cb) = on_pick_source {
                                            button {
                                                r#type: "button",
                                                class: "inline-flex items-center justify-center gap-1.5 min-h-[44px] sm:min-h-0 sm:h-8 px-3 rounded-[8px] bg-beet-gold text-beet-sunken hover:brightness-105 text-[12px] font-semibold cursor-pointer transition-[filter]",
                                                onclick: move |_| pick_cb.call(key_pick.clone()),
                                                "{t.downloads_pick_source()}"
                                            }
                                        }
                                    }
                                    if let Some(retry_cb) = on_retry {
                                        button {
                                            r#type: "button",
                                            class: "inline-flex items-center justify-center gap-1.5 min-h-[44px] sm:min-h-0 sm:h-8 px-3 rounded-[8px] bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:bg-beet-surface-highest text-[12px] font-medium cursor-pointer transition-colors",
                                            onclick: move |_| retry_cb.call(key_retry.clone()),
                                            IconRefreshCw { size: 12 }
                                            "{t.modal_retry()}"
                                        }
                                    }
                                    if let Some(dismiss_cb) = on_dismiss {
                                        button {
                                            r#type: "button",
                                            class: "inline-flex items-center justify-center gap-1 min-h-[44px] sm:min-h-0 sm:h-8 px-2.5 rounded-[8px] text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface-high text-[12px] font-medium cursor-pointer transition-colors ml-auto",
                                            onclick: move |_| dismiss_cb.call(key_dismiss.clone()),
                                            "{t.modal_dismiss()}"
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Grouped display entry in the transfers list: multi-track album batches collapse
/// into one card while standalone tracks remain individual cards.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum DownloadEntry {
    Single(Box<DownloadProgress>),
    AlbumBatch {
        batch_id: String,
        label: String,
        rows: Vec<DownloadProgress>,
    },
}

impl DownloadEntry {
    fn needs_attention(&self) -> bool {
        match self {
            Self::Single(row) => row_needs_attention(row),
            Self::AlbumBatch { rows, .. } => rows.iter().any(row_needs_attention),
        }
    }

    fn is_in_flight(&self) -> bool {
        match self {
            Self::Single(row) => row.in_flight(),
            Self::AlbumBatch { rows, .. } => rows.iter().any(DownloadProgress::in_flight),
        }
    }

    fn is_over(&self) -> bool {
        self.sort_priority() == 2
    }

    fn sort_priority(&self) -> u8 {
        if self.needs_attention() {
            0
        } else if self.is_in_flight() {
            1
        } else {
            2
        }
    }

    fn sort_key(&self) -> &str {
        match self {
            Self::Single(row) => &row.item,
            Self::AlbumBatch { label, .. } => label,
        }
    }
}

fn row_is_processing(row: &DownloadProgress) -> bool {
    matches!(
        row.state,
        DownloadState::Queued
            | DownloadState::InProgress
            | DownloadState::ImportQueued(_)
            | DownloadState::Importing
            | DownloadState::Completed
    )
}

fn row_needs_attention(row: &DownloadProgress) -> bool {
    match row.state {
        DownloadState::ImportSkipped => !item::is_already_in_library(row),
        DownloadState::Failed(_) => true,
        _ => false,
    }
}

/// Counts grouped album batches and standalone rows currently needing user attention
/// (`ImportSkipped` or `Failed`).
pub fn downloads_needs_attention_count(downloads: &HashMap<String, DownloadProgress>) -> usize {
    group_entries(downloads)
        .iter()
        .filter(|entry| entry.needs_attention())
        .count()
}

fn infer_batch_label(rows: &[DownloadProgress], fallback: &str) -> String {
    if let Some(label) = rows
        .iter()
        .filter_map(|r| r.batch_label.as_deref())
        .map(str::trim)
        .find(|s| !s.is_empty())
    {
        return label.to_string();
    }
    if let Some(first) = rows.first() {
        let normalized = first.item.replace('\\', "/");
        let parts: Vec<&str> = normalized.split('/').filter(|p| !p.is_empty()).collect();
        if parts.len() >= 3 {
            return format!("{} - {}", parts[parts.len() - 3], parts[parts.len() - 2]);
        }
        if parts.len() >= 2 {
            return parts[parts.len() - 2].to_string();
        }
    }
    fallback.to_string()
}

pub(crate) fn group_entries(downloads: &HashMap<String, DownloadProgress>) -> Vec<DownloadEntry> {
    group_entries_with_fallback(downloads, "Album Download")
}

fn group_entries_with_fallback(
    downloads: &HashMap<String, DownloadProgress>,
    album_fallback: &str,
) -> Vec<DownloadEntry> {
    let mut by_batch: BTreeMap<String, Vec<DownloadProgress>> = BTreeMap::new();
    let mut singles: Vec<DownloadProgress> = Vec::new();

    for row in downloads.values() {
        if let Some(bid) = row
            .batch_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            by_batch.entry(bid.to_string()).or_default().push(row.clone());
        } else {
            singles.push(row.clone());
        }
    }

    let mut entries: Vec<DownloadEntry> = Vec::new();
    for (batch_id, mut rows) in by_batch {
        rows.sort_by(|a, b| a.item.cmp(&b.item));
        if rows.len() > 1 {
            let label = infer_batch_label(&rows, album_fallback);
            entries.push(DownloadEntry::AlbumBatch {
                batch_id,
                label,
                rows,
            });
        } else if let Some(single) = rows.into_iter().next() {
            entries.push(DownloadEntry::Single(Box::new(single)));
        }
    }

    for single in singles {
        entries.push(DownloadEntry::Single(Box::new(single)));
    }

    entries.sort_by(|a, b| {
        a.sort_priority()
            .cmp(&b.sort_priority())
            .then_with(|| a.sort_key().cmp(b.sort_key()))
    });
    entries
}

async fn call_with_auth<T>(
    auth: Option<Auth>,
    fut: impl Future<Output = Result<T, ServerFnError>>,
) -> Result<T, ServerFnError> {
    match auth {
        Some(auth) => auth.call(fut).await,
        None => fut.await,
    }
}

#[derive(Clone, Copy)]
struct TransferActions {
    cancel_download: item::CancelHandler,
    import_again: item::ImportHandler,
    load_choices: ChoicesLoader,
}

fn use_transfer_actions(mut downloads_signal: Signal<HashMap<String, DownloadProgress>>) -> TransferActions {
    let auth = try_use_context::<Auth>();

    let cancel_download = use_callback(
        move |file: DownloadProgress| -> Pin<Box<dyn Future<Output = Result<(), String>>>> {
            let req = CancelDownloadRequest {
                id: file.id.clone(),
                source: file.source.clone(),
                backend: file.backend.clone(),
            };
            Box::pin(async move {
                call_with_auth(auth, api::cancel_download(req))
                    .await
                    .map_err(|e| friendly_error(&e))?;
                if let Some(entry) = downloads_signal.write().get_mut(&file.item) {
                    entry.state = DownloadState::Cancelled;
                }
                Ok(())
            })
        },
    );

    let mut fail =
        move |item: &str, error: &ServerFnError, from_picker: bool| match downloads_signal
            .write()
            .get_mut(item)
        {
            Some(entry) => show_failure(entry, error, from_picker),
            None => Failure::OnRow,
        };

    let import_again = use_callback(
        move |(item, choice): (String, ImportChoice)| -> Pin<Box<dyn Future<Output = Result<(), Failure>>>> {
            Box::pin(async move {
                let from_picker = sent_by_picker(&choice);
                call_with_auth(auth, api::retry_import(item.clone(), choice))
                    .await
                    .map_err(|e| fail(&item, &e, from_picker))
            })
        },
    );

    let load_choices = use_callback(
        move |item: String| -> Pin<Box<dyn Future<Output = Result<MatchChoices, Failure>>>> {
            Box::pin(async move {
                call_with_auth(auth, api::import_choices(item.clone()))
                    .await
                    .map_err(|e| fail(&item, &e, true))
            })
        },
    );

    TransferActions {
        cancel_download,
        import_again,
        load_choices,
    }
}

fn use_discard_requests(
    mut downloads: Signal<HashMap<String, DownloadProgress>>,
) -> DiscardRequests {
    let auth = try_use_context::<Auth>();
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
                let reply = read_discard(answer)?;
                apply_discard(&mut downloads.write(), &item, &reply);
                Ok(reply)
            })
        }),
    }
}

/// The songs that are over in an album that still has others to finish or decide.
#[component]
fn PartlyDone(title: String, done: usize, total: usize) -> Element {
    let t = use_i18n();
    let status = match done {
        0 => t.downloads_state_cancelled().to_string(),
        done => t.downloads_songs_done_of(total as u64, done),
    };
    rsx! {
        div { class: "flex flex-wrap items-baseline justify-between gap-x-3 gap-y-1 rounded-[12px] bg-beet-surface border border-beet-border-subtle px-4 py-3",
            span { class: "min-w-0 text-[14px] font-medium text-beet-text-primary [overflow-wrap:anywhere]", "{title}" }
            span { class: "text-[13px] text-beet-text-secondary", "{status}" }
        }
    }
}

/// What needs its listener, then what is moving, then what is over with the way to clear it.
#[component]
fn TransferList(
    downloads: Signal<HashMap<String, DownloadProgress>>,
    entries: Vec<DownloadEntry>,
    acquire_items: Vec<AcquireTransferRow>,
    on_pick_acquire_source: Option<EventHandler<String>>,
    on_retry_acquire: Option<EventHandler<String>>,
    on_dismiss_acquire: Option<EventHandler<String>>,
    on_discard: EventHandler<DiscardTarget>,
) -> Element {
    let t = use_i18n();
    let actions = use_transfer_actions(downloads);
    // The buttons that take rows off the list go with them.
    let mut list = use_signal(|| None::<Rc<MountedData>>);
    let on_dismiss = use_callback(move |items: Vec<String>| {
        dismiss_rows(&mut downloads.write(), &items);
        focus(list.peek().clone());
    });

    let history: Vec<String> = (downloads.read().values())
        .filter(|row| row.is_history())
        .map(|row| row.item.clone())
        .collect();
    let (over, open): (Vec<_>, Vec<_>) = entries.into_iter().partition(DownloadEntry::is_over);
    let partly_done: Vec<(String, String, usize, usize)> = open
        .iter()
        .filter_map(|entry| match entry {
            DownloadEntry::AlbumBatch {
                batch_id,
                label,
                rows,
            } => {
                let over: Vec<_> = rows.iter().filter(|row| row.is_history()).collect();
                let done = over
                    .iter()
                    .filter(|row| row.state != DownloadState::Cancelled)
                    .count();
                let album = batch_album(label).to_string();
                (!over.is_empty()).then(|| (batch_id.clone(), album, done, rows.len()))
            }
            DownloadEntry::Single(_) => None,
        })
        .collect();

    let card = move |entry: &DownloadEntry| match entry {
        DownloadEntry::AlbumBatch {
            batch_id,
            label,
            rows,
        } => rsx! {
            DownloadAlbumCard {
                key: "batch-{batch_id}",
                batch_id: batch_id.clone(),
                label: label.clone(),
                rows: rows.clone(),
                on_cancel: actions.cancel_download,
                on_import: actions.import_again,
                on_load_choices: actions.load_choices,
                on_discard,
                on_dismiss,
            }
        },
        DownloadEntry::Single(file) => rsx! {
            DownloadItem {
                key: "{file.item}",
                file: (**file).clone(),
                on_cancel: actions.cancel_download,
                on_import: actions.import_again,
                on_load_choices: actions.load_choices,
                on_discard,
                on_dismiss,
            }
        },
    };

    rsx! {
        div {
            class: "space-y-3 outline-none",
            tabindex: "-1",
            "data-focus-list": "",
            onmounted: move |e| list.set(Some(e.data())),
            AcquireTransfersSection {
                items: acquire_items,
                on_pick_source: on_pick_acquire_source,
                on_retry: on_retry_acquire,
                on_dismiss: on_dismiss_acquire,
            }
            for entry in open.iter() {
                {card(entry)}
            }
            if !over.is_empty() || !history.is_empty() {
                section { "data-testid": "completed-transfers", class: "space-y-3 pt-3",
                    div { class: "flex flex-wrap items-center justify-between gap-x-3 gap-y-2",
                        h3 { class: "text-[15px] font-semibold text-beet-text-primary",
                            "{t.downloads_state_completed()}"
                        }
                        if !history.is_empty() {
                            button {
                                r#type: "button",
                                class: "inline-flex items-center justify-center min-h-11 px-4 rounded-full border border-beet-border-default text-[13px] font-medium text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high transition-colors cursor-pointer",
                                onclick: {
                                    let history = history.clone();
                                    move |_| {
                                        clear_history(&mut downloads.write(), &history);
                                        focus(list.peek().clone());
                                    }
                                },
                                "{t.downloads_clear_history_n(history.len())}"
                            }
                        }
                    }
                    for entry in over.iter() {
                        {card(entry)}
                    }
                    for (batch_id, title, done, total) in partly_done {
                        PartlyDone { key: "done-{batch_id}", title, done, total }
                    }
                    if !history.is_empty() {
                        p { class: "text-[13px] text-beet-text-secondary leading-relaxed",
                            "{t.downloads_clear_history_hint()}"
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn TransferStatusChips(
    processing_count: usize,
    imported_count: usize,
    #[props(default)] inline: bool,
) -> Element {
    let t = use_i18n();
    if processing_count == 0 && imported_count == 0 {
        return rsx! {};
    }
    let wrapper_class = if inline {
        "flex flex-wrap items-center gap-1.5"
    } else {
        "flex flex-wrap items-center gap-1.5 mt-1.5"
    };
    rsx! {
        div { class: "{wrapper_class}",
            if processing_count > 0 {
                span { class: "inline-flex items-center gap-1.5 px-2.5 py-0.5 rounded-full tabular-nums-mono text-[11px] font-medium bg-beet-leaf-surface text-beet-leaf-text border border-beet-leaf-solid/25",
                    span { class: "w-1.5 h-1.5 rounded-full bg-beet-leaf-solid shrink-0" }
                    "{t.downloads_active_count(processing_count)}"
                }
            }
            if imported_count > 0 {
                span { class: "inline-flex items-center gap-1 px-2.5 py-0.5 rounded-full tabular-nums-mono text-[11px] font-medium bg-beet-surface-high text-beet-text-secondary border border-beet-border-subtle",
                    "{t.downloads_in_library_count(imported_count)}"
                }
            }
        }
    }
}

#[component]
fn NeedsAttentionCallout(count: usize, #[props(default)] class: String) -> Element {
    let t = use_i18n();
    rsx! {
        div {
            role: "status",
            "data-testid": "needs-attention-badge",
            class: "rounded-[10px] bg-beet-gold/10 border border-beet-gold/25 px-3.5 py-2.5 flex items-center gap-2.5 text-[13px] text-beet-gold {class}",
            IconShieldAlert { size: 16, class: "shrink-0".to_string() }
            div { class: "min-w-0 leading-snug",
                span { class: "font-semibold", "{t.downloads_needs_attention_n(count)}" }
                span { class: "text-beet-gold/85 ml-1.5",
                    "{t.downloads_needs_attention_hint()}"
                }
            }
        }
    }
}

#[component]
fn TransfersEmptyState(#[props(default)] subtitle: Option<&'static str>) -> Element {
    let t = use_i18n();
    rsx! {
        div { class: "flex flex-col items-center justify-center text-center py-12 px-6 rounded-[12px] bg-beet-surface border border-beet-border-subtle",
            div { class: "w-11 h-11 rounded-full bg-beet-surface-high border border-beet-border-subtle flex items-center justify-center text-beet-text-tertiary mb-3",
                IconDownload { size: 18 }
            }
            p { class: "text-[14px] font-medium text-beet-text-primary",
                "{t.downloads_none_active()}"
            }
            if let Some(text) = subtitle {
                p { class: "mt-1 text-[13px] text-beet-text-secondary max-w-sm leading-relaxed",
                    "{text}"
                }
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
    /// Whether the initial download snapshot has arrived from the server.
    #[props(default = true)]
    pub loaded: bool,
}

#[component]
pub fn Downloads(mut props: DownloadsProps) -> Element {
    let t = use_i18n();
    let downloads_snapshot = props.downloads.read().clone();
    let entries = group_entries_with_fallback(&downloads_snapshot, t.downloads_album_fallback());

    let acquire_in_flight = props
        .acquire_items
        .iter()
        .filter(|a| !a.needs_attention && !a.is_failed)
        .count();
    let acquire_needs_attention = props
        .acquire_items
        .iter()
        .filter(|a| a.needs_attention || a.is_failed)
        .count();
    let processing_count = downloads_snapshot
        .values()
        .filter(|f| row_is_processing(f))
        .count()
        + acquire_in_flight;
    let needs_attention_count =
        entries.iter().filter(|e| e.needs_attention()).count() + acquire_needs_attention;
    let is_truly_empty = entries.is_empty() && props.acquire_items.is_empty();
    let imported_count = downloads_snapshot
        .values()
        .filter(|f| matches!(f.state, DownloadState::Imported) || item::is_already_in_library(f))
        .count();

    let requests = use_discard_requests(props.downloads);
    let mut reviewing = use_signal(|| None::<DiscardTarget>);

    // Keys and screen readers start in the drawer once it opens, and go
    // back to the toggle when it closes (including via external Escape):
    // focus left inside an inert drawer falls to the top of the page.
    let mut close_button = use_signal(|| None::<Rc<MountedData>>);
    let mut was_open = use_signal(|| false);
    use_effect(move || {
        let now_open = (props.is_open)();
        let prev_open = *was_open.peek();
        if now_open && !prev_open {
            focus(close_button.peek().clone());
        } else if !now_open && prev_open {
            focus(props.return_focus_to.peek().clone());
        }
        was_open.set(now_open);
    });
    let mut close_drawer = move || {
        props.is_open.set(false);
        focus(props.return_focus_to.peek().clone());
    };

    let open = (*props.is_open)();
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
        class: "fixed inset-0 z-50 flex justify-end duration-200 ease-out {modal_opacity} {visibility}",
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
          aria_label: "{t.downloads_active_transfers()}",
          class: "relative w-full max-w-md bg-beet-surface-low border-l border-beet-border-subtle h-full transform transition-transform duration-200 ease-out flex flex-col safe-top safe-bottom safe-right {panel_translate}",
          // Header
          div { class: "px-5 py-4 border-b border-beet-border-subtle flex justify-between items-center gap-3 shrink-0",
            div { class: "min-w-0",
              h3 { class: "text-[17px] font-semibold tracking-tight text-beet-text-primary leading-snug",
                "{t.downloads_active_transfers()}"
              }
              TransferStatusChips {
                processing_count,
                imported_count,
              }
            }
            button {
              r#type: "button",
              class: "w-10 h-10 rounded-full inline-flex items-center justify-center bg-beet-surface border border-beet-border-subtle text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high hover:border-beet-border-default transition-colors cursor-pointer shrink-0",
              aria_label: "{t.downloads_close_aria()}",
              onmounted: move |e| close_button.set(Some(e.data())),
              onclick: move |_| close_drawer(),
              IconX { size: 18 }
            }
          }

          if needs_attention_count > 0 {
            NeedsAttentionCallout {
              count: needs_attention_count,
              class: "mx-4 mt-3 shrink-0".to_string(),
            }
          }

          // Content
          div { class: "flex-1 overflow-y-auto studio-scrollbar px-4 py-4 space-y-3",
            if is_truly_empty {
              if !props.loaded {
                div {
                  role: "status",
                  aria_busy: "true",
                  class: "rounded-[12px] bg-beet-surface-low border border-beet-border-subtle p-4 flex items-center gap-2 text-[13px] text-beet-text-tertiary",
                  IconLoader { size: 14 }
                  span { "{t.downloads_loading_active()}" }
                }
              } else {
                TransfersEmptyState {
                  subtitle: Some(t.downloads_empty_drawer_hint()),
                }
              }
            } else {
              TransferList {
                downloads: props.downloads,
                entries,
                acquire_items: props.acquire_items.clone(),
                on_pick_acquire_source: props.on_pick_acquire_source,
                on_retry_acquire: props.on_retry_acquire,
                on_dismiss_acquire: props.on_dismiss_acquire,
                on_discard: move |target| reviewing.set(Some(target)),
              }
            }
          }

          if let Some(open_activity) = props.on_open_activity {
            div { class: "px-4 py-3 border-t border-beet-border-subtle shrink-0 flex",
              button {
                r#type: "button",
                class: "flex-1 inline-flex items-center justify-center gap-1.5 h-11 px-3.5 rounded-[10px] bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:bg-beet-surface-highest text-[13px] font-medium transition-colors cursor-pointer",
                onclick: move |_| {
                  close_drawer();
                  open_activity.call(());
                },
                span { "{t.nav_activity()}" }
                IconArrowRight { size: 13 }
              }
            }
          }
        }
      }
      // Outside the drawer, whose Escape would close it as well.
      if let Some(target) = reviewing() {
        DiscardReview { target, requests, on_close: move |_| reviewing.set(None) }
      }
    }
}

/// Full-width inline transfers list for the Activity view, sharing the exact same
/// Instant Play cards, grouped Album Cards, Match Picker, Needs Attention banner, and auth-wrapped actions.
#[component]
pub fn InlineTransfers(
    downloads: Signal<HashMap<String, DownloadProgress>>,
    #[props(default)] acquire_items: Vec<AcquireTransferRow>,
    #[props(default)] on_pick_acquire_source: Option<EventHandler<String>>,
    #[props(default)] on_retry_acquire: Option<EventHandler<String>>,
    #[props(default)] on_dismiss_acquire: Option<EventHandler<String>>,
    #[props(default = true)] loaded: bool,
) -> Element {
    let t = use_i18n();
    let downloads_snapshot = downloads.read().clone();
    let entries = group_entries_with_fallback(&downloads_snapshot, t.downloads_album_fallback());

    let acquire_in_flight = acquire_items
        .iter()
        .filter(|a| !a.needs_attention && !a.is_failed)
        .count();
    let acquire_needs_attention = acquire_items
        .iter()
        .filter(|a| a.needs_attention || a.is_failed)
        .count();
    let processing_count = downloads_snapshot
        .values()
        .filter(|f| row_is_processing(f))
        .count()
        + acquire_in_flight;
    let needs_attention_count =
        entries.iter().filter(|e| e.needs_attention()).count() + acquire_needs_attention;
    let is_truly_empty = entries.is_empty() && acquire_items.is_empty();
    let imported_count = downloads_snapshot
        .values()
        .filter(|f| matches!(f.state, DownloadState::Imported) || item::is_already_in_library(f))
        .count();

    let requests = use_discard_requests(downloads);
    let mut reviewing = use_signal(|| None::<DiscardTarget>);

    rsx! {
        div { class: "space-y-3",
            TransferStatusChips {
                processing_count,
                imported_count,
                inline: true,
            }

            if needs_attention_count > 0 {
                NeedsAttentionCallout { count: needs_attention_count }
            }

            if is_truly_empty {
                if !loaded {
                    div {
                        role: "status",
                        aria_busy: "true",
                        class: "rounded-[12px] bg-beet-surface-low border border-beet-border-subtle p-4 flex items-center gap-2 text-[13px] text-beet-text-tertiary",
                        IconLoader { size: 14 }
                        span { "{t.downloads_loading_active()}" }
                    }
                } else {
                    TransfersEmptyState {
                        subtitle: Some(t.downloads_empty_inline_hint()),
                    }
                }
            } else {
                TransferList {
                    downloads,
                    entries,
                    acquire_items,
                    on_pick_acquire_source,
                    on_retry_acquire,
                    on_dismiss_acquire,
                    on_discard: move |target| reviewing.set(Some(target)),
                }
            }
        }
        if let Some(target) = reviewing() {
            DiscardReview { target, requests, on_close: move |_| reviewing.set(None) }
        }
    }
}

/// Where a failed request from a row shows why.
#[derive(Debug, Clone, PartialEq)]
pub enum MatchPickerFailure {
    /// On the row's reason line.
    OnRow,
    /// In the picker that sent it, which stays.
    InPicker(String),
}

type Failure = MatchPickerFailure;

/// Moves keyboard focus to `element`, once it is mounted.
fn focus(element: Option<Rc<MountedData>>) {
    if let Some(element) = element {
        spawn(async move {
            let _ = element.set_focus(true).await;
        });
    }
}

/// Picks, tagged as-is, singletons fallback, and match loads come from the picker;
/// Retry and bare as-is from the row.
fn sent_by_picker(choice: &ImportChoice) -> bool {
    matches!(
        choice,
        ImportChoice::Candidate { .. }
            | ImportChoice::MusicBrainz(_)
            | ImportChoice::AsIsWithTags(_)
            | ImportChoice::AsSingletons
    )
}

/// What a refusal says the server still keeps for the row. None when the
/// request was not refused, or the refusal does not say.
fn kept_after(error: &ServerFnError) -> Option<KeptImport> {
    match error {
        ServerFnError::ServerError {
            code: api::REFUSAL_CODE,
            details: Some(details),
            ..
        } => serde_json::from_value::<ImportRefusal>(details.clone())
            .ok()
            .map(|refusal| refusal.kept),
        _ => None,
    }
}

/// Takes away what the server says it no longer keeps for the row, and
/// puts why on the reason line, unless the picker sent the request and
/// stays, which then shows it so the skip reason stays readable.
fn show_failure(row: &mut DownloadProgress, error: &ServerFnError, from_picker: bool) -> Failure {
    match kept_after(error) {
        Some(KeptImport::Gone) => row.retryable = false,
        Some(KeptImport::Kept) | None => {}
    }
    let message = friendly_error(error);
    if from_picker && row.retryable {
        return Failure::InPicker(message);
    }
    row.error = Some(message);
    Failure::OnRow
}

/// Rows by state, then by item so rows with the same state keep their place.
#[cfg(test)]
fn sorted_rows(downloads: &HashMap<String, DownloadProgress>) -> Vec<DownloadProgress> {
    let mut rows: Vec<DownloadProgress> = downloads.values().cloned().collect();
    rows.sort_by(|a, b| {
        a.state
            .partial_cmp(&b.state)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.item.cmp(&b.item))
    });
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use dioxus::fullstack::RequestError;
    use shared::failure::{FailureCode, RetryAdvice, Stage};

    fn row(item: &str, state: DownloadState) -> (String, DownloadProgress) {
        let p =
            DownloadProgress::queued(item.into(), "peer".into(), item.into(), 1).with_state(state);
        (item.to_string(), p)
    }

    /// The drawer's outer element as the server renders it.
    fn drawer(open: bool) -> String {
        let mut dom = VirtualDom::new_with_props(
            |open: bool| {
                let is_open = use_signal(|| open);
                let downloads = use_signal(HashMap::new);
                let return_focus_to = use_signal(|| None);
                rsx! { Downloads { is_open, downloads, return_focus_to } }
            },
            open,
        );
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        html[..html.find('>').unwrap()].to_string()
    }

    #[test]
    fn a_closed_drawer_is_hidden_and_inert_once_its_fade_ends() {
        let closed = drawer(false);
        assert!(closed.contains(" inert=true"), "{closed}");
        assert!(closed.contains(" invisible"), "{closed}");
        assert!(
            closed.contains("transition-[opacity,visibility]"),
            "{closed}"
        );
        let open = drawer(true);
        assert!(!open.contains("inert"), "{open}");
        assert!(!open.contains("invisible"), "{open}");
        // Shown at once, so its close button can take focus.
        assert!(open.contains(" transition-opacity"), "{open}");
        assert!(!open.contains("visibility"), "{open}");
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
        // The backdrop, then the close button.
        let clicks = crate::listeners(&mut dom, "click");
        assert_eq!(clicks.len(), 2);
        for (closer, focused) in [(clicks[1], 1), (clicks[0], 2)] {
            crate::click(&mut dom, closer);
            assert_eq!(TOGGLE_FOCUSED.with(|f| f.get()), focused);
            let html = dioxus_ssr::render(&dom);
            assert!(html.contains(" inert=true"), "{html}");
        }
    }

    #[test]
    fn equal_states_sort_by_item() {
        let map: HashMap<String, DownloadProgress> = [
            row("c", DownloadState::Imported),
            row("a", DownloadState::Imported),
            row("z", DownloadState::InProgress),
            row("b", DownloadState::Imported),
            row("d", DownloadState::ImportQueued(1)),
        ]
        .into_iter()
        .collect();
        let items: Vec<String> = sorted_rows(&map).into_iter().map(|r| r.item).collect();
        assert_eq!(items, ["z", "d", "a", "b", "c"]);
    }

    #[test]
    fn groups_multi_track_batches_and_keeps_singletons_separate() {
        let mut t1 = row("Artist/Album/01.flac", DownloadState::ImportSkipped).1
            .with_batch("batch-album".into(), "Artist - Album".into());
        t1.retryable = true;
        let mut t2 = row("Artist/Album/02.flac", DownloadState::ImportSkipped).1
            .with_batch("batch-album".into(), "Artist - Album".into());
        t2.retryable = true;
        let single_with_batch = row("Solo/01.flac", DownloadState::InProgress).1
            .with_batch("batch-solo".into(), "Solo".into());
        let single_no_batch = row("Other/01.flac", DownloadState::Imported).1;

        let map: HashMap<String, DownloadProgress> = [t1, t2, single_with_batch, single_no_batch]
            .into_iter()
            .map(|p| (p.item.clone(), p))
            .collect();

        let entries = group_entries(&map);
        assert_eq!(entries.len(), 3);
        // Needs attention batch comes first
        assert!(matches!(
            &entries[0],
            DownloadEntry::AlbumBatch { batch_id, label, rows }
            if batch_id == "batch-album" && label == "Artist - Album" && rows.len() == 2
        ));
        // In-flight singleton comes second
        assert!(matches!(&entries[1], DownloadEntry::Single(r) if r.item == "Solo/01.flac"));
        // Imported singleton comes last
        assert!(matches!(&entries[2], DownloadEntry::Single(r) if r.item == "Other/01.flac"));
        // Needs attention count groups the 2 skipped album tracks as 1 item needing attention
        assert_eq!(downloads_needs_attention_count(&map), 1);
    }

    #[test]
    fn drawer_shows_needs_attention_banner_and_grouped_album_card() {
        let mut t1 = row("Daft Punk/Discovery/01.flac", DownloadState::ImportSkipped).1
            .with_batch("b-disc".into(), "Daft Punk - Discovery".into());
        t1.retryable = true;
        t1.error = Some("No close match (2 candidates)".into());
        let mut t2 = row("Daft Punk/Discovery/02.flac", DownloadState::ImportSkipped).1
            .with_batch("b-disc".into(), "Daft Punk - Discovery".into());
        t2.retryable = true;

        let mut dom = VirtualDom::new_with_props(
            |rows: Vec<DownloadProgress>| {
                let is_open = use_signal(|| true);
                let downloads = use_signal(|| {
                    rows.into_iter()
                        .map(|r| (r.item.clone(), r))
                        .collect::<HashMap<_, _>>()
                });
                let return_focus_to = use_signal(|| None);
                rsx! { Downloads { is_open, downloads, return_focus_to } }
            },
            vec![t1, t2],
        );
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("Needs Attention (1)"), "{html}");
        assert_eq!(html.matches("Needs Attention (1)").count(), 1, "{html}");
        assert!(html.contains("Daft Punk - Discovery"), "{html}");
        assert!(html.contains("Show 2 tracks"), "{html}");
        assert_eq!(html.matches("Show matches").count(), 1, "{html}");
    }

    #[test]
    fn empty_drawer_hides_zero_active_and_exposes_dialog_semantics() {
        let mut dom = VirtualDom::new(|| {
            let is_open = use_signal(|| true);
            let downloads = use_signal(HashMap::new);
            let return_focus_to = use_signal(|| None);
            rsx! { Downloads { is_open, downloads, return_focus_to } }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(!html.contains("0 Active"), "{html}");
        assert!(html.contains("role=\"dialog\""), "{html}");
        assert!(html.contains("aria-modal=\"true\""), "{html}");
        assert!(html.contains("aria-label=\"Active Transfers\""), "{html}");

        // Closed drawer must not expose role="dialog" so global shortcut guards stay unblocked.
        let mut closed_dom = VirtualDom::new(|| {
            let is_open = use_signal(|| false);
            let downloads = use_signal(HashMap::new);
            let return_focus_to = use_signal(|| None);
            rsx! { Downloads { is_open, downloads, return_focus_to } }
        });
        closed_dom.rebuild_in_place();
        let closed_html = dioxus_ssr::render(&closed_dom);
        assert!(
            !closed_html.contains("role=\"dialog\""),
            "closed drawer must not expose role=dialog: {closed_html}"
        );
    }

    #[test]
    fn already_in_library_skips_are_excluded_from_needs_attention_count() {
        let mut already_single = row("Lib/01.flac", DownloadState::ImportSkipped).1;
        already_single.skip = Some(shared::download::SkipKind::AlreadyInLibrary);

        let mut already_batch_1 = row("Album/01.flac", DownloadState::ImportSkipped).1
            .with_batch("batch-already".into(), "Existing Album".into());
        already_batch_1.skip = Some(shared::download::SkipKind::AlreadyInLibrary);
        let mut already_batch_2 = row("Album/02.flac", DownloadState::ImportSkipped).1
            .with_batch("batch-already".into(), "Existing Album".into());
        already_batch_2.skip = Some(shared::download::SkipKind::AlreadyInLibrary);

        let mut real_skip = row("Needs/01.flac", DownloadState::ImportSkipped).1;
        real_skip.skip = Some(shared::download::SkipKind::NoMatch {
            candidates: Some(2),
        });
        real_skip.retryable = true;

        let map: HashMap<String, DownloadProgress> = [
            already_single,
            already_batch_1,
            already_batch_2,
            real_skip,
        ]
        .into_iter()
        .map(|p| (p.item.clone(), p))
        .collect();

        assert_eq!(downloads_needs_attention_count(&map), 1);
    }

    #[test]
    fn drawer_shows_acquire_items_and_never_empty_state_when_attention_needed() {
        let mut dom = VirtualDom::new(|| {
            let is_open = use_signal(|| true);
            let downloads = use_signal(HashMap::new);
            let return_focus_to = use_signal(|| None);
            let acquire_items = vec![
                AcquireTransferRow {
                    key: "k1".into(),
                    title: "Roygbiv".into(),
                    artist: "Boards of Canada".into(),
                    stage_label: "Choose Source".into(),
                    needs_attention: true,
                    is_failed: false,
                    can_pick_source: true,
                    status_detail: Some("We were not sure which version matched best.".into()),
                },
                AcquireTransferRow {
                    key: "k2".into(),
                    title: "Daydreaming".into(),
                    artist: "Radiohead".into(),
                    stage_label: "Failed".into(),
                    needs_attention: false,
                    is_failed: true,
                    can_pick_source: false,
                    status_detail: Some("No matching source found.".into()),
                },
            ];
            rsx! {
                Downloads {
                    is_open,
                    downloads,
                    return_focus_to,
                    acquire_items,
                    on_pick_acquire_source: Some(EventHandler::new(|_| {})),
                    on_retry_acquire: Some(EventHandler::new(|_| {})),
                }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("Needs Attention (2)"), "{html}");
        assert!(!html.contains("No active transfers"), "{html}");
        assert!(html.contains("Roygbiv"), "{html}");
        assert!(html.contains("Pick source"), "{html}");
    }

    fn kept_skip() -> DownloadProgress {
        DownloadProgress {
            error: Some("No close match (2 candidates)".into()),
            retryable: true,
            ..row("a", DownloadState::ImportSkipped).1
        }
    }

    /// A refusal as the client gets it: built by the server's helper and
    /// sent through JSON.
    fn refused(message: &str, kept: KeptImport) -> ServerFnError {
        let refusal = ImportRefusal {
            failure: shared::failure::Failure::new(
                FailureCode::ImportChoiceInvalid,
                Stage::Input,
                RetryAdvice::NeedsDecision,
                message,
            ),
            kept,
        };
        let sent = serde_json::to_value(api::import_refusal_error(refusal)).unwrap();
        serde_json::from_value(sent).unwrap()
    }

    fn every_choice() -> [ImportChoice; 5] {
        [
            ImportChoice::Auto,
            ImportChoice::AsIs,
            ImportChoice::AsSingletons,
            ImportChoice::Candidate {
                data_source: "MusicBrainz".into(),
                id: "r1".into(),
            },
            ImportChoice::MusicBrainz("https://musicbrainz.org/release/x".into()),
        ]
    }

    fn after(choice: &ImportChoice, error: &ServerFnError) -> (DownloadProgress, Failure) {
        let mut row = kept_skip();
        let failure = show_failure(&mut row, error, sent_by_picker(choice));
        (row, failure)
    }

    #[test]
    fn the_server_says_what_a_refusal_keeps() {
        let kept = KeptImport::Kept;
        assert_eq!(kept_after(&refused("x", kept)), Some(kept));
        let plain = api::failure_error(shared::failure::Failure::new(
            FailureCode::UnknownHandle,
            Stage::Input,
            RetryAdvice::NotRetryable,
            "Folder not found",
        ));
        assert_eq!(kept_after(&plain), None);
        let ServerFnError::ServerError {
            message, details, ..
        } = refused("Nothing to retry", KeptImport::Gone)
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
    fn a_refusal_that_dropped_the_job_takes_every_action_away() {
        for message in ["Nothing to retry", "The kept files are gone"] {
            for choice in every_choice() {
                let (row, failure) = after(&choice, &refused(message, KeptImport::Gone));
                assert_eq!(failure, Failure::OnRow, "{choice:?}");
                assert_eq!(row.error.as_deref(), Some(message));
                assert!(!row.retryable, "{choice:?}");
            }
        }
    }

    #[test]
    fn a_refusal_of_a_kept_import_without_matches_shows_in_the_picker_that_sent_it() {
        let message = "This import has no matches to pick from";
        for choice in every_choice() {
            let (row, failure) = after(&choice, &refused(message, KeptImport::Kept));
            let expected = match sent_by_picker(&choice) {
                true => Failure::InPicker(message.into()),
                false => Failure::OnRow,
            };
            assert_eq!(failure, expected, "{choice:?}");
            assert!(row.retryable, "{choice:?}");
        }
    }

    #[test]
    fn a_refused_pick_keeps_every_action_and_shows_why_in_the_picker() {
        let text = "Track imports need a MusicBrainz recording, not a release";
        for choice in every_choice().into_iter().filter(sent_by_picker) {
            let (row, failure) = after(&choice, &refused(text, KeptImport::Kept));
            assert_eq!(failure, Failure::InPicker(text.into()), "{choice:?}");
            assert_eq!(row.error.as_deref(), Some("No close match (2 candidates)"));
            assert!(row.retryable);
        }
    }

    #[test]
    fn an_unreachable_server_changes_no_action() {
        let error = ServerFnError::Request(RequestError::Request("connection refused".into()));
        let text = "Could not reach the server. Check your connection.";
        let (row, failure) = after(&ImportChoice::Auto, &error);
        assert_eq!(failure, Failure::OnRow);
        assert_eq!(row.error.as_deref(), Some(text));
        assert!(row.retryable);

        // A failed pick or match load keeps the skip reason.
        let mut row = kept_skip();
        assert_eq!(
            show_failure(&mut row, &error, true),
            Failure::InPicker(text.into())
        );
        assert_eq!(row, kept_skip());
    }

    thread_local! {
        static LIST: std::cell::RefCell<Option<Signal<HashMap<String, DownloadProgress>>>> =
            const { std::cell::RefCell::new(None) };
        static REVIEWED: std::cell::RefCell<Vec<DiscardTarget>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }

    fn listed(rows: Vec<DownloadProgress>) -> VirtualDom {
        VirtualDom::new_with_props(
            |rows: Vec<DownloadProgress>| {
                let downloads = use_signal(|| {
                    (rows.iter().map(|row| (row.item.clone(), row.clone())))
                        .collect::<HashMap<_, _>>()
                });
                use_hook(|| LIST.with(|list| *list.borrow_mut() = Some(downloads)));
                rsx! {
                    TransferList {
                        downloads,
                        entries: group_entries(&downloads.read()),
                        acquire_items: vec![],
                        on_discard: |target| REVIEWED.with(|r| r.borrow_mut().push(target)),
                    }
                }
            },
            rows,
        )
    }

    fn left(dom: &VirtualDom) -> Vec<String> {
        dom.in_runtime(|| {
            let list = LIST.with(|list| list.borrow().unwrap());
            let mut items: Vec<String> = list.peek().keys().cloned().collect();
            items.sort();
            items
        })
    }

    /// One album with a song listed, one owned with its copy kept, one waiting for a match and one
    /// failed, then single songs of every ending.
    fn every_ending() -> Vec<DownloadProgress> {
        let of_album = |item: &str, state, skip, retryable| DownloadProgress {
            skip,
            retryable,
            ..row(item, state)
                .1
                .with_batch("b1".into(), "Hollow Pines - Night Garden".into())
        };
        use DownloadState::*;
        vec![
            of_album("album/listed", Imported, None, false),
            of_album("album/match", ImportSkipped, None, true),
            of_album("album/failed", Failed("peer offline".into()), None, false),
            DownloadProgress {
                skip: Some(shared::download::SkipKind::AlreadyInLibrary),
                retryable: true,
                ..row("owned copy kept", ImportSkipped).1
            },
            row("downloading", InProgress).1,
            row("failed", Failed("peer offline".into())).1,
            row("listed", Imported).1,
            row("cancelled", Cancelled).1,
        ]
    }

    #[test]
    fn no_single_click_takes_an_unfinished_song_off_the_list() {
        let every = {
            let mut items: Vec<String> = every_ending().into_iter().map(|row| row.item).collect();
            items.sort();
            items
        };
        let clicks = crate::listeners(&mut listed(every_ending()), "click").len();
        let mut changes = Vec::new();
        for nth in 0..clicks {
            let mut dom = listed(every_ending());
            let target = crate::listeners(&mut dom, "click")[nth];
            crate::click(&mut dom, target);
            let left = left(&dom);
            let taken: Vec<String> = (every.iter().filter(|i| !left.contains(i)))
                .cloned()
                .collect();
            if !taken.is_empty() {
                changes.push((taken, dioxus_ssr::render(&dom)));
            }
        }
        changes.sort_by_key(|(taken, _)| taken.len());
        let taken: Vec<&Vec<String>> = changes.iter().map(|(taken, _)| taken).collect();
        // A failed download goes by itself. Only the songs with nothing left to do go together.
        assert_eq!(
            taken,
            [
                &vec!["failed".to_string()],
                &vec!["cancelled".into(), "listed".into()]
            ]
        );

        // The album still counts the song cleared from it, and no longer offers to clear it.
        let cleared = &changes[1].1;
        assert!(cleared.contains("1/3 tracks in library"), "{cleared}");
        assert!(cleared.contains("Show 2 tracks"), "{cleared}");
        assert!(!cleared.contains("Clear history"), "{cleared}");
        // The review of the copy kept for an owned song was only opened.
        let reviewed = REVIEWED.with(|r| r.borrow().clone());
        assert_eq!(reviewed.len(), 1, "{reviewed:?}");
        assert_eq!(reviewed[0].item, "owned copy kept");
    }

    #[test]
    fn clear_history_counts_finished_songs_and_hides_at_none() {
        let html = |rows| {
            let mut dom = listed(rows);
            dom.rebuild_in_place();
            dioxus_ssr::render(&dom)
        };
        let some = html(every_ending());
        assert!(some.contains("Clear history (3)"), "{some}");
        assert!(
            some.contains("Clearing history keeps the music in your library."),
            "{some}"
        );
        assert!(some.contains("1 of 3 songs"), "{some}");
        let open = html(vec![kept_skip(), row("q", DownloadState::Queued).1]);
        assert!(
            !open.contains("Clear history") && !open.contains("Completed"),
            "{open}"
        );
    }

    #[test]
    fn an_album_names_the_songs_it_still_keeps_files_of() {
        let of_album = |item: &str, state, retryable| DownloadProgress {
            retryable,
            ..row(item, state)
                .1
                .with_batch("b1".into(), "Hollow Pines - Night Garden".into())
        };
        let mut dom = listed(vec![
            of_album(
                "Night Garden\\01 Cold Frame.flac",
                DownloadState::ImportSkipped,
                true,
            ),
            of_album(
                "Night Garden\\02 Greenhouse Radio.flac",
                DownloadState::ImportSkipped,
                true,
            ),
            of_album(
                "Night Garden\\03 Moth Lantern.flac",
                DownloadState::Imported,
                false,
            ),
        ]);
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(
            html.contains(">01 Cold Frame · 02 Greenhouse Radio<"),
            "{html}"
        );
    }

    #[test]
    fn inline_transfers_shows_loading_placeholder_before_initial_snapshot() {
        let mut dom = VirtualDom::new(|| {
            let downloads = use_signal(HashMap::new);
            rsx! {
                InlineTransfers {
                    downloads,
                    loaded: false,
                }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("Loading active transfers..."), "{html}");
        assert!(html.contains("aria-busy=\"true\""), "{html}");
        assert!(!html.contains("No active transfers"), "{html}");
    }

    #[test]
    fn inline_transfers_shows_empty_state_when_loaded_and_empty() {
        let mut dom = VirtualDom::new(|| {
            let downloads = use_signal(HashMap::new);
            rsx! {
                InlineTransfers {
                    downloads,
                }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("No active transfers"), "{html}");
        assert!(!html.contains("Loading active transfers..."), "{html}");
    }

    #[test]
    fn inline_transfers_renders_rows_when_present_even_if_loaded_is_false() {
        let mut dom = VirtualDom::new(|| {
            let downloads = use_signal(|| {
                let mut map = HashMap::new();
                let (k, v) = row("Artist/Album/01 Track.flac", DownloadState::Queued);
                map.insert(k, v);
                map
            });
            rsx! {
                InlineTransfers {
                    downloads,
                    loaded: false,
                }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(!html.contains("Loading active transfers..."), "{html}");
        assert!(!html.contains("No active transfers"), "{html}");
        assert!(html.contains("01 Track.flac"), "{html}");
    }
}
