//! Studio Activity Hub: 4-tab view covering live Transfers & Acquire pipelines,
//! Existing Library & Playlist Imports, On-Keep Archival FLAC Upgrades,
//! Shared Music history, and Deletion Guard history.

use std::collections::HashSet;
use std::future::Future;
use std::pin::Pin;

use api::models::track_share::{LinkMode, ShareDirection, ShareHistoryEntry, ShareOrigin};
use api::PlaylistImportDecision;
use dioxus::prelude::*;
use shared::download::{
    ArchivalUpgradeJob, ArchivalUpgradeStatus, DiscardReply, ImportChoice, MatchChoices, MatchKind,
    TriggerArchivalUpgradeRequest,
};
use shared::library_import::{
    LibraryImportBatch, LibraryImportBatchStatus, LibraryImportItem, LibraryImportItemStatus,
    LibraryImportMode, LibraryImportResolveAction,
};
use shared::playlist_import::ImportJobSummary;
use soulbeet_i18n::{use_i18n, Translator};
use ui::{
    dashboard::DeletionHistoryTab, downloads_needs_attention_count, friendly_error, read_discard,
    read_preview, use_player, Chevron, ChoicesLoader, DiscardAnswer, DiscardRequests,
    DiscardReview, DiscardTarget, IconChevronRight, IconClock, IconDisc3, IconDownload,
    IconLibrary, IconLoader, IconMusic, IconPause, IconPlay, IconRefreshCw, IconX, ImportActions,
    ImportHandler, InlineTransfers, JobDiagnosticsPanel, LibraryImportModal, MatchPicker,
    MatchPickerFailure,
};

use crate::auth::use_auth;
use crate::views::studio_shell::build_acquire_transfer_rows;
use crate::web_player::use_studio;
use crate::Route;

const DEFAULT_VISIBLE_BATCHES: usize = 5;
const EXPANDED_ITEMS_PAGE_SIZE: u32 = 50;
const SHARE_HISTORY_PAGE_SIZE: usize = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum ActivityTab {
    #[default]
    Transfers,
    Imports,
    Upgrades,
    History,
}

impl ActivityTab {
    const ALL: [Self; 4] = [Self::Transfers, Self::Imports, Self::Upgrades, Self::History];

    fn id(self) -> &'static str {
        match self {
            Self::Transfers => "transfers",
            Self::Imports => "imports",
            Self::Upgrades => "upgrades",
            Self::History => "history",
        }
    }

    fn from_slug(slug: &str) -> Option<Self> {
        match slug.trim().to_ascii_lowercase().as_str() {
            "transfers" => Some(Self::Transfers),
            "imports" => Some(Self::Imports),
            "upgrades" => Some(Self::Upgrades),
            "history" => Some(Self::History),
            _ => None,
        }
    }

    fn label(self, t: Translator) -> &'static str {
        match self {
            Self::Transfers => t.activity_tab_transfers(),
            Self::Imports => t.activity_tab_imports(),
            Self::Upgrades => t.activity_tab_upgrades(),
            Self::History => t.activity_tab_history(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TabBadgeTone {
    Attention,
    Active,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TabBadge {
    count: usize,
    tone: TabBadgeTone,
}

impl TabBadge {
    fn class(self) -> &'static str {
        match self.tone {
            TabBadgeTone::Attention => {
                "bg-beet-gold-surface border-beet-gold/35 text-beet-gold"
            }
            TabBadgeTone::Active => {
                "bg-beet-leaf-surface border-beet-leaf-solid/35 text-beet-leaf-text"
            }
            TabBadgeTone::Error => {
                "bg-beet-crimson-surface border-beet-crimson-text/30 text-beet-crimson-text"
            }
        }
    }

    fn label_title(self, t: Translator) -> &'static str {
        match self.tone {
            TabBadgeTone::Attention => t.activity_badge_attention(),
            TabBadgeTone::Active => t.activity_badge_active(),
            TabBadgeTone::Error => t.activity_badge_failed(),
        }
    }
}

fn transfers_tab_badge(
    transfers_attention: usize,
    acquire_needs_attention: usize,
    transfers_processing: usize,
    active_acquires: usize,
) -> Option<TabBadge> {
    let attention = transfers_attention.saturating_add(acquire_needs_attention);
    if attention > 0 {
        return Some(TabBadge {
            count: attention,
            tone: TabBadgeTone::Attention,
        });
    }
    let active = transfers_processing.saturating_add(active_acquires);
    if active > 0 {
        return Some(TabBadge {
            count: active,
            tone: TabBadgeTone::Active,
        });
    }
    None
}

fn imports_tab_badge(
    batches: &[LibraryImportBatch],
    jobs: &[ImportJobSummary],
) -> Option<TabBadge> {
    let library_attention = batches.iter().fold(0u64, |acc, batch| {
        acc.saturating_add(batch.needs_decision_units)
            .saturating_add(batch.failed_units)
    });
    let playlist_attention = jobs
        .iter()
        .filter(|job| {
            matches!(
                job.state.as_str(),
                "needs_source_choice" | "needs_decision" | "failed"
            )
        })
        .count() as u64;
    let total_attention =
        usize::try_from(library_attention.saturating_add(playlist_attention)).unwrap_or(usize::MAX);
    if total_attention > 0 {
        return Some(TabBadge {
            count: total_attention,
            tone: TabBadgeTone::Attention,
        });
    }

    let active_batches = batches
        .iter()
        .filter(|batch| {
            matches!(
                batch.status,
                LibraryImportBatchStatus::Running
                    | LibraryImportBatchStatus::Queued
                    | LibraryImportBatchStatus::Paused
            )
        })
        .count();
    let active_jobs = jobs
        .iter()
        .filter(|job| is_active_import_state(&job.state))
        .count();
    let total_active = active_batches.saturating_add(active_jobs);
    if total_active > 0 {
        return Some(TabBadge {
            count: total_active,
            tone: TabBadgeTone::Active,
        });
    }

    None
}

fn upgrades_tab_badge(upgrades: &[ArchivalUpgradeJob]) -> Option<TabBadge> {
    let failed = upgrades
        .iter()
        .filter(|job| job.status == ArchivalUpgradeStatus::Failed)
        .count();
    if failed > 0 {
        return Some(TabBadge {
            count: failed,
            tone: TabBadgeTone::Error,
        });
    }
    let active = upgrades
        .iter()
        .filter(|job| {
            matches!(
                job.status,
                ArchivalUpgradeStatus::Queued
                    | ArchivalUpgradeStatus::Searching
                    | ArchivalUpgradeStatus::Downloading
            )
        })
        .count();
    if active > 0 {
        return Some(TabBadge {
            count: active,
            tone: TabBadgeTone::Active,
        });
    }
    None
}

fn visible_batch_count(total: usize, show_all: bool) -> usize {
    if show_all {
        total
    } else {
        total.min(DEFAULT_VISIBLE_BATCHES)
    }
}

fn has_more_expanded_items(loaded: usize, total_matching: u64) -> bool {
    (loaded as u64) < total_matching
}

fn merge_expanded_items(
    existing: &mut Vec<LibraryImportItem>,
    incoming: Vec<LibraryImportItem>,
) {
    for item in incoming {
        if let Some(slot) = existing.iter_mut().find(|cur| cur.id == item.id) {
            *slot = item;
        } else {
            existing.push(item);
        }
    }
    existing.sort_by_key(|item| item.seq);
}

/// Applies a live WebSocket item update to an expanded batch's loaded prefix without
/// introducing a `seq` gap that would corrupt SQL `OFFSET` pagination.
fn apply_ws_expanded_item(
    existing: &mut Vec<LibraryImportItem>,
    latest: LibraryImportItem,
    active_filter: LibraryImportItemStatus,
    total_matching: u64,
) {
    if existing.iter().any(|item| item.id == latest.id) {
        existing.retain(|item| item.id != latest.id);
        if latest.status == active_filter {
            existing.push(latest);
            existing.sort_by_key(|item| item.seq);
        }
        return;
    }
    if latest.status != active_filter {
        return;
    }
    let max_loaded_seq = existing.iter().map(|item| item.seq).max();
    let has_unloaded_gap = (existing.len() as u64).saturating_add(1) < total_matching;
    if !has_unloaded_gap || max_loaded_seq.is_some_and(|max_seq| latest.seq <= max_seq) {
        existing.push(latest);
        existing.sort_by_key(|item| item.seq);
    }
}

/// Applies an item-resolution response to the currently loaded expanded items without
/// discarding paginated pages 2+.
fn apply_resolved_expanded_item(
    existing: &mut Vec<LibraryImportItem>,
    resolved_item_id: &str,
    returned_items: &[LibraryImportItem],
    active_filter: LibraryImportItemStatus,
) {
    if let Some(updated) = returned_items.iter().find(|i| i.id == resolved_item_id) {
        existing.retain(|i| i.id != resolved_item_id);
        if updated.status == active_filter {
            existing.push(updated.clone());
            existing.sort_by_key(|i| i.seq);
        }
    } else {
        existing.retain(|i| i.id != resolved_item_id);
    }
}

fn next_share_offset(next_cursor: Option<&str>, loaded_len: usize) -> Option<usize> {
    next_cursor.map(|cursor| cursor.trim().parse::<usize>().unwrap_or(loaded_len))
}

fn is_outgoing_share(
    current_user_id: Option<&str>,
    current_username: Option<&str>,
    sender_user_id: &str,
    sender_username: &str,
) -> bool {
    if let Some(uid) = current_user_id.map(str::trim).filter(|s| !s.is_empty()) {
        let sender_id = sender_user_id.trim();
        if sender_id.is_empty() {
            return false;
        }
        return uid == sender_id;
    }
    current_username
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .is_some_and(|u| u.eq_ignore_ascii_case(sender_username.trim()))
}

fn append_share_entries(
    existing: &mut Vec<ShareHistoryEntry>,
    incoming: Vec<ShareHistoryEntry>,
) {
    let seen: HashSet<String> = existing.iter().map(|entry| entry.id.clone()).collect();
    for entry in incoming {
        if !seen.contains(&entry.id) {
            existing.push(entry);
        }
    }
}

fn library_import_mode_label(mode: LibraryImportMode, t: Translator) -> &'static str {
    match mode {
        LibraryImportMode::TagAndOrganize => t.activity_mode_tag_organize(),
        LibraryImportMode::TagInPlace => t.activity_mode_tag_inplace(),
        LibraryImportMode::RegisterAsIs => t.activity_mode_register_asis(),
        LibraryImportMode::EnrichInPlace => t.activity_mode_enrich_inplace(),
    }
}

fn library_import_status_badge(
    status: LibraryImportBatchStatus,
    t: Translator,
) -> (&'static str, &'static str) {
    match status {
        LibraryImportBatchStatus::Queued => (
            "bg-beet-surface-high border-beet-border-default text-beet-text-secondary",
            t.downloads_state_queued(),
        ),
        LibraryImportBatchStatus::Running => (
            "bg-beet-accent-surface border-beet-accent/35 text-beet-accent-text",
            t.activity_status_running(),
        ),
        LibraryImportBatchStatus::Paused => (
            "bg-beet-gold-surface border-beet-gold/35 text-beet-gold",
            t.activity_status_paused(),
        ),
        LibraryImportBatchStatus::Completed => (
            "bg-beet-leaf-surface border-beet-leaf-solid/35 text-beet-leaf-text",
            t.downloads_state_completed(),
        ),
        LibraryImportBatchStatus::Cancelled => (
            "bg-beet-surface-high border-beet-border-subtle text-beet-text-tertiary",
            t.downloads_state_cancelled(),
        ),
        LibraryImportBatchStatus::Failed => (
            "bg-beet-crimson-surface border-beet-crimson-text/30 text-beet-crimson-text",
            t.downloads_state_failed(),
        ),
    }
}

fn library_import_progress_bar_class(status: LibraryImportBatchStatus) -> &'static str {
    match status {
        LibraryImportBatchStatus::Running | LibraryImportBatchStatus::Queued => {
            "bg-beet-accent-solid"
        }
        LibraryImportBatchStatus::Paused => "bg-beet-gold",
        LibraryImportBatchStatus::Completed => "bg-beet-leaf-solid",
        LibraryImportBatchStatus::Failed => "bg-beet-crimson-solid",
        LibraryImportBatchStatus::Cancelled => "bg-beet-text-tertiary",
    }
}

fn upsert_library_batch(list: &mut Vec<LibraryImportBatch>, batch: LibraryImportBatch) {
    if let Some(existing) = list.iter_mut().find(|b| b.id == batch.id) {
        *existing = batch;
    } else {
        list.insert(0, batch);
    }
}

fn format_item_reason(item: &LibraryImportItem, t: Translator) -> Option<String> {
    if let Some(ref failure) = item.failure {
        if !failure.message.trim().is_empty() {
            return Some(failure.message.clone());
        }
    }
    item.skip_kind.as_deref().map(|kind| match kind {
        "already_in_library" => t.activity_reason_already_present().to_string(),
        "no_match" => t.activity_reason_no_mb_match().to_string(),
        "as_is_missing_tags" => t.activity_reason_missing_tags().to_string(),
        "choice_invalid" => t.activity_reason_invalid_mb().to_string(),
        other => t.activity_reason_skipped(other),
    })
}

