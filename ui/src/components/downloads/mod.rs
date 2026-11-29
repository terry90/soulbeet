use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;

use dioxus::logger::tracing::warn;
use dioxus::prelude::*;
use shared::download::{
    DownloadProgress, DownloadState, ImportChoice, ImportRefusal, IndexState, KeptImport,
    MatchChoices,
};

mod diagnostics;
mod item;
mod picker;
use api::CancelDownloadRequest;
pub use diagnostics::JobDiagnosticsPanel;
use item::{DiscardHandler, DownloadAlbumCard, DownloadItem};
pub use picker::{ChoicesLoader, MatchPicker};

use crate::{friendly_error, Auth, IconDownload, IconShieldAlert, IconX};

/// Whether clicking "Clear completed" may remove `file` from the transfers list.
/// Active in-flight transfers and retryable skipped/failed items needing user
/// attention are never cleared by "Clear completed".
fn is_clearable(file: &DownloadProgress) -> bool {
    match file.state {
        DownloadState::Queued
        | DownloadState::InProgress
        | DownloadState::Completed
        | DownloadState::ImportQueued(_)
        | DownloadState::Importing => false,
        DownloadState::Imported => file.index != Some(IndexState::Waiting),
        DownloadState::ImportSkipped => !file.retryable || item::is_already_in_library(file),
        DownloadState::Failed(_) => !file.retryable,
        DownloadState::Cancelled => true,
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
            Self::Single(row) => row_is_processing(row),
            Self::AlbumBatch { rows, .. } => rows.iter().any(row_is_processing),
        }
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

fn infer_batch_label(rows: &[DownloadProgress]) -> String {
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
    "Album Download".to_string()
}

pub(crate) fn group_entries(downloads: &HashMap<String, DownloadProgress>) -> Vec<DownloadEntry> {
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
            let label = infer_batch_label(&rows);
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
    discard_import: DiscardHandler,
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
    let discard_import: DiscardHandler = use_callback(
        move |(item, from_picker): (String, bool)| -> Pin<Box<dyn Future<Output = Result<(), Failure>>>> {
            Box::pin(async move {
                match call_with_auth(auth, api::discard_import_retry(item.clone())).await {
                    Ok(removed_items) => {
                        let mut map = downloads_signal.write();
                        for key in removed_items {
                            map.remove(&key);
                        }
                        map.remove(&item);
                        Ok(())
                    }
                    Err(e) => Err(fail(&item, &e, from_picker)),
                }
            })
        },
    );

    TransferActions {
        cancel_download,
        import_again,
        load_choices,
        discard_import,
    }
}

fn clear_finished_rows(
    mut downloads: Signal<HashMap<String, DownloadProgress>>,
    auth: Option<Auth>,
) {
    let mut cleared = Vec::new();
    downloads.write().retain(|item, file| {
        let clear = is_clearable(file);
        if clear {
            cleared.push(item.clone());
        }
        !clear
    });
    if !cleared.is_empty() {
        spawn(async move {
            if let Err(e) = call_with_auth(auth, api::forget_import_retries(cleared)).await {
                warn!("Could not drop import retries for cleared rows: {e}");
            }
        });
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
    /// Additional items needing attention from outside the downloads map
    /// (for example Acquire & Play manual source choices).
    #[props(default)]
    pub extra_needs_attention: usize,
}

#[component]
pub fn Downloads(mut props: DownloadsProps) -> Element {
    let auth = try_use_context::<Auth>();
    let downloads_snapshot = props.downloads.read().clone();
    let entries = group_entries(&downloads_snapshot);

    let processing_count = downloads_snapshot
        .values()
        .filter(|f| row_is_processing(f))
        .count();
    let needs_attention_count =
        entries.iter().filter(|e| e.needs_attention()).count() + props.extra_needs_attention;
    let imported_count = downloads_snapshot
        .values()
        .filter(|f| matches!(f.state, DownloadState::Imported) || item::is_already_in_library(f))
        .count();
    let clearable_count = downloads_snapshot
        .values()
        .filter(|f| is_clearable(f))
        .count();

    let actions = use_transfer_actions(props.downloads);

    // Keys and screen readers start in the drawer once it opens, and go
    // back to the toggle when it closes: focus left inside an inert drawer
    // falls to the top of the page.
    let mut close_button = use_signal(|| None::<Rc<MountedData>>);
    use_effect(move || {
        if (props.is_open)() {
            focus(close_button.peek().clone());
        }
    });
    let close_modal = move |_| {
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
        // Backdrop
        div {
          class: "absolute inset-0 bg-beet-sunken/75 backdrop-blur-xs cursor-pointer",
          onclick: close_modal,
        }

        // Panel
        div {
          "data-testid": "downloads-drawer-panel",
          class: "relative w-full max-w-md bg-beet-surface-low border-l border-beet-border-subtle h-full transform transition-transform duration-200 ease-out flex flex-col {panel_translate}",
          // Header
          div { class: "px-5 py-4 border-b border-beet-border-subtle flex justify-between items-start gap-3 shrink-0",
            div { class: "min-w-0",
              h3 { class: "text-[17px] font-semibold tracking-tight text-beet-text-primary leading-snug",
                "Active Transfers"
              }
              div { class: "flex flex-wrap items-center gap-1.5 mt-2",
                span {
                  class: if processing_count > 0 {
                      "inline-flex items-center gap-1.5 px-2 py-0.5 rounded-full tabular-nums-mono text-[11px] font-medium bg-beet-leaf-surface text-beet-leaf-glow border border-beet-leaf-solid/25"
                  } else {
                      "inline-flex items-center gap-1.5 px-2 py-0.5 rounded-full tabular-nums-mono text-[11px] font-medium bg-beet-surface text-beet-text-tertiary border border-beet-border-subtle"
                  },
                  if processing_count > 0 {
                    span { class: "w-1.5 h-1.5 rounded-full bg-beet-leaf-glow shrink-0" }
                  }
                  "{processing_count} Active"
                }
                if needs_attention_count > 0 {
                  span {
                    "data-testid": "needs-attention-badge",
                    class: "inline-flex items-center gap-1 px-2 py-0.5 rounded-full tabular-nums-mono text-[11px] font-semibold bg-beet-gold-surface text-beet-gold border border-beet-gold/35",
                    "Needs Attention ({needs_attention_count})"
                  }
                }
                if imported_count > 0 {
                  span { class: "inline-flex items-center gap-1 px-2 py-0.5 rounded-full tabular-nums-mono text-[11px] font-medium bg-beet-surface text-beet-text-secondary border border-beet-border-subtle",
                    "{imported_count} In Library"
                  }
                }
              }
            }
            button {
              r#type: "button",
              class: "w-8 h-8 rounded-[10px] inline-flex items-center justify-center text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high transition-colors cursor-pointer shrink-0",
              aria_label: "Close downloads",
              onmounted: move |e| close_button.set(Some(e.data())),
              onclick: close_modal,
              IconX { size: 16 }
            }
          }

          if needs_attention_count > 0 {
            div {
              role: "status",
              class: "mx-4 mt-3 px-3 py-2 rounded-[10px] bg-beet-gold-surface border border-beet-gold/35 flex items-center gap-2 text-[12px] text-beet-gold shrink-0",
              IconShieldAlert { size: 15, class: "shrink-0".to_string() }
              span { class: "leading-snug",
                "Needs Attention ({needs_attention_count}): review items waiting for a match or retry."
              }
            }
          }

          // Content
          div { class: "flex-1 overflow-y-auto studio-scrollbar px-4 py-4 space-y-3",
            if entries.is_empty() {
              div { class: "flex flex-col items-center justify-center text-center py-14 px-6 rounded-[12px] bg-beet-surface border border-beet-border-subtle",
                div { class: "w-11 h-11 rounded-full bg-beet-surface-high border border-beet-border-subtle flex items-center justify-center text-beet-text-tertiary mb-3",
                  IconDownload { size: 18 }
                }
                p { class: "text-[13px] font-medium text-beet-text-secondary",
                  "No active transfers in the queue."
                }
              }
            }

            for entry in entries.iter() {
              match entry {
                DownloadEntry::AlbumBatch { batch_id, label, rows } => rsx! {
                  DownloadAlbumCard {
                    key: "batch-{batch_id}",
                    batch_id: batch_id.clone(),
                    label: label.clone(),
                    rows: rows.clone(),
                    on_cancel: actions.cancel_download,
                    on_import: actions.import_again,
                    on_load_choices: actions.load_choices,
                    on_discard: Some(actions.discard_import),
                  }
                },
                DownloadEntry::Single(file) => rsx! {
                  DownloadItem {
                    key: "{file.item}",
                    file: (**file).clone(),
                    on_cancel: actions.cancel_download,
                    on_import: actions.import_again,
                    on_load_choices: actions.load_choices,
                    on_discard: Some(actions.discard_import),
                  }
                },
              }
            }
          }

          // Footer
          div { class: "px-4 py-3 border-t border-beet-border-subtle shrink-0",
            button {
              r#type: "button",
              disabled: clearable_count == 0,
              class: "w-full h-9 px-3 rounded-[10px] bg-beet-surface border border-beet-border-subtle text-beet-text-secondary text-[12px] font-medium transition-colors cursor-pointer enabled:hover:bg-beet-surface-high enabled:hover:border-beet-border-default enabled:hover:text-beet-text-primary disabled:opacity-40 disabled:cursor-not-allowed",
              onclick: move |_| clear_finished_rows(props.downloads, auth),
              "Clear completed"
            }
          }
        }
      }
    }
}

/// Full-width inline transfers list for the Activity view, sharing the exact same
/// grouped Album Cards, Match Picker, Needs Attention banner, and auth-wrapped actions.
#[component]
pub fn InlineTransfers(
    downloads: Signal<HashMap<String, DownloadProgress>>,
    #[props(default)] extra_needs_attention: usize,
) -> Element {
    let auth = try_use_context::<Auth>();
    let downloads_snapshot = downloads.read().clone();
    let entries = group_entries(&downloads_snapshot);

    let processing_count = downloads_snapshot
        .values()
        .filter(|f| row_is_processing(f))
        .count();
    let needs_attention_count =
        entries.iter().filter(|e| e.needs_attention()).count() + extra_needs_attention;
    let imported_count = downloads_snapshot
        .values()
        .filter(|f| matches!(f.state, DownloadState::Imported) || item::is_already_in_library(f))
        .count();
    let clearable_count = downloads_snapshot
        .values()
        .filter(|f| is_clearable(f))
        .count();

    let actions = use_transfer_actions(downloads);

    rsx! {
        div { class: "space-y-3",
            div { class: "flex flex-wrap items-center justify-between gap-2",
                div { class: "flex flex-wrap items-center gap-2",
                    span {
                        class: if processing_count > 0 {
                            "inline-flex items-center gap-1.5 px-2.5 py-0.5 rounded-full tabular-nums-mono text-[11px] font-medium bg-beet-leaf-surface text-beet-leaf-glow border border-beet-leaf-solid/25"
                        } else {
                            "inline-flex items-center gap-1.5 px-2.5 py-0.5 rounded-full tabular-nums-mono text-[11px] font-medium bg-beet-surface text-beet-text-tertiary border border-beet-border-subtle"
                        },
                        if processing_count > 0 {
                            span { class: "w-1.5 h-1.5 rounded-full bg-beet-leaf-glow shrink-0" }
                        }
                        "{processing_count} Active"
                    }
                    if needs_attention_count > 0 {
                        span { class: "inline-flex items-center gap-1 px-2.5 py-0.5 rounded-full tabular-nums-mono text-[11px] font-semibold bg-beet-gold-surface text-beet-gold border border-beet-gold/35",
                            "Needs Attention ({needs_attention_count})"
                        }
                    }
                    if imported_count > 0 {
                        span { class: "inline-flex items-center gap-1 px-2.5 py-0.5 rounded-full tabular-nums-mono text-[11px] font-medium bg-beet-surface text-beet-text-secondary border border-beet-border-subtle",
                            "{imported_count} In Library"
                        }
                    }
                }
                if clearable_count > 0 {
                    button {
                        r#type: "button",
                        class: "inline-flex items-center gap-1.5 h-8 px-3 rounded-full bg-beet-surface-high border border-beet-border-default text-[12px] text-beet-text-secondary hover:text-beet-text-primary transition-colors cursor-pointer",
                        onclick: move |_| clear_finished_rows(downloads, auth),
                        "Clear completed"
                    }
                }
            }

            if needs_attention_count > 0 {
                div {
                    role: "status",
                    class: "px-3.5 py-2.5 rounded-[10px] bg-beet-gold-surface border border-beet-gold/35 flex items-center gap-2 text-[12px] text-beet-gold",
                    IconShieldAlert { size: 15, class: "shrink-0".to_string() }
                    span {
                        "Needs Attention ({needs_attention_count}): review items waiting for a match or retry below."
                    }
                }
            }

            if entries.is_empty() {
                div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-5 text-[13px] text-beet-text-secondary",
                    "No active transfers right now. Downloads started from Search appear here with live progress and match controls."
                }
            } else {
                div { class: "space-y-3",
                    for entry in entries.iter() {
                        match entry {
                            DownloadEntry::AlbumBatch { batch_id, label, rows } => rsx! {
                                DownloadAlbumCard {
                                    key: "inline-batch-{batch_id}",
                                    batch_id: batch_id.clone(),
                                    label: label.clone(),
                                    rows: rows.clone(),
                                    on_cancel: actions.cancel_download,
                                    on_import: actions.import_again,
                                    on_load_choices: actions.load_choices,
                                    on_discard: Some(actions.discard_import),
                                }
                            },
                            DownloadEntry::Single(file) => rsx! {
                                DownloadItem {
                                    key: "inline-{file.item}",
                                    file: (**file).clone(),
                                    on_cancel: actions.cancel_download,
                                    on_import: actions.import_again,
                                    on_load_choices: actions.load_choices,
                                    on_discard: Some(actions.discard_import),
                                }
                            },
                        }
                    }
                }
            }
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
        // The backdrop, the close button, then the footer's clear button.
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
        assert!(html.contains("Daft Punk - Discovery"), "{html}");
        assert!(html.contains("Show 2 tracks"), "{html}");
        assert_eq!(html.matches("Show matches").count(), 1, "{html}");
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
    fn drawer_shows_extra_needs_attention_even_with_zero_download_rows() {
        let mut dom = VirtualDom::new(|| {
            let is_open = use_signal(|| true);
            let downloads = use_signal(HashMap::new);
            let return_focus_to = use_signal(|| None);
            rsx! {
                Downloads {
                    is_open,
                    downloads,
                    return_focus_to,
                    extra_needs_attention: 2,
                }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("Needs Attention (2)"), "{html}");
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

    #[test]
    fn clear_completed_never_clears_retryable_skipped_or_failed_items() {
        let skipped_retryable = kept_skip();
        assert!(!is_clearable(&skipped_retryable));

        let failed_retryable = DownloadProgress {
            retryable: true,
            ..row("f", DownloadState::Failed("beets exited".into())).1
        };
        assert!(!is_clearable(&failed_retryable));

        let waiting_index = DownloadProgress {
            index: Some(IndexState::Waiting),
            ..row("i", DownloadState::Imported).1
        };
        assert!(!is_clearable(&waiting_index));

        // Terminal completed/cancelled/non-retryable items ARE clearable.
        assert!(is_clearable(&row("done", DownloadState::Imported).1));
        assert!(is_clearable(&row("c", DownloadState::Cancelled).1));
        assert!(is_clearable(
            &row("f2", DownloadState::Failed("peer offline".into())).1
        ));
        assert!(is_clearable(&row("dup", DownloadState::ImportSkipped).1));
    }
}