#[component]
fn LibraryImportItemRow(
    item: LibraryImportItem,
    mode: LibraryImportMode,
    busy: bool,
    resolve_error: Option<String>,
    on_resolve: EventHandler<(String, LibraryImportResolveAction)>,
) -> Element {
    let t = use_i18n();
    let mut picker_notice = use_signal(|| None::<String>);
    let mut latest_choices = use_signal(|| item.choices.clone());
    let is_album_dir = item.is_album_dir;
    let is_register_as_is = mode == LibraryImportMode::RegisterAsIs;

    use_effect(use_reactive(&item.choices, move |choices| {
        latest_choices.set(choices);
    }));

    use_effect(use_reactive(&resolve_error, move |err| {
        picker_notice.set(err);
    }));

    let on_load: ChoicesLoader = use_callback(move |_item_id: String| {
        let choices = latest_choices
            .peek()
            .clone()
            .unwrap_or_else(|| MatchChoices {
                kind: if is_album_dir {
                    MatchKind::Album
                } else {
                    MatchKind::Track
                },
                candidates: vec![],
                missing_tags: !is_album_dir,
            });
        Box::pin(async move { Ok(choices) })
            as Pin<Box<dyn Future<Output = Result<MatchChoices, MatchPickerFailure>>>>
    });

    let item_id_for_choose = item.id.clone();
    let on_choose = use_callback(move |choice: ImportChoice| {
        picker_notice.set(None);
        on_resolve.call((
            item_id_for_choose.clone(),
            LibraryImportResolveAction::Choose(choice),
        ));
    });

    let item_id_for_dismiss = item.id.clone();
    let reason = format_item_reason(&item, t);
    let action_cursor = if busy {
        "cursor-wait"
    } else {
        "cursor-pointer disabled:cursor-not-allowed"
    };
    let unit_badge = if item.is_album_dir {
        t.activity_album_n_tracks(item.file_count)
    } else {
        t.activity_single_track().to_string()
    };

    let dismiss = rsx! {
        button {
            r#type: "button",
            disabled: busy,
            aria_busy: busy,
            class: "inline-flex items-center gap-2 h-9 px-3 rounded-[8px] bg-beet-surface border border-beet-border-subtle text-[13px] font-medium text-beet-text-secondary enabled:hover:text-beet-text-primary enabled:hover:bg-beet-surface-high enabled:hover:border-beet-border-default transition-colors disabled:opacity-50 {action_cursor} shrink-0",
            onclick: move |_| {
                picker_notice.set(None);
                on_resolve.call((
                    item_id_for_dismiss.clone(),
                    LibraryImportResolveAction::Dismiss,
                ));
            },
            IconX { size: 14 }
            span { "{t.modal_dismiss()}" }
        }
    };
    let details = rsx! {
        details { class: "group/tech pt-1 text-[12px]",
            summary {
                class: "list-none [&::-webkit-details-marker]:hidden inline-flex items-center gap-2 min-h-[32px] py-1 text-[12px] font-medium text-beet-text-tertiary hover:text-beet-text-secondary transition-colors cursor-pointer select-none rounded-[6px]",
                Chevron { class: "transition-transform duration-150 -rotate-90 group-open/tech:rotate-0 text-beet-text-tertiary" }
                span { "{t.downloads_tech_details()}" }
            }
            div { class: "mt-2 rounded-[8px] bg-beet-sunken/70 border border-beet-border-subtle p-3 space-y-2 text-[12px] text-beet-text-tertiary",
                div { class: "flex flex-wrap items-center gap-2 break-all",
                    span { class: "text-beet-text-tertiary", "{t.activity_path_label()}" }
                    span { class: "tabular-nums-mono text-beet-text-secondary", "{item.source_path}" }
                }
            }
        }
    };

    rsx! {
        div { class: "rounded-[8px] bg-beet-surface-low border border-beet-border-subtle p-4 space-y-3",
            div { class: "min-w-0 space-y-1",
                div { class: "flex flex-wrap items-center gap-2",
                    p {
                        class: "text-[15px] font-medium leading-[1.45] text-beet-text-primary break-words",
                        title: "{item.source_path}",
                        "{item.display_name}"
                    }
                    if item.is_album_dir {
                        span { class: "inline-flex items-center gap-1 px-2 py-0.5 rounded-full bg-beet-accent-surface border border-beet-accent/30 text-beet-accent-text tabular-nums-mono text-[11px] font-semibold shrink-0",
                            IconDisc3 { size: 11 }
                            "{unit_badge}"
                        }
                    } else {
                        span { class: "inline-flex items-center gap-1 px-2 py-0.5 rounded-full bg-beet-leaf-surface border border-beet-leaf-solid/30 text-beet-leaf-text tabular-nums-mono text-[11px] font-semibold shrink-0",
                            IconMusic { size: 11 }
                            "{unit_badge}"
                        }
                    }
                }
                if let Some(ref msg) = reason {
                    p {
                        class: if item.status == LibraryImportItemStatus::Failed {
                            "text-[13px] leading-[1.4] text-beet-crimson-text break-words"
                        } else {
                            "text-[13px] leading-[1.4] text-beet-gold break-words"
                        },
                        "{msg}"
                    }
                }
            }

            if is_register_as_is {
                div { class: "flex flex-wrap items-center gap-2",
                    button {
                        r#type: "button",
                        disabled: busy,
                        aria_busy: busy,
                        class: "inline-flex items-center gap-2 h-9 px-3 rounded-[8px] bg-beet-surface-high border border-beet-border-default text-[13px] font-medium text-beet-text-primary enabled:hover:bg-beet-surface-highest enabled:hover:border-beet-border-strong transition-colors disabled:opacity-50 {action_cursor} shrink-0",
                        onclick: move |_| on_choose.call(ImportChoice::AsIs),
                        "{t.activity_retry_as_is()}"
                    }
                    {dismiss}
                }
                {details}
                if let Some(ref notice_msg) = picker_notice() {
                    p {
                        role: "alert",
                        class: "text-[13px] leading-[1.4] text-beet-crimson-text break-words",
                        "{notice_msg}"
                    }
                }
            } else {
                MatchPicker {
                    item: item.id.clone(),
                    busy,
                    on_load,
                    on_choose,
                    notice: picker_notice,
                    more: Some(dismiss),
                    details: Some(details),
                }
            }
        }
    }
}

fn import_job_badge(state: &str, t: Translator) -> (&'static str, &'static str) {
    match state {
        "queued" => (
            "bg-beet-surface-high border-beet-border-default text-beet-text-secondary",
            t.downloads_state_queued(),
        ),
        "searching" => (
            "bg-beet-accent-surface border-beet-accent/35 text-beet-accent-text",
            t.activity_job_searching(),
        ),
        "importing" | "indexing" => (
            "bg-beet-accent-surface border-beet-accent/35 text-beet-accent-text",
            t.downloads_adding_to_library(),
        ),
        "downloading" => (
            "bg-beet-accent-surface border-beet-accent/35 text-beet-accent-text",
            t.downloads_state_downloading(),
        ),
        "needs_source_choice" => (
            "bg-beet-gold-surface border-beet-gold/35 text-beet-gold",
            t.activity_job_needs_choice(),
        ),
        "needs_decision" => (
            "bg-beet-gold-surface border-beet-gold/35 text-beet-gold",
            t.activity_job_needs_decision(),
        ),
        "done" => (
            "bg-beet-leaf-surface border-beet-leaf-solid/35 text-beet-leaf-text",
            t.activity_job_imported(),
        ),
        "failed" => (
            "bg-beet-crimson-surface border-beet-crimson-text/30 text-beet-crimson-text",
            t.downloads_state_failed(),
        ),
        "cancelled" => (
            "bg-beet-surface-high border-beet-border-subtle text-beet-text-tertiary",
            t.care_status_skipped(),
        ),
        _ => (
            "bg-beet-surface-high border-beet-border-subtle text-beet-text-tertiary",
            t.activity_job_dismissed(),
        ),
    }
}

fn is_active_import_state(state: &str) -> bool {
    !matches!(state, "done" | "failed" | "cancelled" | "dismissed")
}

fn link_mode_badge(mode: LinkMode, t: Translator) -> (&'static str, &'static str, &'static str) {
    match mode {
        LinkMode::Hardlink => (
            "bg-beet-leaf-surface border-beet-leaf-solid/35 text-beet-leaf-text",
            t.activity_link_linked(),
            t.activity_link_linked_tip(),
        ),
        LinkMode::Reflink => (
            "bg-beet-accent-surface border-beet-accent/35 text-beet-accent-text",
            t.activity_link_instant(),
            t.activity_link_instant_tip(),
        ),
        LinkMode::Copy => (
            "bg-beet-surface-high border-beet-border-default text-beet-text-secondary",
            t.activity_link_copy(),
            t.activity_link_copy_tip(),
        ),
    }
}

fn friendly_folder_name(path: &str) -> String {
    std::path::Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| path.to_string())
}

fn friendly_trigger_label(reason: &str, t: Translator) -> &str {
    match reason {
        "keep" | "kept" => t.activity_trigger_kept(),
        "star" | "starred" => t.activity_trigger_starred(),
        "promote" | "promoted" => t.activity_trigger_promoted(),
        "auto_upgrade" => t.activity_trigger_auto(),
        "manual" => t.activity_trigger_manual(),
        other => other,
    }
}

fn format_share_timestamp(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(trimmed) {
        return dt
            .with_timezone(&chrono::Utc)
            .format("%Y-%m-%d %H:%M UTC")
            .to_string();
    }
    if let Ok(dt) = chrono::NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%d %H:%M:%S") {
        return format!("{} UTC", dt.format("%Y-%m-%d %H:%M"));
    }
    trimmed.to_string()
}

#[component]
pub fn ActivityPage(#[props(default)] tab: Option<String>) -> Element {
    let t = use_i18n();
    let auth = use_auth();
    let player = use_player();
    let mut studio = use_studio();
    let nav = use_navigator();
    let mut active_tab = use_signal(|| {
        tab.as_deref()
            .and_then(ActivityTab::from_slug)
            .unwrap_or_default()
    });
    use_effect(use_reactive(&tab, move |next_param| {
        let resolved = next_param
            .as_deref()
            .and_then(ActivityTab::from_slug)
            .unwrap_or_default();
        if *active_tab.peek() != resolved {
            active_tab.set(resolved);
        }
    }));
    let mut select_activity_tab = move |next_tab: ActivityTab| {
        if *active_tab.peek() != next_tab {
            active_tab.set(next_tab);
        }
        nav.replace(Route::ActivityPage {
            tab: Some(next_tab.id().to_string()),
        });
    };
    let mut refreshing_upgrades = use_signal(|| false);

    // Existing Library Import batches state
    let mut library_batches = use_signal(Vec::<LibraryImportBatch>::new);
    let mut library_batches_loading = use_signal(|| true);
    let mut library_batches_error = use_signal(|| None::<String>);
    let mut library_batches_req_id = use_signal(|| 0u64);
    let mut library_batches_loaded_once = use_signal(|| false);
    let mut show_all_batches = use_signal(|| false);
    let mut import_modal_open = use_signal(|| false);
    let mut mutating_batch = use_signal(|| None::<String>);
    let mut expanded_batch = use_signal(|| None::<String>);
    let mut expanded_filter = use_signal(|| LibraryImportItemStatus::NeedsDecision);
    let mut expanded_items = use_signal(Vec::<LibraryImportItem>::new);
    let mut expanded_total_matching = use_signal(|| 0u64);
    let mut expanded_loading = use_signal(|| false);
    let mut expanded_loading_more = use_signal(|| false);
    let mut expanded_error = use_signal(|| None::<String>);
    let mut expanded_req_id = use_signal(|| 0u64);
    let mut resolving_item = use_signal(|| None::<String>);
    let mut resolve_error_for_item = use_signal(|| None::<(String, String)>);

    let mut import_jobs = use_signal(Vec::<ImportJobSummary>::new);
    let mut import_jobs_loaded = use_signal(|| false);
    let mut resolving_job = use_signal(|| None::<String>);
    let mut clearing_imports = use_signal(|| false);
    let mut retrying_upgrade_id = use_signal(|| None::<String>);

    // Shared Music history state
    let mut share_direction = use_signal(|| ShareDirection::All);
    let mut last_loaded_share_dir = use_signal(|| None::<ShareDirection>);
    let mut share_entries = use_signal(Vec::<ShareHistoryEntry>::new);
    let mut share_next_cursor = use_signal(|| None::<String>);
    let mut share_loading = use_signal(|| true);
    let mut share_loading_more = use_signal(|| false);
    let mut share_error = use_signal(|| None::<String>);
    let mut share_req_id = use_signal(|| 0u64);

    let load_library_batches = use_callback(move |()| {
        let req_id = library_batches_req_id.peek().wrapping_add(1);
        library_batches_req_id.set(req_id);
        library_batches_loading.set(true);
        library_batches_error.set(None);
        spawn(async move {
            let res = auth.call(api::list_library_import_batches()).await;
            if *library_batches_req_id.peek() != req_id {
                return;
            }
            match res {
                Ok(list) => library_batches.set(list),
                Err(e) => library_batches_error.set(Some(friendly_error(&e))),
            }
            library_batches_loaded_once.set(true);
            library_batches_loading.set(false);
        });
    });

    let collapse_expanded_batch = use_callback(move |()| {
        let next_req = expanded_req_id.peek().wrapping_add(1);
        expanded_req_id.set(next_req);
        expanded_batch.set(None);
        expanded_loading.set(false);
        expanded_loading_more.set(false);
        expanded_error.set(None);
    });

    let load_expanded_items = use_callback(
        move |(batch_id, filter): (String, LibraryImportItemStatus)| {
            let req_id = expanded_req_id.peek().wrapping_add(1);
            expanded_req_id.set(req_id);
            let switching = expanded_batch.peek().as_deref() != Some(batch_id.as_str())
                || *expanded_filter.peek() != filter;
            if switching {
                expanded_items.set(Vec::new());
                expanded_total_matching.set(0);
            }
            expanded_batch.set(Some(batch_id.clone()));
            expanded_filter.set(filter);
            expanded_loading.set(true);
            expanded_loading_more.set(false);
            expanded_error.set(None);
            spawn(async move {
                let res = auth
                    .call(api::get_library_import_batch(
                        batch_id.clone(),
                        Some(filter),
                        Some(EXPANDED_ITEMS_PAGE_SIZE),
                        Some(0),
                    ))
                    .await;
                if *expanded_req_id.peek() != req_id {
                    return;
                }
                match res {
                    Ok(detail) => {
                        upsert_library_batch(&mut library_batches.write(), detail.batch);
                        expanded_total_matching.set(detail.total_matching_items);
                        expanded_items.set(detail.items);
                    }
                    Err(e) => expanded_error.set(Some(friendly_error(&e))),
                }
                expanded_loading.set(false);
            });
        },
    );

    let load_more_expanded_items = use_callback(move |()| {
        if *expanded_loading.peek() || *expanded_loading_more.peek() {
            return;
        }
        let Some(batch_id) = expanded_batch.peek().clone() else {
            return;
        };
        let filter = *expanded_filter.peek();
        let loaded = expanded_items.peek().len();
        let total = *expanded_total_matching.peek();
        if !has_more_expanded_items(loaded, total) {
            return;
        }
        let offset = u32::try_from(loaded).unwrap_or(u32::MAX);
        let req_id = *expanded_req_id.peek();
        expanded_loading_more.set(true);
        expanded_error.set(None);
        spawn(async move {
            let res = auth
                .call(api::get_library_import_batch(
                    batch_id,
                    Some(filter),
                    Some(EXPANDED_ITEMS_PAGE_SIZE),
                    Some(offset),
                ))
                .await;
            if *expanded_req_id.peek() != req_id {
                return;
            }
            match res {
                Ok(detail) => {
                    upsert_library_batch(&mut library_batches.write(), detail.batch);
                    expanded_total_matching.set(detail.total_matching_items);
                    merge_expanded_items(&mut expanded_items.write(), detail.items);
                }
                Err(e) => {
                    let msg = friendly_error(&e);
                    expanded_error.set(Some(msg.clone()));
                    studio.show_toast(t.activity_err_load_more_items(&msg));
                }
            }
            expanded_loading_more.set(false);
        });
    });

    use_future(move || async move {
        load_library_batches.call(());
    });

    // Live WebSocket updates for library import batches & expanded item lists
    let mut initial_ws_event_skipped = use_signal(|| false);
    use_effect(move || {
        let Some(event) = studio.library_import_event.read().clone() else {
            initial_ws_event_skipped.set(true);
            return;
        };
        if !*initial_ws_event_skipped.peek() && !*library_batches_loaded_once.peek() {
            initial_ws_event_skipped.set(true);
            return;
        }
        initial_ws_event_skipped.set(true);

        let event_batch_id = event.batch.id.clone();
        let updated_needs = event.batch.needs_decision_units;
        let updated_failed = event.batch.failed_units;
        upsert_library_batch(&mut library_batches.write(), event.batch);

        if expanded_batch.peek().as_deref() == Some(event_batch_id.as_str()) {
            let active_filter = *expanded_filter.peek();
            let updated_total = match active_filter {
                LibraryImportItemStatus::NeedsDecision => updated_needs,
                LibraryImportItemStatus::Failed => updated_failed,
                _ => *expanded_total_matching.peek(),
            };
            expanded_total_matching.set(updated_total);
            if let Some(latest) = event.latest_item {
                apply_ws_expanded_item(
                    &mut expanded_items.write(),
                    latest,
                    active_filter,
                    updated_total,
                );
            }
        }
    });

    let handle_batch_control = use_callback(move |(batch_id, action): (String, &'static str)| {
        if mutating_batch.peek().is_some() {
            return;
        }
        mutating_batch.set(Some(batch_id.clone()));
        spawn(async move {
            let res = match action {
                "pause" => auth.call(api::pause_library_import(batch_id)).await,
                "resume" => auth.call(api::resume_library_import(batch_id)).await,
                _ => auth.call(api::cancel_library_import(batch_id)).await,
            };
            match res {
                Ok(updated) => upsert_library_batch(&mut library_batches.write(), updated),
                Err(e) => {
                    let err = friendly_error(&e);
                    let msg = match action {
                        "pause" => t.activity_err_pause_import(&err),
                        "resume" => t.activity_err_resume_import(&err),
                        _ => t.activity_err_cancel_import(&err),
                    };
                    studio.show_toast(msg);
                }
            }
            mutating_batch.set(None);
        });
    });

    let handle_resolve_library_item = use_callback(
        move |(item_id, action): (String, LibraryImportResolveAction)| {
            if resolving_item.peek().is_some() {
                return;
            }
            resolving_item.set(Some(item_id.clone()));
            resolve_error_for_item.set(None);
            spawn(async move {
                match auth
                    .call(api::resolve_library_import_item(item_id.clone(), action))
                    .await
                {
                    Ok(detail) => {
                        let batch_id = detail.batch.id.clone();
                        let remaining_for_filter = match *expanded_filter.peek() {
                            LibraryImportItemStatus::NeedsDecision => {
                                detail.batch.needs_decision_units
                            }
                            LibraryImportItemStatus::Failed => detail.batch.failed_units,
                            _ => detail.total_matching_items,
                        };
                        upsert_library_batch(&mut library_batches.write(), detail.batch);
                        if expanded_batch.peek().as_deref() == Some(batch_id.as_str()) {
                            let next_req = expanded_req_id.peek().wrapping_add(1);
                            expanded_req_id.set(next_req);
                            expanded_loading.set(false);
                            expanded_loading_more.set(false);
                            let active_filter = *expanded_filter.peek();
                            expanded_total_matching.set(remaining_for_filter);
                            apply_resolved_expanded_item(
                                &mut expanded_items.write(),
                                &item_id,
                                &detail.items,
                                active_filter,
                            );
                        }
                    }
                    Err(e) => {
                        let msg = friendly_error(&e);
                        resolve_error_for_item.set(Some((item_id, msg.clone())));
                        studio.show_toast(t.activity_err_resolve_item(&msg));
                    }
                }
                resolving_item.set(None);
            });
        },
    );

    let load_share_history = use_callback(move |dir: ShareDirection| {
        let req_id = share_req_id.peek().wrapping_add(1);
        share_req_id.set(req_id);
        let switching_dir = *last_loaded_share_dir.peek() != Some(dir);
        if switching_dir {
            share_entries.set(Vec::new());
            last_loaded_share_dir.set(Some(dir));
        }
        share_loading.set(true);
        share_loading_more.set(false);
        share_next_cursor.set(None);
        share_error.set(None);
        spawn(async move {
            let res = auth
                .call(api::get_share_history(
                    Some(dir),
                    Some(SHARE_HISTORY_PAGE_SIZE),
                    Some(0),
                ))
                .await;
            if *share_req_id.peek() != req_id {
                return;
            }
            match res {
                Ok(page) => {
                    share_entries.set(page.entries);
                    share_next_cursor.set(page.next_cursor);
                }
                Err(e) => share_error.set(Some(friendly_error(&e))),
            }
            share_loading.set(false);
        });
    });

    let load_more_shares = use_callback(move |()| {
        if *share_loading.peek() || *share_loading_more.peek() {
            return;
        }
        let cursor = share_next_cursor.peek().clone();
        let loaded_len = share_entries.peek().len();
        let Some(offset) = next_share_offset(cursor.as_deref(), loaded_len) else {
            return;
        };
        let dir = *share_direction.peek();
        let req_id = *share_req_id.peek();
        share_loading_more.set(true);
        spawn(async move {
            let res = auth
                .call(api::get_share_history(
                    Some(dir),
                    Some(SHARE_HISTORY_PAGE_SIZE),
                    Some(offset),
                ))
                .await;
            if *share_req_id.peek() != req_id {
                return;
            }
            match res {
                Ok(page) => {
                    append_share_entries(&mut share_entries.write(), page.entries);
                    share_next_cursor.set(page.next_cursor);
                }
                Err(e) => {
                    studio.show_toast(t.activity_err_load_more_shares(friendly_error(&e)));
                }
            }
            share_loading_more.set(false);
        });
    });

    use_effect(move || {
        let dir = share_direction();
        load_share_history.call(dir);
    });

    // Restarting the request after a decision cancels any older poll.
    let mut load_import_jobs = use_resource(move || async move {
        if let Ok(list) = auth.call(api::list_import_jobs()).await {
            import_jobs.set(list);
        }
        import_jobs_loaded.set(true);
    });
    let refreshing_imports = *load_import_jobs.state().read() == UseResourceState::Pending;

    use_future(move || async move {
        loop {
            gloo_timers::future::TimeoutFuture::new(8000).await;
            #[cfg(feature = "web")]
            if web_sys::window()
                .and_then(|w| w.document())
                .map(|d| d.hidden())
                .unwrap_or(false)
            {
                continue;
            }
            let has_active = import_jobs
                .peek()
                .iter()
                .any(|j| is_active_import_state(&j.state));
            if has_active && !load_import_jobs.pending() {
                load_import_jobs.restart();
            }
        }
    });

    let load_matches: ChoicesLoader = use_callback(move |job_id: String| {
        Box::pin(async move {
            auth.call(api::playlist_import_choices(job_id))
                .await
                .map_err(|e| MatchPickerFailure::InPicker(friendly_error(&e)))
        }) as Pin<Box<dyn Future<Output = Result<MatchChoices, MatchPickerFailure>>>>
    });

    let mut set_import_state = move |job_id: &str, state: &str| {
        if let Some(job) = import_jobs
            .write()
            .iter_mut()
            .find(|job| job.job_id == job_id && job.state == "needs_decision")
        {
            job.state = state.into();
            job.error = None;
        }
    };
    let import_track: ImportHandler = use_callback(move |(job_id, choice): (String, _)| {
        Box::pin(async move {
            let decision = PlaylistImportDecision::Import(choice);
            let result = auth
                .call(api::decide_playlist_import(job_id.clone(), decision))
                .await;
            if result.is_ok() {
                set_import_state(&job_id, "importing");
            }
            load_import_jobs.restart();
            result
                .map(|_| ())
                .map_err(|e| MatchPickerFailure::InPicker(friendly_error(&e)))
        }) as Pin<Box<dyn Future<Output = Result<(), MatchPickerFailure>>>>
    });
    let mut reviewing_discard = use_signal(|| None::<DiscardTarget>);
    let discard_requests = DiscardRequests {
        preview: use_callback(move |job_id: String| -> DiscardAnswer {
            Box::pin(async move {
                let reply = read_preview(auth.call(api::preview_playlist_discard(job_id)).await);
                if reply == Ok(DiscardReply::Gone) {
                    load_import_jobs.restart();
                }
                reply
            })
        }),
        discard: use_callback(move |(job_id, scope): (String, String)| -> DiscardAnswer {
            Box::pin(async move {
                let request = api::discard_playlist_download(job_id.clone(), scope);
                let reply = read_discard(auth.call(request).await);
                if matches!(reply, Ok(DiscardReply::Discarded(_))) {
                    set_import_state(&job_id, "dismissed");
                }
                load_import_jobs.restart();
                reply
            })
        }),
    };

    let resolve_import_job =
        use_callback(move |(job_id, candidate_index): (String, Option<usize>)| {
            if resolving_job.peek().is_some() {
                return;
            }
            resolving_job.set(Some(job_id.clone()));
            spawn(async move {
                match auth
                    .call(api::resolve_import_job_choice(job_id, candidate_index))
                    .await
                {
                    Ok(()) => {
                        load_import_jobs.restart();
                    }
                    Err(e) => {
                        studio.show_toast(t.activity_err_update_job(friendly_error(&e)));
                    }
                }
                resolving_job.set(None);
            });
        });

    // Snapshots and live badge computations
    let downloads_snapshot = studio.downloads.read().clone();
    let transfers_attention = downloads_needs_attention_count(&downloads_snapshot);
    let transfers_processing = downloads_snapshot.values().filter(|d| d.in_flight()).count();

    let acquire_items: Vec<(String, _)> = studio
        .acquire_states
        .read()
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let acquire_needs_attention = studio.acquire_needs_attention_count();
    let active_acquires = acquire_items
        .iter()
        .filter(|(_, item)| item.badge.is_in_flight())
        .count();

    let all_batches = library_batches.read().clone();
    let total_batches = all_batches.len();
    let visible_batches_len = visible_batch_count(total_batches, show_all_batches());
    let visible_batches = &all_batches[..visible_batches_len];

    let expanded_batch_id = expanded_batch();
    let active_expanded_filter = expanded_filter();
    let current_expanded_items = expanded_items.read().clone();
    let current_expanded_total = expanded_total_matching();
    let active_resolving_item = resolving_item();
    let active_resolve_error = resolve_error_for_item.read().clone();
    let active_mutating_batch = mutating_batch();

    let import_job_list = import_jobs.read().clone();
    let import_history = import_job_list.iter().filter(|j| j.is_history()).count();
    let upgrades = studio.archival_upgrades.read().clone();

    let transfers_badge = transfers_tab_badge(
        transfers_attention,
        acquire_needs_attention,
        transfers_processing,
        active_acquires,
    );
    let imports_badge = imports_tab_badge(&all_batches, &import_job_list);
    let upgrades_badge = upgrades_tab_badge(&upgrades);

    let current_tab = active_tab();

    let refresh_upgrades = move |_| {
        refreshing_upgrades.set(true);
        spawn(async move {
            if let Ok(list) = auth.call(api::list_archival_upgrades()).await {
                studio.archival_upgrades.set(list);
            }
            studio.upgrades_loaded.set(true);
            refreshing_upgrades.set(false);
        });
    };

    rsx! {
        div { class: "w-full max-w-5xl mx-auto space-y-6",
            // Page header & Segmented Studio Tab Strip (matching Settings)
            header { class: "space-y-4",
                div { class: "space-y-1",
                    h1 { class: "text-[24px] font-bold tracking-[-0.02em] leading-[1.2] text-beet-text-primary",
                        "{t.activity_title()}"
                    }
                    p { class: "text-[13px] leading-[1.4] text-beet-text-secondary",
                        "{t.activity_subtitle()}"
                    }
                }

                div {
                    role: "tablist",
                    aria_label: t.activity_sections_aria(),
                    class: "w-full sm:w-auto flex sm:inline-flex items-center gap-1 p-1 rounded-[12px] bg-beet-surface-low border border-beet-border-subtle overflow-x-auto no-scrollbar",
                    for (idx, tab) in ActivityTab::ALL.iter().copied().enumerate() {
                        {
                            let selected = current_tab == tab;
                            let badge = match tab {
                                ActivityTab::Transfers => transfers_badge,
                                ActivityTab::Imports => imports_badge,
                                ActivityTab::Upgrades => upgrades_badge,
                                ActivityTab::History => None,
                            };
                            let tab_cls = if selected {
                                "bg-beet-surface-high border-beet-border-default text-beet-text-primary"
                            } else {
                                "border-transparent text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface/60"
                            };
                            let tab_count = ActivityTab::ALL.len();
                            rsx! {
                                button {
                                    key: "activity-tab-{tab.id()}",
                                    id: "activity-tab-{tab.id()}",
                                    r#type: "button",
                                    role: "tab",
                                    tabindex: if selected { "0" } else { "-1" },
                                    aria_selected: if selected { "true" } else { "false" },
                                    aria_controls: selected.then(|| format!("activity-panel-{}", tab.id())),
                                    class: "flex-1 sm:flex-initial shrink-0 inline-flex items-center justify-center gap-1 sm:gap-2 h-9 px-2 sm:px-3 rounded-[8px] border text-[12px] sm:text-[13px] font-medium transition-colors cursor-pointer {tab_cls}",
                                    onclick: move |_| select_activity_tab(tab),
                                    onkeydown: move |evt: Event<KeyboardData>| {
                                        let next_idx = match evt.key() {
                                            Key::ArrowRight => Some((idx + 1) % tab_count),
                                            Key::ArrowLeft => Some((idx + tab_count - 1) % tab_count),
                                            Key::Home => Some(0),
                                            Key::End => Some(tab_count - 1),
                                            _ => None,
                                        };
                                        if let Some(target_idx) = next_idx {
                                            evt.prevent_default();
                                            select_activity_tab(ActivityTab::ALL[target_idx]);
                                        }
                                    },
                                    span { class: "hidden sm:inline-flex items-center",
                                        match tab {
                                            ActivityTab::Transfers => rsx! { IconDownload { size: 15 } },
                                            ActivityTab::Imports => rsx! { IconLibrary { size: 15 } },
                                            ActivityTab::Upgrades => rsx! { IconDisc3 { size: 15 } },
                                            ActivityTab::History => rsx! { IconClock { size: 15 } },
                                        }
                                    }
                                    span { "{tab.label(t)}" }
                                    if let Some(b) = badge {
                                        span {
                                            title: "{b.label_title(t)}",
                                            class: "inline-flex items-center justify-center min-w-[18px] sm:min-w-[20px] h-[18px] sm:h-5 px-1 sm:px-1.5 rounded-full border tabular-nums-mono text-[10px] sm:text-[11px] font-semibold {b.class()}",
                                            "{b.count}"
                                            span { class: "sr-only", " {b.label_title(t)}" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // Active tab panel
            div {
                id: "activity-panel-{current_tab.id()}",
                role: "tabpanel",
                aria_labelledby: "activity-tab-{current_tab.id()}",
                class: "space-y-6 md:space-y-8",
                match current_tab {
                    ActivityTab::Transfers => {
                        let unified_acquire_rows =
                            build_acquire_transfer_rows(&studio.acquire_states.read());
                        let failed_acquire_jobs: Vec<(String, String)> = acquire_items
                            .iter()
                            .filter_map(|(k, item)| {
                                item.job_id.as_ref().map(|jid| (k.clone(), jid.clone()))
                            })
                            .collect();
                        rsx! {
                            // Unified Live Transfers & Instant Play items
                            section { class: "space-y-3",
                                h2 { class: "text-[18px] font-semibold tracking-[-0.015em] leading-[1.25] text-beet-text-primary",
                                    "{t.activity_live_transfers()}"
                                }
                                InlineTransfers {
                                    downloads: studio.downloads,
                                    acquire_items: unified_acquire_rows,
                                    on_pick_acquire_source: Some(EventHandler::new(move |key: String| {
                                        studio.open_acquire_picker(&key);
                                    })),
                                    on_retry_acquire: Some(EventHandler::new(move |key: String| {
                                        studio.retry_acquire(auth, player, &key);
                                    })),
                                    on_dismiss_acquire: Some(EventHandler::new(move |key: String| {
                                        studio.dismiss_acquire_state(&key);
                                    })),
                                    loaded: (studio.downloads_loaded)(),
                                }
                                if !failed_acquire_jobs.is_empty() {
                                    div { class: "space-y-2 pt-1",
                                        for (key, job_id) in failed_acquire_jobs {
                                            div { key: "diag-{key}",
                                                JobDiagnosticsPanel {
                                                    job_id,
                                                    failed: true,
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    },

                    ActivityTab::Imports => rsx! {
                        // 1. Existing Library Imports
                        section { class: "space-y-3",
                            div { class: "flex flex-wrap items-center justify-between gap-3",
                                div { class: "flex items-center gap-2",
                                    h2 { class: "text-[18px] font-semibold tracking-[-0.015em] leading-[1.25] text-beet-text-primary",
                                        "{t.activity_library_imports()}"
                                    }
                                    if total_batches > 0 {
                                        span { class: "px-2 py-0.5 rounded-full bg-beet-surface-high border border-beet-border-subtle tabular-nums-mono text-[11px] font-semibold text-beet-text-secondary",
                                            "{total_batches}"
                                        }
                                    }
                                }
                                div { class: "flex flex-wrap items-center gap-2",
                                    button {
                                        r#type: "button",
                                        class: "inline-flex items-center gap-2 h-9 px-3 rounded-[8px] bg-beet-leaf-solid text-beet-leaf-ink text-[13px] font-semibold hover:brightness-105 transition-[filter] cursor-pointer",
                                        onclick: move |_| import_modal_open.set(true),
                                        IconLibrary { size: 14 }
                                        span { "{t.activity_import_existing()}" }
                                    }
                                    button {
                                        r#type: "button",
                                        disabled: library_batches_loading(),
                                        class: "inline-flex items-center gap-2 h-9 px-3 rounded-[8px] bg-beet-surface-high border border-beet-border-default text-[13px] font-medium text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-highest cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed transition-colors",
                                        onclick: move |_| load_library_batches.call(()),
                                        IconRefreshCw {
                                            size: 14,
                                            class: if library_batches_loading() { "animate-spin motion-reduce:animate-none".to_string() } else { String::new() },
                                        }
                                        span { "{t.modal_refresh()}" }
                                    }
                                }
                            }

                            if let Some(err) = library_batches_error() {
                                div {
                                    role: "alert",
                                    class: "rounded-[12px] bg-beet-crimson-surface border border-beet-crimson-text/30 p-4 text-[13px] leading-[1.4] text-beet-crimson-text break-words",
                                    "{t.activity_err_load_imports(&err)}"
                                }
                            } else if library_batches_loading() && all_batches.is_empty() {
                                div { class: "rounded-[12px] bg-beet-surface-low border border-beet-border-subtle p-4 flex items-center gap-2 text-[13px] text-beet-text-tertiary",
                                    IconLoader { size: 14 }
                                    span { "{t.activity_loading_imports()}" }
                                }
                            } else if all_batches.is_empty() {
                                div { class: "rounded-[12px] bg-beet-surface-low border border-beet-border-subtle p-4 text-[13px] leading-[1.4] text-beet-text-secondary",
                                    "{t.activity_no_imports()}"
                                }
                            } else {
                                div { class: "space-y-3",
                                    for batch in visible_batches.iter() {
                                        {
                                            let (status_cls, status_text) = library_import_status_badge(batch.status, t);
                                            let mode_text = library_import_mode_label(batch.mode, t);
                                            let progress_cls = library_import_progress_bar_class(batch.status);
                                            let pct = (batch.completed_units.min(batch.total_units) * 100)
                                                .checked_div(batch.total_units)
                                                .unwrap_or(100);
                                            let is_external = batch.source_path != batch.target_path;
                                            let is_mutating = active_mutating_batch.is_some();
                                            let is_expanded = expanded_batch_id.as_deref() == Some(batch.id.as_str());
                                            let batch_id_pause = batch.id.clone();
                                            let batch_id_resume = batch.id.clone();
                                            let batch_id_cancel = batch.id.clone();
                                            let batch_id_needs = batch.id.clone();
                                            let batch_id_failed = batch.id.clone();
                                            let created_label = format_share_timestamp(&batch.created_at);

                                            rsx! {
                                                div {
                                                    key: "lib-batch-{batch.id}",
                                                    class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-4 space-y-4",
                                                    // Header row: title top-left, status pill always top-right, controls inline on desktop or cleanly below on mobile
                                                    div { class: "flex flex-col sm:flex-row sm:items-start sm:justify-between gap-3",
                                                        div { class: "min-w-0 flex-1 space-y-1",
                                                            div { class: "flex items-start justify-between gap-3",
                                                                p {
                                                                    class: "text-[15px] font-medium leading-[1.45] text-beet-text-primary truncate min-w-0",
                                                                    title: "{batch.source_path}",
                                                                    "{friendly_folder_name(&batch.source_path)}"
                                                                    if is_external {
                                                                        span { class: "text-beet-text-secondary font-normal", " -> {friendly_folder_name(&batch.target_path)}" }
                                                                    }
                                                                }
                                                                span { class: "sm:hidden px-2.5 py-1 rounded-full border tabular-nums-mono text-[11px] font-semibold tracking-[0.02em] leading-[1.2] shrink-0 {status_cls}",
                                                                    "{status_text}"
                                                                }
                                                            }
                                                            div { class: "flex flex-wrap items-center gap-x-2 gap-y-1 text-[13px] text-beet-text-secondary",
                                                                span { "{mode_text}" }
                                                                span { class: "text-beet-text-disabled", "·" }
                                                                span { class: "tabular-nums-mono text-[12px] font-medium tracking-[0.02em] text-beet-text-tertiary",
                                                                    "{created_label}"
                                                                }
                                                            }
                                                        }
                                                        div { class: "flex flex-wrap items-center gap-2 shrink-0",
                                                            span { class: "hidden sm:inline-flex px-2.5 py-1 rounded-full border tabular-nums-mono text-[11px] font-semibold tracking-[0.02em] leading-[1.2] {status_cls}",
                                                                "{status_text}"
                                                            }
                                                            if matches!(batch.status, LibraryImportBatchStatus::Running | LibraryImportBatchStatus::Queued) {
                                                                button {
                                                                    r#type: "button",
                                                                    disabled: is_mutating,
                                                                    class: "inline-flex items-center gap-2 h-9 px-3 rounded-[8px] bg-beet-surface-high border border-beet-border-default text-[13px] font-medium text-beet-text-primary hover:bg-beet-surface-highest cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed transition-colors",
                                                                    onclick: move |_| handle_batch_control.call((batch_id_pause.clone(), "pause")),
                                                                    IconPause { size: 14 }
                                                                    span { "{t.activity_pause()}" }
                                                                }
                                                                button {
                                                                    r#type: "button",
                                                                    disabled: is_mutating,
                                                                    class: "inline-flex items-center gap-2 h-9 px-3 rounded-[8px] bg-beet-crimson-surface border border-beet-crimson-text/30 text-[13px] font-medium text-beet-crimson-text hover:border-beet-crimson-text/50 hover:brightness-110 cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed transition-colors",
                                                                    onclick: move |_| handle_batch_control.call((batch_id_cancel.clone(), "cancel")),
                                                                    IconX { size: 14 }
                                                                    span { "{t.modal_cancel()}" }
                                                                }
                                                            } else if batch.status == LibraryImportBatchStatus::Paused {
                                                                button {
                                                                    r#type: "button",
                                                                    disabled: is_mutating,
                                                                    class: "inline-flex items-center gap-2 h-9 px-3 rounded-[8px] bg-beet-leaf-solid text-beet-leaf-ink text-[13px] font-semibold hover:brightness-105 cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed transition-[filter]",
                                                                    onclick: move |_| handle_batch_control.call((batch_id_resume.clone(), "resume")),
                                                                    IconPlay { size: 14 }
                                                                    span { "{t.activity_resume()}" }
                                                                }
                                                                button {
                                                                    r#type: "button",
                                                                    disabled: is_mutating,
                                                                    class: "inline-flex items-center gap-2 h-9 px-3 rounded-[8px] bg-beet-crimson-surface border border-beet-crimson-text/30 text-[13px] font-medium text-beet-crimson-text hover:border-beet-crimson-text/50 hover:brightness-110 cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed transition-colors",
                                                                    onclick: move |_| handle_batch_control.call((batch_id_cancel.clone(), "cancel")),
                                                                    IconX { size: 14 }
                                                                    span { "{t.modal_cancel()}" }
                                                                }
                                                            }
                                                        }
                                                    }

                                                    // Progress & typographic telemetry
                                                    div { class: "space-y-2",
                                                        div { class: "flex items-center justify-between gap-2 tabular-nums-mono text-[12px] font-medium tracking-[0.02em] text-beet-text-secondary",
                                                            span {
                                                                "{t.activity_batch_progress(batch.completed_units, batch.total_units, t.downloads_diag_files(batch.total_files as u64))}"
                                                            }
                                                            span { class: "text-beet-text-primary",
                                                                "{pct}%"
                                                            }
                                                        }
                                                        div {
                                                            role: "progressbar",
                                                            aria_label: t.activity_progress_aria(),
                                                            aria_valuemin: "0",
                                                            aria_valuemax: "100",
                                                            aria_valuenow: "{pct}",
                                                            class: "h-1.5 w-full bg-beet-surface-high rounded-full overflow-hidden",
                                                            div {
                                                                class: "h-full {progress_cls} rounded-full transition-all duration-300",
                                                                style: "width: {pct}%",
                                                            }
                                                        }
                                                        div { class: "flex flex-wrap items-center gap-x-4 gap-y-1 tabular-nums-mono text-[12px] tracking-[0.02em] text-beet-text-tertiary",
                                                            span { class: "text-beet-leaf-text whitespace-nowrap",
                                                                "{t.activity_count_imported(batch.imported_units)}"
                                                            }
                                                            if batch.needs_decision_units > 0 {
                                                                span { class: "text-beet-gold font-medium whitespace-nowrap",
                                                                    "{t.activity_count_need_attention(batch.needs_decision_units)}"
                                                                }
                                                            }
                                                            if batch.skipped_units > 0 {
                                                                span { class: "text-beet-text-secondary whitespace-nowrap",
                                                                    "{t.activity_count_skipped(batch.skipped_units)}"
                                                                }
                                                            }
                                                            if batch.failed_units > 0 {
                                                                span { class: "text-beet-crimson-text font-medium whitespace-nowrap",
                                                                    "{t.downloads_batch_failed(batch.failed_units)}"
                                                                }
                                                            }
                                                            if batch.already_indexed_files > 0 {
                                                                span { class: "whitespace-nowrap",
                                                                    "{t.activity_count_already_indexed(batch.already_indexed_files)}"
                                                                }
                                                            }
                                                        }
                                                    }

                                                    if let Some(ref err) = batch.error {
                                                        div {
                                                            role: "alert",
                                                            class: "rounded-[8px] bg-beet-crimson-surface border border-beet-crimson-text/30 p-3 text-[13px] leading-[1.4] text-beet-crimson-text break-words",
                                                            "{err}"
                                                        }
                                                    }

                                                    // Expandable Needs Attention / Failed controls
                                                    if batch.needs_decision_units > 0 || batch.failed_units > 0 || is_expanded {
                                                        div { class: "pt-3 border-t border-beet-border-subtle flex flex-wrap items-center gap-2",
                                                            if batch.needs_decision_units > 0 || (is_expanded && active_expanded_filter == LibraryImportItemStatus::NeedsDecision) {
                                                                {
                                                                    let active = is_expanded && active_expanded_filter == LibraryImportItemStatus::NeedsDecision;
                                                                    let btn_cls = if active {
                                                                        "bg-beet-gold-surface border-beet-gold/45 text-beet-gold"
                                                                    } else {
                                                                        "bg-beet-surface-high border-beet-border-default text-beet-gold hover:border-beet-gold/40 hover:bg-beet-surface-highest"
                                                                    };
                                                                    let chevron_cls = if active {
                                                                        "rotate-180 transition-transform duration-200"
                                                                    } else {
                                                                        "transition-transform duration-200"
                                                                    };
                                                                    rsx! {
                                                                        button {
                                                                            r#type: "button",
                                                                            aria_expanded: if active { "true" } else { "false" },
                                                                            class: "inline-flex items-center gap-2 h-9 px-3 rounded-[8px] border text-[13px] font-medium cursor-pointer transition-colors {btn_cls}",
                                                                            onclick: move |_| {
                                                                                if active {
                                                                                    collapse_expanded_batch.call(());
                                                                                } else {
                                                                                    load_expanded_items.call((batch_id_needs.clone(), LibraryImportItemStatus::NeedsDecision));
                                                                                }
                                                                            },
                                                                            span { "{t.activity_review_attention_n(batch.needs_decision_units)}" }
                                                                            Chevron { class: "{chevron_cls}" }
                                                                        }
                                                                    }
                                                                }
                                                            }
                                                            if batch.failed_units > 0 || (is_expanded && active_expanded_filter == LibraryImportItemStatus::Failed) {
                                                                {
                                                                    let active = is_expanded && active_expanded_filter == LibraryImportItemStatus::Failed;
                                                                    let btn_cls = if active {
                                                                        "bg-beet-crimson-surface border-beet-crimson-text/45 text-beet-crimson-text"
                                                                    } else {
                                                                        "bg-beet-surface-high border-beet-border-default text-beet-crimson-text hover:border-beet-crimson-text/40 hover:bg-beet-surface-highest"
                                                                    };
                                                                    let chevron_cls = if active {
                                                                        "rotate-180 transition-transform duration-200"
                                                                    } else {
                                                                        "transition-transform duration-200"
                                                                    };
                                                                    rsx! {
                                                                        button {
                                                                            r#type: "button",
                                                                            aria_expanded: if active { "true" } else { "false" },
                                                                            class: "inline-flex items-center gap-2 h-9 px-3 rounded-[8px] border text-[13px] font-medium cursor-pointer transition-colors {btn_cls}",
                                                                            onclick: move |_| {
                                                                                if active {
                                                                                    collapse_expanded_batch.call(());
                                                                                } else {
                                                                                    load_expanded_items.call((batch_id_failed.clone(), LibraryImportItemStatus::Failed));
                                                                                }
                                                                            },
                                                                            span { "{t.activity_review_failed_n(batch.failed_units)}" }
                                                                            Chevron { class: "{chevron_cls}" }
                                                                        }
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    }

                                                    if is_expanded {
                                                        div { class: "pt-2 space-y-3",
                                                            if let Some(err) = expanded_error() {
                                                                div {
                                                                    role: "alert",
                                                                    class: "rounded-[8px] bg-beet-crimson-surface border border-beet-crimson-text/30 p-3 text-[13px] leading-[1.4] text-beet-crimson-text break-words",
                                                                    "{err}"
                                                                }
                                                            }
                                                            if expanded_loading() && current_expanded_items.is_empty() {
                                                                div { class: "flex items-center gap-2 py-3 text-[13px] text-beet-text-tertiary",
                                                                    IconLoader { size: 14 }
                                                                    span { "{t.activity_loading_items()}" }
                                                                }
                                                            } else if current_expanded_items.is_empty() {
                                                                p { class: "text-[13px] text-beet-text-tertiary py-1",
                                                                    "{t.activity_no_items_remaining()}"
                                                                }
                                                            } else {
                                                                div { class: "space-y-2",
                                                                    for item in current_expanded_items.iter() {
                                                                        {
                                                                            let item_busy = active_resolving_item.is_some();
                                                                            let item_err = active_resolve_error
                                                                                .as_ref()
                                                                                .filter(|(id, _)| id == &item.id)
                                                                                .map(|(_, msg)| msg.clone());
                                                                            rsx! {
                                                                                LibraryImportItemRow {
                                                                                    key: "lib-item-{item.id}",
                                                                                    item: item.clone(),
                                                                                    mode: batch.mode,
                                                                                    busy: item_busy,
                                                                                    resolve_error: item_err,
                                                                                    on_resolve: move |pair| handle_resolve_library_item.call(pair),
                                                                                }
                                                                            }
                                                                        }
                                                                    }
                                                                }

                                                                if has_more_expanded_items(current_expanded_items.len(), current_expanded_total) {
                                                                    div { class: "pt-3 flex flex-wrap items-center justify-between gap-2 border-t border-beet-border-subtle",
                                                                        span { class: "tabular-nums-mono text-[12px] text-beet-text-tertiary",
                                                                            "{t.activity_showing_of(current_expanded_items.len(), current_expanded_total)}"
                                                                        }
                                                                        button {
                                                                            r#type: "button",
                                                                            disabled: expanded_loading_more() || expanded_loading(),
                                                                            class: "inline-flex items-center gap-2 h-9 px-3 rounded-[8px] bg-beet-surface-high border border-beet-border-default text-[13px] font-medium text-beet-text-primary hover:bg-beet-surface-highest cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed transition-colors",
                                                                            onclick: move |_| load_more_expanded_items.call(()),
                                                                            if expanded_loading_more() {
                                                                                IconLoader { size: 14 }
                                                                                span { "{t.modal_loading()}" }
                                                                            } else {
                                                                                span { "{t.activity_load_more_items()}" }
                                                                            }
                                                                        }
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    }

                                                    details { class: "group/tech pt-1 text-[12px]",
                                                        summary {
                                                            class: "list-none [&::-webkit-details-marker]:hidden inline-flex items-center gap-2 min-h-[32px] py-1 text-[12px] font-medium text-beet-text-tertiary hover:text-beet-text-secondary transition-colors cursor-pointer select-none rounded-[6px]",
                                                            Chevron { class: "transition-transform duration-150 -rotate-90 group-open/tech:rotate-0 text-beet-text-tertiary" }
                                                            span { "{t.downloads_tech_details()}" }
                                                        }
                                                        div { class: "mt-2 rounded-[8px] bg-beet-sunken/70 border border-beet-border-subtle p-3 space-y-2 text-[12px] text-beet-text-tertiary",
                                                            div { class: "flex flex-wrap items-center gap-2 break-all",
                                                                span { class: "text-beet-text-tertiary", "{t.downloads_label_source()}" }
                                                                span { class: "tabular-nums-mono text-beet-text-secondary", "{batch.source_path}" }
                                                            }
                                                            if is_external {
                                                                div { class: "flex flex-wrap items-center gap-2 break-all",
                                                                    span { class: "text-beet-text-tertiary", "{t.activity_target_label()}" }
                                                                    span { class: "tabular-nums-mono text-beet-text-secondary", "{batch.target_path}" }
                                                                }
                                                            }
                                                            div { class: "flex flex-wrap items-center gap-2 break-all",
                                                                span { class: "text-beet-text-tertiary", "{t.activity_batch_label()}" }
                                                                span { class: "tabular-nums-mono text-beet-text-secondary", "{batch.id}" }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }

                                    if total_batches > DEFAULT_VISIBLE_BATCHES {
                                        div { class: "pt-1 flex justify-start",
                                            button {
                                                r#type: "button",
                                                class: "inline-flex items-center gap-2 h-9 px-3 rounded-[8px] bg-beet-surface-high border border-beet-border-default text-[13px] font-medium text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-highest cursor-pointer transition-colors",
                                                onclick: move |_| {
                                                    let cur = *show_all_batches.peek();
                                                    show_all_batches.set(!cur);
                                                },
                                                if show_all_batches() {
                                                    "{t.activity_show_fewer()}"
                                                } else {
                                                    "{t.activity_show_all_imports(total_batches)}"
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        // 2. Playlist Import Jobs (always visible inside Imports tab)
                        section { class: "space-y-3",
                            div { class: "flex flex-wrap items-center justify-between gap-3",
                                div { class: "flex items-center gap-2",
                                    h2 { class: "text-[18px] font-semibold tracking-[-0.015em] leading-[1.25] text-beet-text-primary",
                                        "{t.activity_playlist_imports()}"
                                    }
                                    if !import_job_list.is_empty() {
                                        span { class: "px-2 py-0.5 rounded-full bg-beet-surface-high border border-beet-border-subtle tabular-nums-mono text-[11px] font-semibold text-beet-text-secondary",
                                            "{import_job_list.len()}"
                                        }
                                    }
                                }
                                div { class: "flex flex-wrap items-center gap-2",
                                    if import_history > 0 {
                                        button {
                                            r#type: "button",
                                            disabled: clearing_imports(),
                                            title: "{t.downloads_clear_history_hint()}",
                                            class: "inline-flex items-center gap-2 h-11 px-3 rounded-[8px] bg-beet-surface-high border border-beet-border-default text-[13px] font-medium text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-highest cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed transition-colors",
                                            onclick: move |_| {
                                                if clearing_imports() {
                                                    return;
                                                }
                                                clearing_imports.set(true);
                                                spawn(async move {
                                                    match auth.call(api::clear_finished_import_jobs()).await {
                                                        Ok(removed) => {
                                                            load_import_jobs.restart();
                                                            if removed > 0 {
                                                                studio.show_toast(t.activity_cleared_finished(removed));
                                                            }
                                                        }
                                                        Err(e) => {
                                                            studio.show_toast(t.activity_clear_failed(friendly_error(&e)));
                                                        }
                                                    }
                                                    clearing_imports.set(false);
                                                });
                                            },
                                            "{t.downloads_clear_history_n(import_history)}"
                                        }
                                    }
                                    button {
                                        r#type: "button",
                                        disabled: refreshing_imports,
                                        class: "inline-flex items-center gap-2 h-11 px-3 rounded-[8px] bg-beet-surface-high border border-beet-border-default text-[13px] font-medium text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-highest cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed transition-colors",
                                        onclick: move |_| load_import_jobs.restart(),
                                        IconRefreshCw {
                                            size: 14,
                                            class: if refreshing_imports { "animate-spin motion-reduce:animate-none".to_string() } else { String::new() },
                                        }
                                        span { "{t.modal_refresh()}" }
                                    }
                                }
                            }

                            if !import_jobs_loaded() && import_job_list.is_empty() {
                                div {
                                    role: "status",
                                    aria_busy: "true",
                                    class: "rounded-[12px] bg-beet-surface-low border border-beet-border-subtle p-4 flex items-center gap-2 text-[13px] text-beet-text-tertiary",
                                    IconLoader { size: 14 }
                                    span { "{t.activity_loading_playlist_imports()}" }
                                }
                            } else if import_job_list.is_empty() {
                                div { class: "rounded-[12px] bg-beet-surface-low border border-beet-border-subtle p-4 text-[13px] leading-[1.4] text-beet-text-secondary",
                                    "{t.activity_no_playlist_imports()}"
                                }
                            } else {
                                div {
                                    class: "rounded-[12px] bg-beet-surface-low border border-beet-border-subtle divide-y divide-beet-border-subtle outline-none",
                                    tabindex: "-1",
                                    "data-focus-list": "",
                                    for job in import_job_list.iter() {
                                        div {
                                            key: "imp-job-{job.job_id}-{job.state}",
                                            role: "group",
                                            aria_label: "{job.title}",
                                            class: "px-4 py-3 space-y-3 hover:bg-beet-surface/50 transition-colors",
                                            {
                                                let (badge_cls, status_text) = import_job_badge(&job.state, t);
                                                let is_resolving = resolving_job().is_some();
                                                let jid_skip = job.job_id.clone();
                                                let jid_retry = job.job_id.clone();
                                                let jid_dismiss = job.job_id.clone();
                                                let kept = DiscardTarget {
                                                    item: job.job_id.clone(),
                                                    title: job.title.clone(),
                                                };
                                                let can_retry = matches!(job.state.as_str(), "failed" | "cancelled");
                                                let summary = rsx! {
                                                    div { class: if job.state == "needs_decision" {
                                                        "flex flex-wrap items-start sm:items-center gap-2"
                                                    } else {
                                                        "flex flex-col sm:flex-row sm:items-center sm:justify-between gap-2"
                                                    },
                                                        div { class: if job.state == "needs_decision" {
                                                            "min-w-0 flex-1 basis-40 space-y-1"
                                                        } else {
                                                            "min-w-0 flex-1 space-y-1"
                                                        },
                                                            p { class: "text-[15px] font-medium leading-[1.45] text-beet-text-primary truncate",
                                                                "{job.title}"
                                                            }
                                                            if !job.artist.is_empty() {
                                                                p { class: "text-[13px] leading-[1.4] text-beet-text-secondary truncate",
                                                                    "{job.artist}"
                                                                }
                                                            }
                                                            if let Some(ref err) = job.error {
                                                                p { class: if job.state == "needs_decision" {
                                                                    "text-[13px] leading-[1.4] text-beet-gold break-words"
                                                                } else {
                                                                    "text-[13px] leading-[1.4] text-beet-crimson-text break-words"
                                                                },
                                                                    "{err}"
                                                                }
                                                            }
                                                        }
                                                        div { class: "flex items-center gap-2 shrink-0",
                                                            if can_retry {
                                                                button {
                                                                    r#type: "button",
                                                                    disabled: is_resolving,
                                                                    class: "inline-flex items-center gap-2 h-9 px-3 rounded-[8px] bg-beet-surface-high hover:bg-beet-leaf-surface border border-beet-border-default hover:border-beet-leaf-solid/35 text-[13px] font-medium text-beet-text-primary hover:text-beet-leaf-text cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed transition-colors",
                                                                    onclick: move |_| {
                                                                        if resolving_job.peek().is_some() {
                                                                            return;
                                                                        }
                                                                        let jid = jid_retry.clone();
                                                                        resolving_job.set(Some(jid.clone()));
                                                                        spawn(async move {
                                                                            match auth.call(api::retry_import_job(jid)).await {
                                                                                Ok(()) => {
                                                                                    load_import_jobs.restart();
                                                                                    studio.show_toast(t.activity_job_retry_queued());
                                                                                }
                                                                                Err(e) => {
                                                                                    studio.show_toast(t.activity_retry_failed(friendly_error(&e)));
                                                                                }
                                                                            }
                                                                            resolving_job.set(None);
                                                                        });
                                                                    },
                                                                    IconRefreshCw { size: 14 }
                                                                    span { "{t.modal_retry()}" }
                                                                }
                                                            }
                                                            if job.state == "failed" {
                                                                button {
                                                                    r#type: "button",
                                                                    disabled: is_resolving,
                                                                    class: "inline-flex items-center justify-center w-11 h-11 rounded-[8px] text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed transition-colors",
                                                                    title: "{t.downloads_dismiss()}",
                                                                    aria_label: "{t.downloads_dismiss()}",
                                                                    onclick: move |_| {
                                                                        let job_id = jid_dismiss.clone();
                                                                        spawn(async move {
                                                                            if let Err(e) = auth.call(api::dismiss_import_job(job_id)).await {
                                                                                studio.show_toast(t.activity_err_update_job(friendly_error(&e)));
                                                                            }
                                                                            load_import_jobs.restart();
                                                                        });
                                                                    },
                                                                    IconX { size: 16 }
                                                                }
                                                            }
                                                            span { class: "px-2.5 py-1 rounded-full border tabular-nums-mono text-[11px] font-semibold tracking-[0.02em] leading-[1.2] shrink-0 {badge_cls}",
                                                                "{status_text}"
                                                            }
                                                        }
                                                    }
                                                };
                                                let details = rsx! {
                                                    JobDiagnosticsPanel {
                                                        job_id: job.job_id.clone(),
                                                        failed: job.state == "failed",
                                                    }
                                                };
                                                rsx! {
                                                    if job.state == "needs_decision" {
                                                        ImportActions {
                                                            item: job.job_id.clone(),
                                                            summary: Some(summary.clone()),
                                                            details: Some(details.clone()),
                                                            on_load_choices: load_matches,
                                                            on_import: import_track,
                                                            on_discard: move |()| reviewing_discard.set(Some(kept.clone())),
                                                        }
                                                    } else {
                                                        {summary}
                                                    }
                                                    if job.state == "needs_source_choice" {
                                                        div { class: "pt-3 border-t border-beet-border-subtle space-y-2",
                                                            p { class: "text-[13px] text-beet-text-secondary",
                                                                "{t.activity_select_source_or_skip()}"
                                                            }
                                                            div { class: "flex flex-wrap items-center gap-2",
                                                                for cand in job.candidates.iter() {
                                                                    {
                                                                        let jid = job.job_id.clone();
                                                                        let idx = cand.candidate_index;
                                                                        rsx! {
                                                                            button {
                                                                                key: "imp-cand-{job.job_id}-{idx}",
                                                                                r#type: "button",
                                                                                disabled: is_resolving,
                                                                                title: "{cand.label}",
                                                                                class: "inline-flex items-center gap-2 h-9 px-3 rounded-[8px] bg-beet-surface-high hover:bg-beet-accent-surface border border-beet-border-default hover:border-beet-accent/40 text-[13px] text-beet-text-primary transition-colors cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed",
                                                                                onclick: move |_| resolve_import_job.call((jid.clone(), Some(idx))),
                                                                                span { class: "font-medium truncate max-w-[160px]", "{cand.source}" }
                                                                                span { class: "tabular-nums-mono text-[12px] text-beet-text-secondary", "{cand.quality}" }
                                                                                if cand.is_lossy {
                                                                                    span { class: "px-2 py-0.5 rounded-full bg-beet-gold-surface text-beet-gold tabular-nums-mono text-[11px] font-semibold",
                                                                                        "{t.activity_lossy_badge()}"
                                                                                    }
                                                                                }
                                                                            }
                                                                        }
                                                                    }
                                                                }
                                                                button {
                                                                    r#type: "button",
                                                                    disabled: is_resolving,
                                                                    class: "inline-flex items-center h-9 px-3 rounded-[8px] bg-beet-surface hover:bg-beet-crimson-surface border border-beet-border-subtle hover:border-beet-crimson-text/30 text-[13px] font-medium text-beet-text-secondary hover:text-beet-crimson-text transition-colors cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed",
                                                                    onclick: move |_| resolve_import_job.call((jid_skip.clone(), None)),
                                                                    "{t.activity_skip()}"
                                                                }
                                                            }
                                                        }
                                                    }

                                                    if job.state != "needs_decision" {
                                                        {details}
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    },

                    ActivityTab::Upgrades => rsx! {
                        // On-Keep Background Archival FLAC Upgrades
                        section { class: "space-y-3",
                            div { class: "space-y-1",
                                div { class: "flex items-center justify-between gap-3",
                                    div { class: "flex items-center gap-2 min-w-0",
                                        h2 { class: "text-[18px] font-semibold tracking-[-0.015em] leading-[1.25] text-beet-text-primary truncate",
                                            "{t.activity_archival_title()}"
                                        }
                                        if !upgrades.is_empty() {
                                            span { class: "px-2 py-0.5 rounded-full bg-beet-surface-high border border-beet-border-subtle tabular-nums-mono text-[11px] font-semibold text-beet-text-secondary shrink-0",
                                                "{upgrades.len()}"
                                            }
                                        }
                                    }
                                    button {
                                        r#type: "button",
                                        disabled: refreshing_upgrades(),
                                        class: "inline-flex items-center gap-2 h-9 px-3 rounded-[8px] bg-beet-surface-high border border-beet-border-default text-[13px] font-medium text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-highest disabled:opacity-50 disabled:cursor-not-allowed cursor-pointer transition-colors shrink-0",
                                        onclick: refresh_upgrades,
                                        IconRefreshCw {
                                            size: 14,
                                            class: if refreshing_upgrades() { "animate-spin motion-reduce:animate-none".to_string() } else { String::new() },
                                        }
                                        span { "{t.modal_refresh()}" }
                                    }
                                }
                                p { class: "text-[13px] leading-[1.4] text-beet-text-secondary",
                                    "{t.activity_archival_desc()}"
                                }
                            }

                            if !(studio.upgrades_loaded)() && upgrades.is_empty() {
                                div {
                                    role: "status",
                                    aria_busy: "true",
                                    class: "rounded-[12px] bg-beet-surface-low border border-beet-border-subtle p-4 flex items-center gap-2 text-[13px] text-beet-text-tertiary",
                                    IconLoader { size: 14 }
                                    span { "{t.activity_loading_upgrades()}" }
                                }
                            } else if upgrades.is_empty() {
                                div { class: "rounded-[12px] bg-beet-surface-low border border-beet-border-subtle p-4 text-[13px] leading-[1.4] text-beet-text-secondary",
                                    "{t.activity_no_upgrades()}"
                                }
                            } else {
                                div { class: "rounded-[12px] bg-beet-surface-low border border-beet-border-subtle divide-y divide-beet-border-subtle",
                                    for job in upgrades.iter() {
                                        {
                                            let (badge_cls, status_text) = match job.status {
                                                ArchivalUpgradeStatus::Completed => (
                                                    "bg-beet-leaf-surface border-beet-leaf-solid/35 text-beet-leaf-text",
                                                    t.care_upgrade_upgraded(),
                                                ),
                                                ArchivalUpgradeStatus::SkippedAlreadyLossless => (
                                                    "bg-beet-leaf-surface border-beet-leaf-solid/25 text-beet-leaf-text",
                                                    t.activity_already_lossless(),
                                                ),
                                                ArchivalUpgradeStatus::Searching | ArchivalUpgradeStatus::Downloading => (
                                                    "bg-beet-accent-surface border-beet-accent/35 text-beet-accent-text",
                                                    t.care_upgrade_upgrading(),
                                                ),
                                                ArchivalUpgradeStatus::Queued => (
                                                    "bg-beet-surface-high border-beet-border-default text-beet-text-secondary",
                                                    t.downloads_state_queued(),
                                                ),
                                                ArchivalUpgradeStatus::Failed => (
                                                    "bg-beet-crimson-surface border-beet-crimson-text/30 text-beet-crimson-text",
                                                    t.downloads_state_failed(),
                                                ),
                                            };
                                            let upgrade_failed = job.status == ArchivalUpgradeStatus::Failed;
                                            let is_retrying_upgrade = retrying_upgrade_id().is_some();
                                            let upgrade_id = job.id.clone();
                                            let upgrade_req = TriggerArchivalUpgradeRequest {
                                                navidrome_song_id: job.navidrome_song_id.clone(),
                                                discovery_track_id: None,
                                                artist: job.artist.clone(),
                                                title: job.title.clone(),
                                                album: job.album.clone(),
                                                recording_mbid: job.recording_mbid.clone(),
                                                folder_id: Some(job.folder_id.clone()),
                                                codec: Some(job.original_codec.clone()),
                                                duration_s: job.original_duration_s,
                                                trigger_reason: "manual".to_string(),
                                            };
                                            rsx! {
                                                div {
                                                    key: "arch-{job.id}",
                                                    class: "p-4 space-y-2 hover:bg-beet-surface/50 transition-colors",
                                                    div { class: "flex items-start justify-between gap-3",
                                                        div { class: "min-w-0 flex-1 space-y-1",
                                                            p { class: "text-[15px] font-medium leading-[1.45] text-beet-text-primary truncate",
                                                                "{job.title}"
                                                            }
                                                            p { class: "text-[13px] leading-[1.4] text-beet-text-secondary truncate",
                                                                "{job.artist} · {job.original_codec.to_ascii_uppercase()} -> FLAC · {friendly_trigger_label(&job.trigger_reason, t)}"
                                                            }
                                                        }
                                                        span { class: "px-2.5 py-1 rounded-full border tabular-nums-mono text-[11px] font-semibold tracking-[0.02em] leading-[1.2] shrink-0 {badge_cls}",
                                                            "{status_text}"
                                                        }
                                                    }
                                                    if let Some(ref err) = job.last_error {
                                                        p { class: "text-[13px] leading-[1.4] text-beet-crimson-text break-words",
                                                            "{err}"
                                                        }
                                                    }
                                                    if upgrade_failed {
                                                        div { class: "pt-1",
                                                            button {
                                                                r#type: "button",
                                                                disabled: is_retrying_upgrade,
                                                                class: "inline-flex items-center gap-2 h-9 px-3 rounded-[8px] bg-beet-surface-high hover:bg-beet-leaf-surface border border-beet-border-default hover:border-beet-leaf-solid/35 text-[13px] font-medium text-beet-text-primary hover:text-beet-leaf-text cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed transition-colors",
                                                                onclick: move |_| {
                                                                    if retrying_upgrade_id.peek().is_some() {
                                                                        return;
                                                                    }
                                                                    retrying_upgrade_id.set(Some(upgrade_id.clone()));
                                                                    let req = upgrade_req.clone();
                                                                    spawn(async move {
                                                                        match auth.call(api::trigger_archival_upgrade(req)).await {
                                                                            Ok(outcome) => {
                                                                                if let Ok(list) = auth.call(api::list_archival_upgrades()).await {
                                                                                    studio.archival_upgrades.set(list);
                                                                                }
                                                                                let msg = match outcome {
                                                                                    shared::download::ArchivalUpgradeOutcome::Enqueued { .. } => {
                                                                                        t.activity_toast_upgrade_queued()
                                                                                    }
                                                                                    shared::download::ArchivalUpgradeOutcome::AlreadyScheduled { .. } => {
                                                                                        t.activity_toast_upgrade_already()
                                                                                    }
                                                                                    shared::download::ArchivalUpgradeOutcome::AlreadyLossless { .. } => {
                                                                                        t.activity_toast_upgrade_lossless()
                                                                                    }
                                                                                    shared::download::ArchivalUpgradeOutcome::SkippedUnmatched => {
                                                                                        t.activity_toast_upgrade_no_match()
                                                                                    }
                                                                                    shared::download::ArchivalUpgradeOutcome::SkippedNotKept => {
                                                                                        t.activity_toast_upgrade_discovery()
                                                                                    }
                                                                                    shared::download::ArchivalUpgradeOutcome::NotFastAcquired => {
                                                                                        t.activity_toast_upgrade_ineligible()
                                                                                    }
                                                                                    shared::download::ArchivalUpgradeOutcome::Disabled => {
                                                                                        t.activity_toast_upgrade_disabled()
                                                                                    }
                                                                                };
                                                                                studio.show_toast(msg);
                                                                            }
                                                                            Err(e) => {
                                                                                studio.show_toast(t.activity_retry_failed(friendly_error(&e)));
                                                                            }
                                                                        }
                                                                        retrying_upgrade_id.set(None);
                                                                    });
                                                                },
                                                                IconRefreshCw { size: 14 }
                                                                span { "{t.modal_retry()}" }
                                                            }
                                                        }
                                                    }
                                                    if let Some(ref job_id) = job.job_id {
                                                        JobDiagnosticsPanel {
                                                            key: "{job_id}",
                                                            job_id: job_id.clone(),
                                                            failed: upgrade_failed,
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    },

                    ActivityTab::History => rsx! {
                        // 1. Shared Music History
                        section { class: "space-y-3",
                            div { class: "flex flex-col sm:flex-row sm:items-end sm:justify-between gap-3",
                                div { class: "space-y-1",
                                    div { class: "flex items-center gap-2",
                                        h2 { class: "text-[18px] font-semibold tracking-[-0.015em] leading-[1.25] text-beet-text-primary",
                                            "{t.share_shared_music()}"
                                        }
                                        if !share_entries.read().is_empty() {
                                            span { class: "px-2 py-0.5 rounded-full bg-beet-surface-high border border-beet-border-subtle tabular-nums-mono text-[11px] font-semibold text-beet-text-secondary",
                                                if share_next_cursor().is_some() {
                                                    "{share_entries.read().len()}+"
                                                } else {
                                                    "{share_entries.read().len()}"
                                                }
                                            }
                                        }
                                    }
                                    p { class: "text-[13px] leading-[1.4] text-beet-text-secondary",
                                        "{t.activity_shares_desc()}"
                                    }
                                }
                                div { class: "flex items-center justify-between sm:justify-end gap-2",
                                    div {
                                        role: "group",
                                        aria_label: t.activity_share_filter_aria(),
                                        class: "inline-flex items-center gap-1 p-1 rounded-[12px] bg-beet-surface-low border border-beet-border-subtle",
                                        for (dir, dir_key, label) in [
                                            (ShareDirection::All, "all", t.search_filter_all()),
                                            (ShareDirection::Incoming, "incoming", t.activity_share_received()),
                                            (ShareDirection::Outgoing, "outgoing", t.activity_share_sent()),
                                        ] {
                                            {
                                                let active = share_direction() == dir;
                                                let cls = if active {
                                                    "bg-beet-surface-high border-beet-border-default text-beet-text-primary"
                                                } else {
                                                    "border-transparent text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface/60"
                                                };
                                                rsx! {
                                                    button {
                                                        key: "share-dir-{dir_key}",
                                                        r#type: "button",
                                                        aria_pressed: if active { "true" } else { "false" },
                                                        class: "inline-flex items-center justify-center min-h-[36px] h-9 px-3 rounded-[8px] border text-[12px] font-medium transition-colors cursor-pointer {cls}",
                                                        onclick: move |_| share_direction.set(dir),
                                                        "{label}"
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    button {
                                        r#type: "button",
                                        disabled: share_loading(),
                                        class: "inline-flex items-center gap-2 h-9 px-3 rounded-[8px] bg-beet-surface-high border border-beet-border-default text-[13px] font-medium text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-highest cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed transition-colors shrink-0",
                                        onclick: move |_| load_share_history.call(share_direction()),
                                        IconRefreshCw {
                                            size: 14,
                                            class: if share_loading() { "animate-spin motion-reduce:animate-none".to_string() } else { String::new() },
                                        }
                                        span { "{t.modal_refresh()}" }
                                    }
                                }
                            }

                            if let Some(err) = share_error() {
                                div {
                                    role: "alert",
                                    class: "rounded-[12px] bg-beet-crimson-surface border border-beet-crimson-text/30 p-4 text-[13px] leading-[1.4] text-beet-crimson-text break-words",
                                    "{t.activity_err_load_shares(&err)}"
                                }
                            } else if share_loading() && share_entries.read().is_empty() {
                                div { class: "rounded-[12px] bg-beet-surface-low border border-beet-border-subtle p-4 flex items-center gap-2 text-[13px] text-beet-text-tertiary",
                                    IconLoader { size: 14 }
                                    span { "{t.activity_loading_shares()}" }
                                }
                            } else if share_entries.read().is_empty() {
                                div { class: "rounded-[12px] bg-beet-surface-low border border-beet-border-subtle p-4 text-[13px] leading-[1.4] text-beet-text-secondary",
                                    match share_direction() {
                                        ShareDirection::All => t.activity_no_shares_all(),
                                        ShareDirection::Incoming => t.activity_no_shares_received(),
                                        ShareDirection::Outgoing => t.activity_no_shares_sent(),
                                    }
                                }
                            } else {
                                {
                                    let current_user_id = auth.user_id();
                                    let current_username = auth.username();
                                    let entries = share_entries.read().clone();
                                    rsx! {
                                        div { class: "space-y-3",
                                            div { class: "rounded-[12px] bg-beet-surface-low border border-beet-border-subtle divide-y divide-beet-border-subtle overflow-hidden",
                                                for entry in entries.iter() {
                                                    {
                                                        let is_migration = entry.origin == ShareOrigin::Migration;
                                                        let is_outgoing = is_outgoing_share(
                                                            current_user_id.as_deref(),
                                                            current_username.as_deref(),
                                                            &entry.sender_user_id,
                                                            &entry.sender_username,
                                                        );
                                                        let (direction_label, dir_cls, detail_text) = if is_migration {
                                                            (
                                                                t.activity_migrated().to_string(),
                                                                "bg-beet-surface-high border-beet-border-default text-beet-text-primary",
                                                                Some(t.activity_migrated_from_legacy()),
                                                            )
                                                        } else if is_outgoing {
                                                            (
                                                                t.activity_sent_to(&entry.recipient_username),
                                                                "bg-beet-accent-surface border-beet-accent/35 text-beet-accent-text",
                                                                None,
                                                            )
                                                        } else {
                                                            (
                                                                t.activity_received_from(&entry.sender_username),
                                                                "bg-beet-leaf-surface border-beet-leaf-solid/35 text-beet-leaf-text",
                                                                None,
                                                            )
                                                        };
                                                        let (_mode_cls, mode_label, mode_tip) = link_mode_badge(entry.link_mode, t);
                                                        let timestamp = format_share_timestamp(&entry.created_at);
                                                        let subtitle = match (entry.artist.trim(), entry.album.trim()) {
                                                            ("", "") => None,
                                                            (artist, "") => Some(artist.to_string()),
                                                            ("", album) => Some(album.to_string()),
                                                            (artist, album) => Some(format!("{artist} · {album}")),
                                                        };
                                                        let can_open_batch = !is_migration
                                                            && !entry.batch_id.trim().is_empty();
                                                        let open_batch_id = entry.batch_id.clone();
                                                        let open_recipient_id = if is_outgoing {
                                                            Some(entry.recipient_user_id.clone())
                                                        } else {
                                                            None
                                                        };
                                                        let row_cls = if can_open_batch {
                                                            "w-full text-left p-4 flex flex-col sm:flex-row sm:items-center sm:justify-between gap-2 hover:bg-beet-surface/60 transition-colors cursor-pointer focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-beet-leaf-solid"
                                                        } else {
                                                            "p-4 flex flex-col sm:flex-row sm:items-center sm:justify-between gap-2 hover:bg-beet-surface/50 transition-colors"
                                                        };
                                                        let open_batch_id_key = open_batch_id.clone();
                                                        let open_recipient_id_key = open_recipient_id.clone();
                                                        rsx! {
                                                            div {
                                                                key: "share-{entry.id}",
                                                                role: can_open_batch.then_some("button"),
                                                                tabindex: can_open_batch.then_some("0"),
                                                                class: "{row_cls}",
                                                                onclick: move |_| {
                                                                    if can_open_batch {
                                                                        studio.open_shared_batch(
                                                                            open_batch_id.clone(),
                                                                            None,
                                                                            open_recipient_id.clone(),
                                                                        );
                                                                    }
                                                                },
                                                                onkeydown: move |evt: KeyboardEvent| {
                                                                    if can_open_batch
                                                                        && matches!(
                                                                            evt.key(),
                                                                            Key::Enter | Key::Character(_)
                                                                        )
                                                                    {
                                                                        let is_space = matches!(
                                                                            evt.key(),
                                                                            Key::Character(ref s) if s == " "
                                                                        );
                                                                        if evt.key() == Key::Enter || is_space {
                                                                            evt.prevent_default();
                                                                            studio.open_shared_batch(
                                                                                open_batch_id_key.clone(),
                                                                                None,
                                                                                open_recipient_id_key.clone(),
                                                                            );
                                                                        }
                                                                    }
                                                                },
                                                                div { class: "min-w-0 flex-1 space-y-1",
                                                                    div { class: "flex items-start justify-between gap-3",
                                                                        p { class: "text-[15px] font-medium leading-[1.45] text-beet-text-primary truncate min-w-0",
                                                                            "{entry.title}"
                                                                        }
                                                                        div { class: "sm:hidden flex items-center gap-1.5 max-w-[55%] shrink-0",
                                                                            span {
                                                                                class: "truncate px-2.5 py-1 rounded-full border tabular-nums-mono text-[11px] font-semibold tracking-[0.02em] leading-[1.2] {dir_cls}",
                                                                                title: "{direction_label}",
                                                                                "{direction_label}"
                                                                            }
                                                                            if can_open_batch {
                                                                                IconChevronRight { size: 15, class: "text-beet-text-tertiary shrink-0".to_string() }
                                                                            }
                                                                        }
                                                                    }
                                                                    if let Some(sub) = subtitle {
                                                                        p { class: "text-[13px] leading-[1.4] text-beet-text-secondary truncate",
                                                                            "{sub}"
                                                                        }
                                                                    }
                                                                    if let Some(detail) = detail_text {
                                                                        p { class: "text-[12px] text-beet-text-tertiary",
                                                                            "{detail}"
                                                                        }
                                                                    }
                                                                    div { class: "sm:hidden flex flex-wrap items-center gap-2",
                                                                        p {
                                                                            class: "tabular-nums-mono text-[12px] font-medium tracking-[0.02em] text-beet-text-tertiary",
                                                                            title: "{mode_tip}",
                                                                            "{mode_label} · {timestamp}"
                                                                        }
                                                                        if !is_migration && entry.origin != ShareOrigin::Ui {
                                                                            span { class: "px-2 py-0.5 rounded-full border bg-beet-surface-high border-beet-border-subtle text-beet-text-tertiary tabular-nums-mono text-[11px] font-semibold",
                                                                                "{entry.origin.as_str()}"
                                                                            }
                                                                        }
                                                                    }
                                                                }
                                                                div { class: "hidden sm:flex items-center gap-3 shrink-0",
                                                                    span {
                                                                        class: "tabular-nums-mono text-[12px] font-medium tracking-[0.02em] text-beet-text-tertiary",
                                                                        title: "{mode_tip}",
                                                                        "{mode_label} · {timestamp}"
                                                                    }
                                                                    span { class: "px-2.5 py-1 rounded-full border tabular-nums-mono text-[11px] font-semibold tracking-[0.02em] leading-[1.2] shrink-0 {dir_cls}",
                                                                        "{direction_label}"
                                                                    }
                                                                    if !is_migration && entry.origin != ShareOrigin::Ui {
                                                                        span { class: "px-2 py-0.5 rounded-full border bg-beet-surface-high border-beet-border-subtle text-beet-text-tertiary tabular-nums-mono text-[11px] font-semibold",
                                                                            "{entry.origin.as_str()}"
                                                                        }
                                                                    }
                                                                    if can_open_batch {
                                                                        IconChevronRight { size: 15, class: "text-beet-text-tertiary shrink-0".to_string() }
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }

                                            if share_next_cursor().is_some() {
                                                div { class: "flex justify-start",
                                                    button {
                                                        r#type: "button",
                                                        disabled: share_loading_more() || share_loading(),
                                                        class: "inline-flex items-center gap-2 h-9 px-3 rounded-[8px] bg-beet-surface-high border border-beet-border-default text-[13px] font-medium text-beet-text-primary hover:bg-beet-surface-highest cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed transition-colors",
                                                        onclick: move |_| load_more_shares.call(()),
                                                        if share_loading_more() {
                                                            IconLoader { size: 14 }
                                                            span { "{t.modal_loading()}" }
                                                        } else {
                                                            span { "{t.activity_load_more_shares()}" }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        // 2. Multi-Listener Delete Guard Audit History
                        DeletionHistoryTab {}
                    },
                }
            }

            // Library Import modal mounted once at the bottom of ActivityPage
            LibraryImportModal {
                open: import_modal_open,
                on_started: move |batch: LibraryImportBatch| {
                    upsert_library_batch(&mut library_batches.write(), batch);
                },
            }
            if let Some(target) = reviewing_discard() {
                DiscardReview {
                    target,
                    requests: discard_requests,
                    on_close: move |_| reviewing_discard.set(None),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use shared::library_import::LibraryImportOrigin;

    fn sample_batch(
        id: &str,
        status: LibraryImportBatchStatus,
        needs_decision: u64,
        failed: u64,
    ) -> LibraryImportBatch {
        LibraryImportBatch {
            id: id.to_string(),
            user_id: "u1".to_string(),
            target_folder_id: "f1".to_string(),
            target_path: "/music/u1".to_string(),
            source_path: "/music/u1".to_string(),
            mode: LibraryImportMode::TagAndOrganize,
            status,
            total_units: 10,
            total_files: 10,
            completed_units: 5,
            imported_units: 5,
            needs_decision_units: needs_decision,
            skipped_units: 0,
            failed_units: failed,
            already_indexed_files: 0,
            origin: LibraryImportOrigin::Ui,
            error: None,
            created_at: "2026-01-01T00:00:00Z".to_string(),
            updated_at: "2026-01-01T00:00:00Z".to_string(),
            finished_at: None,
        }
    }

    fn sample_import_job(id: &str, state: &str) -> ImportJobSummary {
        ImportJobSummary {
            job_id: id.to_string(),
            batch_id: "pl-batch-1".to_string(),
            artist: "Artist".to_string(),
            title: "Track".to_string(),
            state: state.to_string(),
            error: None,
            candidates: vec![],
        }
    }

    fn sample_upgrade(id: &str, status: ArchivalUpgradeStatus) -> ArchivalUpgradeJob {
        ArchivalUpgradeJob {
            id: id.to_string(),
            user_id: "u1".to_string(),
            folder_id: "f1".to_string(),
            navidrome_song_id: Some("s1".to_string()),
            artist: "Artist".to_string(),
            title: "Track".to_string(),
            album: None,
            recording_mbid: None,
            original_codec: "opus".to_string(),
            original_backend: "ytdlp".to_string(),
            original_duration_s: Some(210),
            trigger_reason: "kept".to_string(),
            status,
            job_id: None,
            attempts: 1,
            last_error: None,
            created_at: "2026-01-01T00:00:00Z".to_string(),
            updated_at: "2026-01-01T00:00:00Z".to_string(),
        }
    }

    fn sample_item(id: &str, seq: u64) -> LibraryImportItem {
        LibraryImportItem {
            id: id.to_string(),
            batch_id: "b1".to_string(),
            seq,
            source_path: format!("/music/{id}.flac"),
            display_name: format!("Track {seq}"),
            is_album_dir: false,
            file_count: 1,
            status: LibraryImportItemStatus::NeedsDecision,
            skip_kind: Some("no_match".to_string()),
            failure: None,
            choices: None,
            updated_at: "2026-01-01T00:00:00Z".to_string(),
        }
    }

    fn sample_share(id: &str) -> ShareHistoryEntry {
        ShareHistoryEntry {
            id: id.to_string(),
            batch_id: "sb1".to_string(),
            sender_user_id: "u1".to_string(),
            sender_username: "alice".to_string(),
            recipient_user_id: "u2".to_string(),
            recipient_username: "bob".to_string(),
            source_song_id: "s1".to_string(),
            target_song_id: Some("s2".to_string()),
            source_path: String::new(),
            target_path: String::new(),
            artist: "Artist".to_string(),
            album: "Album".to_string(),
            title: format!("Title {id}"),
            link_mode: LinkMode::Hardlink,
            origin: ShareOrigin::Ui,
            created_at: "2026-01-01T00:00:00Z".to_string(),
        }
    }

    #[test]
    fn transfers_badge_prioritizes_attention_over_active() {
        assert_eq!(transfers_tab_badge(0, 0, 0, 0), None);
        assert_eq!(
            transfers_tab_badge(0, 0, 2, 1),
            Some(TabBadge {
                count: 3,
                tone: TabBadgeTone::Active,
            })
        );
        assert_eq!(
            transfers_tab_badge(2, 1, 5, 3),
            Some(TabBadge {
                count: 3,
                tone: TabBadgeTone::Attention,
            })
        );
    }

    #[test]
    fn imports_badge_combines_library_and_playlist_attention_and_active() {
        assert_eq!(imports_tab_badge(&[], &[]), None);

        let active_batches = vec![
            sample_batch("b1", LibraryImportBatchStatus::Running, 0, 0),
            sample_batch("b2", LibraryImportBatchStatus::Paused, 0, 0),
            sample_batch("b3", LibraryImportBatchStatus::Completed, 0, 0),
        ];
        let active_jobs = vec![
            sample_import_job("j1", "downloading"),
            sample_import_job("j2", "done"),
        ];
        assert_eq!(
            imports_tab_badge(&active_batches, &active_jobs),
            Some(TabBadge {
                count: 3,
                tone: TabBadgeTone::Active,
            })
        );

        let attention_batches = vec![
            sample_batch("b1", LibraryImportBatchStatus::Running, 2, 1),
            sample_batch("b2", LibraryImportBatchStatus::Completed, 0, 3),
        ];
        let attention_jobs = vec![
            sample_import_job("j1", "needs_source_choice"),
            sample_import_job("j2", "needs_decision"),
            sample_import_job("j3", "failed"),
            sample_import_job("j4", "searching"),
        ];
        assert_eq!(
            imports_tab_badge(&attention_batches, &attention_jobs),
            Some(TabBadge {
                count: 9,
                tone: TabBadgeTone::Attention,
            })
        );
    }

    #[test]
    fn upgrades_badge_prioritizes_failed_over_active() {
        assert_eq!(upgrades_tab_badge(&[]), None);

        let completed = vec![
            sample_upgrade("u1", ArchivalUpgradeStatus::Completed),
            sample_upgrade("u2", ArchivalUpgradeStatus::SkippedAlreadyLossless),
        ];
        assert_eq!(upgrades_tab_badge(&completed), None);

        let active = vec![
            sample_upgrade("u1", ArchivalUpgradeStatus::Queued),
            sample_upgrade("u2", ArchivalUpgradeStatus::Downloading),
            sample_upgrade("u3", ArchivalUpgradeStatus::Completed),
        ];
        assert_eq!(
            upgrades_tab_badge(&active),
            Some(TabBadge {
                count: 2,
                tone: TabBadgeTone::Active,
            })
        );

        let mixed = vec![
            sample_upgrade("u1", ArchivalUpgradeStatus::Searching),
            sample_upgrade("u2", ArchivalUpgradeStatus::Failed),
            sample_upgrade("u3", ArchivalUpgradeStatus::Failed),
        ];
        assert_eq!(
            upgrades_tab_badge(&mixed),
            Some(TabBadge {
                count: 2,
                tone: TabBadgeTone::Error,
            })
        );
    }

    #[test]
    fn batch_slicing_respects_default_cap_and_show_all_toggle() {
        assert_eq!(visible_batch_count(0, false), 0);
        assert_eq!(visible_batch_count(3, false), 3);
        assert_eq!(visible_batch_count(5, false), 5);
        assert_eq!(visible_batch_count(12, false), 5);
        assert_eq!(visible_batch_count(12, true), 12);
    }

    #[test]
    fn expanded_item_pagination_and_dedup_merge() {
        assert!(has_more_expanded_items(50, 120));
        assert!(!has_more_expanded_items(50, 50));
        assert!(!has_more_expanded_items(51, 50));

        let mut list = vec![sample_item("a", 1), sample_item("b", 2)];
        let mut updated_b = sample_item("b", 2);
        updated_b.display_name = "Updated Track 2".to_string();
        merge_expanded_items(&mut list, vec![sample_item("d", 4), updated_b, sample_item("c", 3)]);

        let ids: Vec<&str> = list.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids, vec!["a", "b", "c", "d"]);
        assert_eq!(list[1].display_name, "Updated Track 2");
    }

    #[test]
    fn share_cursor_offset_and_dedup_append() {
        assert_eq!(next_share_offset(None, 50), None);
        assert_eq!(next_share_offset(Some("50"), 50), Some(50));
        assert_eq!(next_share_offset(Some(" 100 "), 50), Some(100));
        assert_eq!(next_share_offset(Some("opaque"), 50), Some(50));

        let mut entries = vec![sample_share("s1"), sample_share("s2")];
        append_share_entries(&mut entries, vec![sample_share("s2"), sample_share("s3")]);
        let ids: Vec<&str> = entries.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, vec!["s1", "s2", "s3"]);
    }

    #[test]
    fn ws_expanded_item_skips_out_of_range_append_when_unloaded_gap_exists() {
        let mut loaded: Vec<LibraryImportItem> = (1..=50)
            .map(|seq| sample_item(&format!("i{seq}"), seq))
            .collect();

        // New seq=61 arrives while 51..=60 are still unloaded (total=61).
        apply_ws_expanded_item(
            &mut loaded,
            sample_item("i61", 61),
            LibraryImportItemStatus::NeedsDecision,
            61,
        );
        assert_eq!(loaded.len(), 50);
        assert!(loaded.iter().all(|i| i.seq <= 50));

        // Updating an already-loaded item (seq=12) out of NeedsDecision removes it cleanly.
        let mut resolved_12 = sample_item("i12", 12);
        resolved_12.status = LibraryImportItemStatus::Imported;
        apply_ws_expanded_item(
            &mut loaded,
            resolved_12,
            LibraryImportItemStatus::NeedsDecision,
            60,
        );
        assert_eq!(loaded.len(), 49);
        assert!(!loaded.iter().any(|i| i.id == "i12"));

        // When all items are loaded (no gap), a new trailing item appends live.
        let mut small = vec![sample_item("a", 1), sample_item("b", 2)];
        apply_ws_expanded_item(
            &mut small,
            sample_item("c", 3),
            LibraryImportItemStatus::NeedsDecision,
            3,
        );
        assert_eq!(small.len(), 3);
        assert_eq!(small[2].id, "c");
    }

    #[test]
    fn resolve_expanded_item_preserves_paginated_pages() {
        let mut loaded: Vec<LibraryImportItem> = (1..=75)
            .map(|seq| sample_item(&format!("i{seq}"), seq))
            .collect();
        let page1_returned: Vec<LibraryImportItem> = (1..=50)
            .map(|seq| sample_item(&format!("i{seq}"), seq))
            .collect();

        // Resolving item on page 2 (i60) removes only i60 and preserves the rest of page 2.
        apply_resolved_expanded_item(
            &mut loaded,
            "i60",
            &page1_returned,
            LibraryImportItemStatus::NeedsDecision,
        );
        assert_eq!(loaded.len(), 74);
        assert!(!loaded.iter().any(|i| i.id == "i60"));
        assert!(loaded.iter().any(|i| i.id == "i75"));
    }

    #[test]
    fn format_share_timestamp_handles_rfc3339_sqlite_and_empty() {
        assert_eq!(format_share_timestamp(""), "");
        assert_eq!(
            format_share_timestamp("2026-11-30T07:33:29Z"),
            "2026-11-30 07:33 UTC"
        );
        assert_eq!(
            format_share_timestamp("2026-11-30 07:33:29"),
            "2026-11-30 07:33 UTC"
        );
        assert_eq!(format_share_timestamp("raw"), "raw");
    }

    #[test]
    fn outgoing_share_prefers_user_id_with_username_fallback() {
        assert!(is_outgoing_share(Some("u1"), Some("alice-renamed"), "u1", "alice"));
        assert!(!is_outgoing_share(Some("u2"), Some("alice"), "u1", "alice"));
        assert!(is_outgoing_share(None, Some("Alice"), "u1", "alice"));
        assert!(!is_outgoing_share(Some("u1"), Some("Former user"), "", "Former user"));
        assert!(!is_outgoing_share(None, Some("bob"), "u1", "alice"));
    }
}
