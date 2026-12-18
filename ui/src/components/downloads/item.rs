use std::future::Future;
use std::pin::Pin;

use dioxus::prelude::*;
use shared::download::{DownloadProgress, DownloadState, ImportChoice, IndexState, SkipKind};
use soulbeet_i18n::format::format_bytes;
use soulbeet_i18n::{use_i18n, Translator};
#[cfg(test)]
use soulbeet_i18n::Locale;

use super::diagnostics::JobDiagnosticsPanel;
use super::picker::{ChoicesLoader, MatchPicker};
use super::MatchPickerFailure as Failure;
use crate::{
    Chevron, IconChevronDown, IconChevronUp, IconDisc3, IconLoader, IconX, LossyChip, RowAction,
    RowActionVariant,
};

/// How a row's state is shown: badge text, tooltip, semantic state hook, and styling classes.
#[derive(Debug, PartialEq)]
pub(crate) struct Badge {
    pub title: String,
    pub data_state: &'static str,
    pub border: &'static str,
    pub class: &'static str,
    pub text: &'static str,
}

pub(crate) fn badge_t(t: Translator, state: &DownloadState) -> Badge {
    let (title, data_state, border, class, text) = match state {
        DownloadState::Queued => (
            t.downloads_state_queued().to_string(),
            "queued",
            "border-beet-border-subtle",
            "bg-beet-surface-high text-beet-text-tertiary border border-beet-border-subtle",
            t.downloads_state_queued(),
        ),
        DownloadState::InProgress => (
            t.downloads_state_downloading().to_string(),
            "downloading",
            "border-beet-leaf-solid/35",
            "bg-beet-leaf-surface text-beet-leaf-text border border-beet-leaf-solid/25",
            t.downloads_state_downloading(),
        ),
        DownloadState::Completed => (
            t.downloads_state_downloaded_title().to_string(),
            "downloaded",
            "border-beet-leaf-solid/30",
            "bg-beet-leaf-surface text-beet-leaf-text border border-beet-leaf-solid/25",
            t.downloads_state_downloaded(),
        ),
        DownloadState::ImportQueued(n) => (
            waiting_text_t(t, *n),
            "waiting",
            "border-beet-accent-solid/30",
            "bg-beet-accent-surface text-beet-accent-text border border-beet-accent-solid/25",
            t.downloads_state_waiting(),
        ),
        DownloadState::Importing => (
            t.downloads_state_organizing_title().to_string(),
            "organizing",
            "border-beet-accent-solid/35",
            "bg-beet-accent-surface text-beet-accent-text border border-beet-accent-solid/30",
            t.downloads_state_organizing(),
        ),
        DownloadState::Imported => (
            t.downloads_state_in_library().to_string(),
            "imported",
            "border-beet-leaf-solid/30",
            "bg-beet-leaf-surface text-beet-leaf-glow border border-beet-leaf-solid/25",
            t.downloads_state_in_library(),
        ),
        DownloadState::ImportSkipped => (
            t.downloads_state_needs_match_title().to_string(),
            "needs_match",
            "border-beet-gold/35",
            "bg-beet-gold-surface text-beet-gold border border-beet-gold/35",
            t.downloads_state_needs_match(),
        ),
        DownloadState::Failed(_) => (
            t.downloads_state_failed().to_string(),
            "failed",
            "border-beet-crimson-text/35",
            "bg-beet-crimson-surface text-beet-crimson-text border border-beet-crimson-text/30",
            t.downloads_state_failed(),
        ),
        DownloadState::Cancelled => (
            t.downloads_state_cancelled().to_string(),
            "cancelled",
            "border-beet-border-subtle",
            "bg-beet-surface-high text-beet-text-tertiary border border-beet-border-subtle",
            t.downloads_state_cancelled(),
        ),
    };
    Badge {
        title,
        data_state,
        border,
        class,
        text,
    }
}

#[cfg(test)]
pub(crate) fn badge(state: &DownloadState) -> Badge {
    badge_t(Translator(Locale::En), state)
}

/// Whether this row was skipped only because the track is already present in the library.
pub(crate) fn is_already_in_library(row: &DownloadProgress) -> bool {
    matches!(row.state, DownloadState::ImportSkipped)
        && row.skip == Some(SkipKind::AlreadyInLibrary)
}

pub(crate) fn already_in_library_badge_t(t: Translator) -> Badge {
    Badge {
        title: t.downloads_state_already_in_library().to_string(),
        data_state: "already-in-library",
        border: "border-beet-leaf-solid/30",
        class: "bg-beet-leaf-surface text-beet-leaf-glow border border-beet-leaf-solid/25",
        text: t.downloads_state_in_library(),
    }
}

pub(crate) fn row_badge_t(t: Translator, row: &DownloadProgress) -> Badge {
    if is_already_in_library(row) {
        already_in_library_badge_t(t)
    } else {
        badge_t(t, &row.state)
    }
}

#[cfg(test)]
pub(crate) fn row_badge(row: &DownloadProgress) -> Badge {
    row_badge_t(Translator(Locale::En), row)
}

/// The row's note and its text class: why it was skipped or failed, or what to
/// know about an import that went through (untagged, warnings).
fn reason(row: &DownloadProgress) -> Option<(&'static str, &str)> {
    let class = match row.state {
        DownloadState::ImportSkipped if is_already_in_library(row) => "text-beet-text-secondary",
        DownloadState::ImportSkipped | DownloadState::Imported => "text-beet-gold",
        DownloadState::Failed(_) => "text-beet-crimson-text",
        _ => return None,
    };
    row.error.as_deref().map(|note| (class, note))
}

/// The row's note line: its reason, else why the last cancel was refused.
fn note<'a>(
    row: &'a DownloadProgress,
    cancel_refusal: Option<&'a str>,
) -> Option<(&'static str, &'a str)> {
    reason(row).or_else(|| cancel_refusal.map(|refusal| ("text-beet-crimson-text", refusal)))
}

/// An imported row's line on Navidrome and its text class: whether it lists the file yet, or why
/// not.
fn index_line_t(t: Translator, row: &DownloadProgress) -> Option<(&'static str, &str)> {
    if row.state != DownloadState::Imported {
        return None;
    }
    Some(match row.index.as_ref()? {
        IndexState::Waiting => ("text-beet-text-secondary", t.downloads_adding_to_library()),
        IndexState::Listed => ("text-beet-leaf-text", t.downloads_in_library_lower()),
        IndexState::Failed(failure) => ("text-beet-gold", failure.message.as_str()),
    })
}

/// Cancels the row's transfer. Resolves to why the server refused, if it did.
pub type CancelHandler =
    Callback<DownloadProgress, Pin<Box<dyn Future<Output = Result<(), String>>>>>;

/// Imports the row's item again the way the choice says. Resolves to Ok once
/// the server accepted it.
pub type ImportHandler =
    Callback<(String, ImportChoice), Pin<Box<dyn Future<Output = Result<(), Failure>>>>>;

/// Discards a kept skipped/failed import and deletes its staged files.
/// Second element is `true` when triggered from inside MatchPicker.
pub type DiscardHandler =
    Callback<(String, bool), Pin<Box<dyn Future<Output = Result<(), Failure>>>>>;

fn waiting_text_t(t: Translator, ahead: u32) -> String {
    t.downloads_state_waiting_ahead(ahead)
}

/// Only rows whose import job the server kept are `retryable`, so a failed
/// download or a row with nothing left to import never offers a retry.
pub(crate) fn shows_retry(row: &DownloadProgress) -> bool {
    matches!(
        row.state,
        DownloadState::ImportSkipped | DownloadState::Failed(_)
    ) && !is_already_in_library(row)
        && row.retryable
}

/// Aggregate progress and status breakdown for a grouped multi-track album batch.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AlbumBatchSummary {
    pub total: usize,
    pub in_library: usize,
    pub already_in_library: usize,
    pub downloading: usize,
    pub queued: usize,
    pub organizing: usize,
    pub needing_match: usize,
    pub failed: usize,
    pub cancelled: usize,
    pub waiting_ahead: Option<u32>,
    pub aggregate_percent: u8,
    pub total_bytes: u64,
    pub active_speed: f64,
}

impl AlbumBatchSummary {
    pub(crate) fn from_rows(rows: &[DownloadProgress]) -> Self {
        let total = rows.len();
        let mut in_library = 0usize;
        let mut already_in_library = 0usize;
        let mut downloading = 0usize;
        let mut queued = 0usize;
        let mut organizing = 0usize;
        let mut needing_match = 0usize;
        let mut failed = 0usize;
        let mut cancelled = 0usize;
        let mut waiting_ahead: Option<u32> = None;
        let mut percent_sum = 0.0f64;
        let mut total_bytes = 0u64;
        let mut active_speed = 0.0f64;

        for row in rows {
            total_bytes = total_bytes.saturating_add(row.size);
            match row.state {
                DownloadState::Imported => {
                    in_library += 1;
                    percent_sum += 100.0;
                }
                DownloadState::InProgress => {
                    downloading += 1;
                    percent_sum += row.percent.clamp(0.0, 100.0);
                    if row.speed > 0.0 {
                        active_speed += row.speed;
                    }
                }
                DownloadState::Queued => {
                    queued += 1;
                    percent_sum += row.percent.clamp(0.0, 100.0);
                }
                DownloadState::Completed | DownloadState::Importing => {
                    organizing += 1;
                    percent_sum += 100.0;
                }
                DownloadState::ImportQueued(ahead) => {
                    organizing += 1;
                    waiting_ahead = Some(waiting_ahead.map_or(ahead, |prev| prev.min(ahead)));
                    percent_sum += 100.0;
                }
                DownloadState::ImportSkipped => {
                    if is_already_in_library(row) {
                        in_library += 1;
                        already_in_library += 1;
                    } else {
                        needing_match += 1;
                    }
                    percent_sum += 100.0;
                }
                DownloadState::Failed(_) => {
                    failed += 1;
                    percent_sum += row.percent.clamp(0.0, 100.0);
                }
                DownloadState::Cancelled => {
                    cancelled += 1;
                    percent_sum += row.percent.clamp(0.0, 100.0);
                }
            }
        }

        let aggregate_percent = if total == 0 {
            0
        } else {
            (percent_sum / total as f64).round().clamp(0.0, 100.0) as u8
        };

        Self {
            total,
            in_library,
            already_in_library,
            downloading,
            queued,
            organizing,
            needing_match,
            failed,
            cancelled,
            waiting_ahead,
            aggregate_percent,
            total_bytes,
            active_speed,
        }
    }

    pub(crate) fn summary_text_t(&self, t: Translator) -> String {
        let mut parts = Vec::new();
        if self.in_library > 0 {
            parts.push(t.downloads_batch_in_lib(self.total as u64, self.in_library));
        }
        if self.downloading > 0 {
            parts.push(t.downloads_batch_downloading(self.downloading));
        }
        if self.organizing > 0 {
            parts.push(t.downloads_batch_organizing(self.organizing));
        }
        if self.queued > 0 {
            parts.push(t.downloads_batch_queued(self.queued));
        }
        if self.needing_match > 0 {
            parts.push(t.downloads_batch_needing_match(self.needing_match));
        }
        if self.failed > 0 {
            parts.push(t.downloads_batch_failed(self.failed));
        }
        if self.cancelled > 0 {
            parts.push(t.downloads_batch_cancelled(self.cancelled));
        }
        if parts.is_empty() {
            t.player_track_count(self.total as u64)
        } else {
            parts.join(" · ")
        }
    }

    #[cfg(test)]
    pub(crate) fn summary_text(&self) -> String {
        self.summary_text_t(Translator(Locale::En))
    }

    pub(crate) fn badge_t(&self, t: Translator) -> Badge {
        if self.needing_match > 0 {
            badge_t(t, &DownloadState::ImportSkipped)
        } else if self.failed > 0 {
            badge_t(t, &DownloadState::Failed(String::new()))
        } else if self.downloading > 0 {
            badge_t(t, &DownloadState::InProgress)
        } else if self.organizing > 0 {
            if let Some(ahead) = self.waiting_ahead {
                badge_t(t, &DownloadState::ImportQueued(ahead))
            } else {
                badge_t(t, &DownloadState::Importing)
            }
        } else if self.queued > 0 {
            badge_t(t, &DownloadState::Queued)
        } else if self.already_in_library == self.total && self.total > 0 {
            already_in_library_badge_t(t)
        } else if self.in_library == self.total && self.total > 0 {
            badge_t(t, &DownloadState::Imported)
        } else if self.cancelled == self.total && self.total > 0 {
            badge_t(t, &DownloadState::Cancelled)
        } else {
            badge_t(t, &DownloadState::Completed)
        }
    }

    #[cfg(test)]
    pub(crate) fn badge(&self) -> Badge {
        self.badge_t(Translator(Locale::En))
    }

    pub(crate) fn is_active(&self) -> bool {
        self.downloading > 0 || self.queued > 0 || self.organizing > 0
    }

    pub(crate) fn progress_bar_class(&self) -> &'static str {
        if self.needing_match > 0 {
            "bg-beet-gold"
        } else if self.failed > 0 {
            "bg-beet-crimson-solid"
        } else if self.downloading > 0 || self.in_library == self.total {
            "bg-beet-leaf-solid"
        } else if self.organizing > 0 {
            "bg-beet-accent-solid"
        } else {
            "bg-beet-leaf-solid/60"
        }
    }
}

fn queue_status_text_t(t: Translator, file: &DownloadProgress) -> Option<String> {
    if file.state != DownloadState::Queued {
        return None;
    }
    if file.queued_at_source {
        match file.queue_position {
            Some(pos) if pos > 0 => Some(t.downloads_queued_pos_source(pos)),
            _ => Some(t.downloads_queued_at_source().to_string()),
        }
    } else {
        file.queue_position
            .filter(|&pos| pos > 0)
            .map(|pos| t.downloads_queued_pos(pos))
    }
}

#[component]
fn DiscardControl(
    item: String,
    mut busy: Signal<bool>,
    mut confirming: Signal<bool>,
    mut picker_notice: Signal<Option<String>>,
    on_discard: DiscardHandler,
) -> Element {
    let t = use_i18n();
    rsx! {
        div { class: "flex items-center gap-2 ml-auto",
            if confirming() {
                RowAction {
                    busy: busy(),
                    variant: RowActionVariant::Danger,
                    onclick: move |_| {
                        if busy() {
                            return;
                        }
                        busy.set(true);
                        confirming.set(false);
                        picker_notice.set(None);
                        let item = item.clone();
                        spawn(async move {
                            if let Err(failure) = on_discard.call((item, false)).await {
                                busy.set(false);
                                if let Failure::InPicker(message) = failure {
                                    picker_notice.set(Some(message));
                                }
                            }
                        });
                    },
                    "{t.downloads_confirm_delete()}"
                }
                RowAction {
                    busy: busy(),
                    variant: RowActionVariant::Secondary,
                    onclick: move |_| confirming.set(false),
                    "{t.modal_cancel()}"
                }
            } else {
                RowAction {
                    busy: busy(),
                    variant: RowActionVariant::Danger,
                    onclick: move |_| confirming.set(true),
                    "{t.downloads_discard()}"
                }
            }
        }
    }
}

#[component]
fn TechnicalDetailsSection(
    backend_name: Option<String>,
    source: String,
    remote_path: String,
    kept_path: Option<String>,
    import_output: Option<String>,
    job_id: Option<String>,
    failed: bool,
) -> Element {
    let t = use_i18n();
    let has_content = backend_name.is_some()
        || !source.is_empty()
        || !remote_path.is_empty()
        || kept_path.is_some()
        || import_output.is_some()
        || job_id.is_some();

    if !has_content {
        return rsx! {};
    }

    rsx! {
        details { class: "group/tech pt-0.5 text-[12px]",
            summary { class: "list-none [&::-webkit-details-marker]:hidden inline-flex items-center gap-1.5 min-h-[32px] py-1 text-[12px] font-medium text-beet-text-tertiary hover:text-beet-text-secondary transition-colors cursor-pointer select-none rounded-[6px]",
                Chevron { class: "transition-transform duration-150 -rotate-90 group-open/tech:rotate-0 text-beet-text-tertiary" }
                span { "{t.downloads_tech_details()}" }
            }
            div { class: "mt-2 rounded-[10px] bg-beet-sunken/70 border border-beet-border-subtle p-3 space-y-2 text-[11px] text-beet-text-tertiary",
                if let Some(name) = backend_name {
                    div { class: "flex flex-wrap items-center gap-1.5",
                        span { class: "text-beet-text-tertiary", "{t.downloads_label_service()}" }
                        span { class: "text-beet-text-secondary", "{name}" }
                    }
                }
                if !source.is_empty() {
                    div { class: "flex flex-wrap items-center gap-1.5 break-all",
                        span { class: "text-beet-text-tertiary", "{t.downloads_label_source()}" }
                        span { class: "tabular-nums-mono text-beet-text-secondary", "{source}" }
                    }
                }
                if !remote_path.is_empty() {
                    div { class: "tabular-nums-mono break-all text-[11px]",
                        span { class: "text-beet-text-tertiary", "{t.downloads_label_file()}" }
                        "{remote_path}"
                    }
                }
                if let Some(kept) = kept_path {
                    div { class: "tabular-nums-mono break-all text-[11px]",
                        "{t.downloads_kept_in(&kept)}"
                    }
                }
                if let Some(tail) = import_output {
                    div { class: "pt-1 space-y-1",
                        div { class: "text-[11px] font-medium text-beet-text-secondary",
                            "{t.downloads_importer_output()}"
                        }
                        pre { class: "p-2.5 rounded-[8px] bg-beet-sunken border border-beet-border-subtle max-h-48 overflow-y-auto studio-scrollbar text-[10px] tabular-nums-mono text-beet-text-secondary whitespace-pre-wrap break-all",
                            "{tail}"
                        }
                    }
                }
                if let Some(jid) = job_id {
                    JobDiagnosticsPanel {
                        key: "{jid}",
                        job_id: jid,
                        failed,
                    }
                }
            }
        }
    }
}

#[component]
pub fn DownloadAlbumCard(
    batch_id: String,
    label: String,
    rows: Vec<DownloadProgress>,
    on_cancel: CancelHandler,
    on_import: ImportHandler,
    on_load_choices: ChoicesLoader,
    #[props(default)] on_discard: Option<DiscardHandler>,
) -> Element {
    let t = use_i18n();
    let mut expanded = use_signal(|| false);
    let mut busy = use_signal(|| false);
    let mut picker_notice = use_signal(|| None::<String>);
    let mut cancel_refusal = use_signal(|| None::<String>);
    let mut confirm_row_discard = use_signal(|| false);

    let summary = AlbumBatchSummary::from_rows(&rows);
    let Badge {
        title: status_text,
        data_state,
        border: border_class,
        class: badge_class,
        text: badge_text,
    } = summary.badge_t(t);

    // Representative row for shared album import actions (prefer ImportSkipped, then Failed)
    let shared_retry_row = rows
        .iter()
        .find(|r| r.state == DownloadState::ImportSkipped && shows_retry(r))
        .or_else(|| rows.iter().find(|r| shows_retry(r)))
        .cloned();

    // Key retry/discard state resets on the representative retry row so unrelated
    // sibling track transitions do not dismiss a Discard confirmation mid-click.
    let retry_fingerprint = shared_retry_row
        .as_ref()
        .map(|r| (r.item.clone(), r.state.clone()));
    use_effect(use_reactive(&retry_fingerprint, move |_| {
        busy.set(false);
        picker_notice.set(None);
        confirm_row_discard.set(false);
    }));
    let cancel_fingerprint: Vec<(String, DownloadState)> = rows
        .iter()
        .map(|r| (r.item.clone(), r.state.clone()))
        .collect();
    use_effect(use_reactive(&cancel_fingerprint, move |_| {
        cancel_refusal.set(None);
    }));

    let shared_item = shared_retry_row.as_ref().map(|r| r.item.clone());
    let import = use_callback(move |choice: ImportChoice| {
        if busy() {
            return;
        }
        let Some(item) = shared_item.clone() else {
            return;
        };
        busy.set(true);
        picker_notice.set(None);
        spawn(async move {
            if let Err(failure) = on_import.call((item, choice)).await {
                busy.set(false);
                if let Failure::InPicker(message) = failure {
                    picker_notice.set(Some(message));
                }
            }
        });
    });

    // Shared album-level note (first skip/failure/notable import note)
    let shared_note = shared_retry_row
        .as_ref()
        .and_then(|r| reason(r))
        .or_else(|| rows.iter().find_map(reason));
    let refusal = cancel_refusal();
    let active_note = shared_note
        .map(|(cls, txt)| (cls, txt.to_string()))
        .or_else(|| refusal.map(|r| ("text-beet-crimson-text", r)));

    let cancellable_rows: Vec<DownloadProgress> = rows
        .iter()
        .filter(|r| matches!(r.state, DownloadState::Queued | DownloadState::InProgress))
        .cloned()
        .collect();
    let has_cancellable = !cancellable_rows.is_empty();

    let lossy_meta = rows
        .iter()
        .filter_map(|r| r.backend.as_deref().and_then(shared::backends::meta))
        .find(|m| m.delivery == shared::backends::Delivery::LossyOnly);
    let rep_row = shared_retry_row.as_ref().or_else(|| rows.first());
    let rep_backend_name = rep_row
        .and_then(|r| r.backend.as_deref().and_then(shared::backends::meta))
        .map(|m| m.name.to_string());
    let rep_source = rep_row.map(|r| r.source.clone()).unwrap_or_default();
    let rep_kept = rep_row
        .filter(|r| r.retryable)
        .and_then(|r| r.local_path.clone());
    let rep_output = rep_row.and_then(|r| r.import_output.clone());
    let rep_job_id = rows.iter().find_map(|r| r.job_id.clone());
    let has_attention = summary.needing_match > 0 || summary.failed > 0;
    let progress_fill = summary.progress_bar_class();
    let is_expanded = expanded();
    let is_active = summary.is_active();
    let total = summary.total;
    let pct = summary.aggregate_percent;
    let summary_text = summary.summary_text_t(t);

    let all_navidrome_listed = total > 0
        && summary.in_library == total
        && rows.iter().all(|r| r.index == Some(IndexState::Listed));
    let any_navidrome_waiting = summary.in_library > 0
        && rows.iter().any(|r| r.index == Some(IndexState::Waiting));

    rsx! {
        div {
            "data-testid": "download-album-card",
            "data-batch-id": "{batch_id}",
            "data-state": "{data_state}",
            class: "bg-beet-surface border {border_class} rounded-[12px] p-4 transition-colors hover:border-beet-border-default overflow-hidden",

            div { class: "space-y-2.5",
                // Album header
                div { class: "flex justify-between items-start gap-3",
                    div { class: "flex items-start gap-2.5 min-w-0 flex-1",
                        div { class: "w-9 h-9 rounded-[8px] bg-beet-surface-high border border-beet-border-subtle flex items-center justify-center text-beet-accent-text shrink-0",
                            IconDisc3 { size: 17 }
                        }
                        div { class: "min-w-0 flex-1",
                            div {
                                class: "text-[14px] font-semibold text-beet-text-primary truncate leading-snug",
                                title: "{label}",
                                "{label}"
                            }
                            div { class: "text-[12px] text-beet-text-secondary mt-0.5 leading-snug",
                                "{summary_text}"
                            }
                        }
                    }
                    div { class: "flex items-center gap-2 shrink-0",
                        if let Some(meta) = lossy_meta {
                            LossyChip { meta }
                        }
                        span {
                            class: "text-[11px] font-semibold {badge_class} px-2.5 py-0.5 rounded-full cursor-help",
                            "data-state": "{data_state}",
                            title: "{status_text}",
                            "{badge_text}"
                        }
                        if has_cancellable {
                            {
                                let to_cancel = cancellable_rows.clone();
                                rsx! {
                                    button {
                                        r#type: "button",
                                        class: "w-9 h-9 rounded-full inline-flex items-center justify-center bg-beet-surface-high/70 border border-beet-border-subtle text-beet-text-secondary hover:bg-beet-crimson-surface hover:border-beet-crimson-text/30 hover:text-beet-crimson-text transition-colors cursor-pointer shrink-0",
                                        title: "{t.downloads_cancel_album()}",
                                        aria_label: "{t.downloads_cancel_album()}",
                                        onclick: move |evt: Event<MouseData>| {
                                            evt.stop_propagation();
                                            let items = to_cancel.clone();
                                            spawn(async move {
                                                for row in items {
                                                    if let Err(err) = on_cancel.call(row).await {
                                                        cancel_refusal.set(Some(err));
                                                    }
                                                }
                                            });
                                        },
                                        IconX { size: 15 }
                                    }
                                }
                            }
                        }
                    }
                }

                // Aggregate progress bar (active batches only) or clean terminal metadata
                if is_active {
                    div { class: "space-y-1.5",
                        div { class: "flex items-center justify-between gap-2 tabular-nums-mono text-[11px] text-beet-text-tertiary",
                            span {
                                if summary.downloading > 0 && summary.active_speed > 0.0 {
                                    "{format_bytes(t.0, summary.active_speed as u64)}/s · {t.player_track_count(total as u64)}"
                                } else if summary.total_bytes > 0 {
                                    "{format_bytes(t.0, summary.total_bytes)} · {t.player_track_count(total as u64)}"
                                } else {
                                    "{t.player_track_count(total as u64)}"
                                }
                            }
                            span { "{pct}%" }
                        }
                        div { class: "h-1.5 w-full bg-beet-surface-high rounded-full overflow-hidden",
                            div {
                                class: "h-full {progress_fill} rounded-full transition-all duration-300",
                                style: "width: {pct}%",
                            }
                        }
                    }
                } else if summary.total_bytes > 0 {
                    div { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary",
                        "{format_bytes(t.0, summary.total_bytes)} · {t.player_track_count(total as u64)}"
                    }
                }

                if let Some(ahead) = summary.waiting_ahead {
                    div { class: "text-[12px] text-beet-accent-text tabular-nums-mono",
                        "{waiting_text_t(t, ahead)}"
                    }
                }

                if summary.organizing > 0 && summary.waiting_ahead.is_none() {
                    div { class: "flex items-center gap-2 text-[12px] text-beet-accent-text",
                        IconLoader { size: 13 }
                        span { "{t.downloads_organizing_album()}" }
                    }
                }

                if let Some((note_class, msg)) = active_note {
                    div { class: "text-[13px] {note_class} break-words leading-snug", "{msg}" }
                }

                if all_navidrome_listed {
                    div { class: "text-[11px] text-beet-leaf-text tabular-nums-mono", "{t.downloads_in_library_lower()}" }
                } else if any_navidrome_waiting {
                    div { class: "text-[11px] text-beet-text-secondary tabular-nums-mono", "{t.downloads_adding_to_library()}" }
                }

                // Single shared Match Picker & recovery actions for the album batch
                if let Some(ref retry_row) = shared_retry_row {
                    {
                        let album_item_for_discard = retry_row.item.clone();
                        let picker_batch_label = retry_row
                            .batch_label
                            .clone()
                            .or_else(|| Some(label.clone()));
                        rsx! {
                            div { class: "space-y-2",
                                for retry_item in std::iter::once(retry_row.item.clone()) {
                                    MatchPicker {
                                        key: "{retry_item}",
                                        item: retry_item,
                                        busy: busy(),
                                        on_load: on_load_choices,
                                        on_choose: import,
                                        notice: picker_notice,
                                        batch_label: picker_batch_label.clone(),
                                        on_discard: None,
                                    }
                                }
                                div { class: "flex flex-wrap items-center gap-2",
                                    RowAction { busy: busy(), onclick: move |_| import.call(ImportChoice::Auto), "{t.downloads_retry_import()}" }
                                    RowAction { busy: busy(), onclick: move |_| import.call(ImportChoice::AsIs), "{t.downloads_import_as_is()}" }
                                    if let Some(handler) = on_discard {
                                        DiscardControl {
                                            item: album_item_for_discard,
                                            busy,
                                            confirming: confirm_row_discard,
                                            picker_notice,
                                            on_discard: handler,
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                TechnicalDetailsSection {
                    backend_name: rep_backend_name,
                    source: rep_source,
                    remote_path: String::new(),
                    kept_path: rep_kept,
                    import_output: rep_output,
                    job_id: rep_job_id,
                    failed: has_attention,
                }
            }

            // Expand / collapse track list footer strip
            div { class: "-mx-4 -mb-4 mt-3 border-t border-beet-border-subtle/70",
                button {
                    r#type: "button",
                    "data-testid": "album-tracks-toggle",
                    aria_expanded: "{is_expanded}",
                    class: "w-full h-10 px-4 hover:bg-beet-surface-high/40 text-[13px] font-medium text-beet-text-secondary hover:text-beet-text-primary flex items-center justify-between gap-2 transition-colors cursor-pointer",
                    onclick: move |_| expanded.toggle(),
                    span {
                        if is_expanded {
                            "{t.downloads_hide_n_tracks(total as u64)}"
                        } else {
                            "{t.downloads_show_n_tracks(total as u64)}"
                        }
                    }
                    if is_expanded {
                        IconChevronUp { size: 15 }
                    } else {
                        IconChevronDown { size: 15 }
                    }
                }

                if is_expanded {
                    div { class: "px-4 pb-2 bg-beet-surface-low/35",
                        for file in rows.iter() {
                            DownloadItem {
                                key: "{file.item}",
                                file: file.clone(),
                                on_cancel,
                                on_import,
                                on_load_choices,
                                on_discard,
                                suppress_shared_import_actions: shared_retry_row.is_some(),
                                nested: true,
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub fn DownloadItem(
    file: DownloadProgress,
    on_cancel: CancelHandler,
    on_import: ImportHandler,
    on_load_choices: ChoicesLoader,
    #[props(default)] on_discard: Option<DiscardHandler>,
    #[props(default)] suppress_shared_import_actions: bool,
    #[props(default)] nested: bool,
) -> Element {
    let t = use_i18n();
    // Set while an import request is in flight, and kept after an accepted one
    // until the row changes state, so a second click cannot race the first.
    let mut busy = use_signal(|| false);
    // Why the picker's last load or pick failed, shown in the picker.
    let mut picker_notice = use_signal(|| None::<String>);
    // Why the last cancel was refused, on the note line.
    let mut cancel_refusal = use_signal(|| None::<String>);
    // Inline confirmation for the row-level Discard button.
    let mut confirm_row_discard = use_signal(|| false);
    use_effect(use_reactive(&file.state, move |_| {
        busy.set(false);
        picker_notice.set(None);
        cancel_refusal.set(None);
        confirm_row_discard.set(false);
    }));
    let item = file.item.clone();
    let import = use_callback(move |choice: ImportChoice| {
        if busy() {
            return;
        }
        busy.set(true);
        picker_notice.set(None);
        let item = item.clone();
        spawn(async move {
            if let Err(failure) = on_import.call((item, choice)).await {
                busy.set(false);
                if let Failure::InPicker(message) = failure {
                    picker_notice.set(Some(message));
                }
            }
        });
    });
    let row_item_for_discard = file.item.clone();

    let state = &file.state;
    let refusal = cancel_refusal();
    let note = note(&file, refusal.as_deref());
    let is_cancellable = matches!(state, DownloadState::Queued | DownloadState::InProgress);
    let backend_meta = file.backend.as_deref().and_then(shared::backends::meta);
    let Badge {
        title: status_text,
        data_state,
        border: border_class,
        class: badge_class,
        text: badge_text,
    } = row_badge_t(t, &file);

    let percent = file.percent.round().clamp(0.0, 100.0) as i32;
    let show_active_progress = matches!(
        state,
        DownloadState::InProgress
            | DownloadState::Importing
            | DownloadState::Completed
            | DownloadState::ImportQueued(_)
    );
    let queue_status = queue_status_text_t(t, &file);

    // Clean up filename for display (extract file name and optional parent folder)
    let filename_str = file.item.replace('\\', "/");
    let path = std::path::Path::new(&filename_str);
    let normal_parts: Vec<String> = path
        .components()
        .filter_map(|c| match c {
            std::path::Component::Normal(os) => Some(os.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();

    let display_name = normal_parts
        .last()
        .cloned()
        .unwrap_or_else(|| t.modal_unknown().to_string());
    let parent_folder = if !nested && normal_parts.len() >= 2 {
        Some(normal_parts[normal_parts.len() - 2].clone())
    } else {
        None
    };

    let show_import_actions = shows_retry(&file) && !suppress_shared_import_actions;
    let kept_path = (file.retryable).then(|| file.local_path.clone()).flatten();
    let import_output = note.as_ref().and_then(|_| file.import_output.clone());
    let show_technical_details = kept_path.is_some()
        || import_output.is_some()
        || backend_meta.is_some()
        || file.job_id.is_some();

    let root_class = if nested {
        "group py-2.5 border-t border-beet-border-subtle/60 space-y-1.5".to_string()
    } else {
        format!(
            "bg-beet-surface border {border_class} rounded-[12px] p-4 transition-colors group hover:border-beet-border-default space-y-2.5"
        )
    };

    rsx! {
      div {
        "data-state": "{data_state}",
        class: "{root_class}",
        div { class: "flex justify-between items-start gap-2.5",
          div { class: "min-w-0 flex-1",
            div {
              class: if nested {
                  "text-[13px] font-medium text-beet-text-primary truncate leading-snug"
              } else {
                  "text-[14px] font-medium text-beet-text-primary truncate leading-snug"
              },
              title: "{file.item}",
              "{display_name}"
            }
            if let Some(folder) = parent_folder {
              div { class: "text-[12px] text-beet-text-tertiary truncate mt-0.5",
                "{folder}"
              }
            }
          }
          div { class: "flex items-center gap-2 shrink-0",
            if let Some(meta) = backend_meta {
              LossyChip { meta }
            }
            span {
              class: "text-[11px] font-semibold {badge_class} px-2.5 py-0.5 rounded-full cursor-help",
              "data-state": "{data_state}",
              title: "{status_text}",
              "{badge_text}"
            }
            if is_cancellable {
              { let file_clone = file.clone();
              rsx! {
                button {
                  r#type: "button",
                  class: "w-9 h-9 rounded-full inline-flex items-center justify-center bg-beet-surface-high/70 border border-beet-border-subtle text-beet-text-secondary hover:bg-beet-crimson-surface hover:border-beet-crimson-text/30 hover:text-beet-crimson-text transition-colors cursor-pointer shrink-0",
                  title: "{t.downloads_cancel_download()}",
                  aria_label: "{t.downloads_cancel_download()}",
                  onclick: move |evt: Event<MouseData>| {
                      evt.stop_propagation();
                      let file = file_clone.clone();
                      spawn(async move {
                          cancel_refusal.set(on_cancel.call(file).await.err());
                      });
                  },
                  IconX { size: 15 }
                }
              }}
            }
          }
        }

        // Progress readout + bar ONLY for active transferring / organizing states
        if show_active_progress {
          {
            let fill_class = match state {
                DownloadState::Importing | DownloadState::ImportQueued(_) => "bg-beet-accent-solid",
                _ => "bg-beet-leaf-solid",
            };
            rsx! {
              div { class: "space-y-1.5",
                div { class: "flex items-center justify-between gap-2 tabular-nums-mono text-[11px] text-beet-text-tertiary",
                  span { class: "shrink-0",
                    if matches!(state, DownloadState::InProgress) && file.speed > 0.0 {
                      "{format_bytes(t.0, file.speed as u64)}/s"
                    } else if file.size > 0 {
                      "{format_bytes(t.0, file.size)}"
                    }
                  }
                  span { class: "shrink-0", "{percent}%" }
                }
                div { class: "h-1.5 w-full bg-beet-surface-high rounded-full overflow-hidden",
                  div {
                    class: "h-full {fill_class} rounded-full transition-all duration-300",
                    style: "width: {percent}%",
                  }
                }
              }
            }
          }
        } else if matches!(state, DownloadState::Queued) {
          if file.size > 0 || queue_status.is_some() {
            div { class: "flex flex-wrap items-center gap-x-2 gap-y-0.5 tabular-nums-mono text-[11px] text-beet-text-tertiary",
              if file.size > 0 {
                span { "{format_bytes(t.0, file.size)}" }
              }
              if let Some(status) = queue_status {
                if file.size > 0 {
                  span { "·" }
                }
                span { class: "text-beet-text-secondary", "{status}" }
              }
            }
          }
        } else if file.size > 0 {
          div { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary",
            "{format_bytes(t.0, file.size)}"
          }
        }

        if let DownloadState::ImportQueued(n) = state {
          div { class: "text-[12px] text-beet-accent-text tabular-nums-mono", "{waiting_text_t(t, *n)}" }
        }
        if matches!(state, DownloadState::Importing) {
          div { class: "flex items-center gap-2 text-[12px] text-beet-accent-text",
            IconLoader { size: 13 }
            span { "{t.downloads_organizing_track()}" }
          }
        }
        // The only element holding the reason: e2e matches it by text.
        if let Some((note_class, note)) = note {
          div { class: "text-[13px] {note_class} break-words leading-snug", "{note}" }
        }
        if let Some((index_class, index)) = index_line_t(t, &file) {
          div { class: "text-[11px] {index_class} tabular-nums-mono break-words", "{index}" }
        }
        if show_import_actions {
          div { class: "space-y-2",
            MatchPicker {
              item: file.item.clone(),
              busy: busy(),
              on_load: on_load_choices,
              on_choose: import,
              notice: picker_notice,
              batch_label: file.batch_label.clone(),
              on_discard: None,
            }
            div { class: "flex flex-wrap items-center gap-2",
              RowAction { busy: busy(), onclick: move |_| import.call(ImportChoice::Auto), "{t.downloads_retry_import()}" }
              RowAction { busy: busy(), onclick: move |_| import.call(ImportChoice::AsIs), "{t.downloads_import_as_is()}" }
              if let Some(handler) = on_discard {
                DiscardControl {
                  item: row_item_for_discard,
                  busy,
                  confirming: confirm_row_discard,
                  picker_notice,
                  on_discard: handler,
                }
              }
            }
          }
        }
        if show_technical_details {
          TechnicalDetailsSection {
            backend_name: backend_meta.map(|m| m.name.to_string()),
            source: file.source.clone(),
            remote_path: file.item.clone(),
            kept_path,
            import_output,
            job_id: file.job_id.clone(),
            failed: matches!(state, DownloadState::Failed(_))
                || (matches!(state, DownloadState::ImportSkipped) && !is_already_in_library(&file)),
          }
        }
      }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use shared::download::MatchChoices;

    fn row(state: DownloadState, kept: Option<&str>) -> DownloadProgress {
        DownloadProgress {
            retryable: kept.is_some(),
            ..DownloadProgress::queued("1".into(), "peer".into(), "a\\b\\01.flac".into(), 10)
                .with_state(state)
                .with_import_details(kept.map(str::to_string), None)
        }
    }

    #[test]
    fn plain_language_badges_cover_every_state() {
        assert_eq!(badge(&DownloadState::Queued).text, "Queued");
        assert_eq!(badge(&DownloadState::InProgress).text, "Downloading");
        assert_eq!(badge(&DownloadState::Completed).text, "Downloaded");
        let wait = badge(&DownloadState::ImportQueued(2));
        assert_eq!(wait.text, "Waiting");
        assert_eq!(wait.title, "Waiting for library (2 ahead)");
        assert_eq!(badge(&DownloadState::Importing).text, "Organizing");
        assert_eq!(badge(&DownloadState::Imported).text, "In Library");
        assert_eq!(badge(&DownloadState::ImportSkipped).text, "Needs Match");
        assert_eq!(badge(&DownloadState::Failed("x".into())).text, "Failed");
        assert_eq!(badge(&DownloadState::Cancelled).text, "Cancelled");
    }

    #[test]
    fn reason_covers_failures_and_notable_imports() {
        let with_error = |state, error: Option<&str>| DownloadProgress {
            error: error.map(str::to_string),
            ..row(state, None)
        };
        let untagged = with_error(DownloadState::Imported, Some("Imported as-is (untagged)"));
        assert_eq!(
            reason(&untagged),
            Some(("text-beet-gold", "Imported as-is (untagged)"))
        );
        assert_eq!(reason(&with_error(DownloadState::Imported, None)), None);
        let skipped = with_error(DownloadState::ImportSkipped, Some("No close match"));
        assert_eq!(
            reason(&skipped),
            Some(("text-beet-gold", "No close match"))
        );
        let failed = with_error(
            DownloadState::Failed("x".into()),
            Some("Importer exited with code 1"),
        );
        assert_eq!(
            reason(&failed),
            Some(("text-beet-crimson-text", "Importer exited with code 1"))
        );
        assert_eq!(
            reason(&with_error(DownloadState::InProgress, Some("stale"))),
            None
        );
    }

    #[test]
    fn a_refused_cancel_shows_on_the_note_line() {
        let running = row(DownloadState::InProgress, None);
        assert_eq!(
            note(&running, Some("Download not found")),
            Some(("text-beet-crimson-text", "Download not found"))
        );
        assert_eq!(note(&running, None), None);
        let failed = DownloadProgress {
            error: Some("Importer exited with code 1".into()),
            ..row(DownloadState::Failed("x".into()), None)
        };
        assert_eq!(
            note(&failed, Some("Download not found")),
            Some(("text-beet-crimson-text", "Importer exited with code 1"))
        );
    }

    #[test]
    fn retry_shows_only_for_kept_import_failures() {
        assert!(shows_retry(&row(
            DownloadState::ImportSkipped,
            Some("/dl/X")
        )));
        assert!(shows_retry(&row(
            DownloadState::Failed("Importer exited with code 1".into()),
            Some("/dl/X")
        )));
        assert!(!shows_retry(&row(DownloadState::Failed("x".into()), None)));
        assert!(!shows_retry(&row(DownloadState::Imported, Some("/dl/X"))));
        let nothing_kept = DownloadProgress {
            retryable: false,
            ..row(DownloadState::ImportSkipped, Some("/dl/X"))
        };
        assert!(!shows_retry(&nothing_kept));
    }

    fn render(file: DownloadProgress) -> String {
        let mut dom = VirtualDom::new_with_props(
            |file: DownloadProgress| {
                let on_cancel: CancelHandler = Callback::new(|_: DownloadProgress| {
                    Box::pin(async { Ok(()) }) as Pin<Box<dyn Future<Output = Result<(), String>>>>
                });
                let on_import: ImportHandler = Callback::new(|_: (String, ImportChoice)| {
                    Box::pin(async { Ok(()) }) as Pin<Box<dyn Future<Output = Result<(), Failure>>>>
                });
                let on_load_choices: ChoicesLoader = Callback::new(|_: String| {
                    Box::pin(async { Err(Failure::OnRow) })
                        as Pin<Box<dyn Future<Output = Result<MatchChoices, Failure>>>>
                });
                rsx! { DownloadItem { file, on_cancel, on_import, on_load_choices } }
            },
            file,
        );
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    #[test]
    fn an_imported_row_says_whether_navidrome_lists_it() {
        let failure = shared::failure::Failure::new(
            shared::failure::FailureCode::IndexNotFoundAfterScan,
            shared::failure::Stage::Index,
            shared::failure::RetryAdvice::NotRetryable,
            "Navidrome scanned the library after this import and does not list the file",
        );
        for (index, text) in [
            (IndexState::Waiting, "Adding to library"),
            (IndexState::Listed, "In library"),
            (
                IndexState::Failed(failure.clone()),
                failure.message.as_str(),
            ),
        ] {
            let html = render(DownloadProgress {
                index: Some(index),
                ..row(DownloadState::Imported, None)
            });
            assert!(html.contains(text), "{html}");
        }
        let html = render(row(DownloadState::Imported, None));
        assert!(!html.contains("Navidrome"), "{html}");
    }

    #[test]
    fn a_row_of_slskd_carries_no_lossy_chip() {
        let html = render(row(DownloadState::InProgress, None).with_backend("slskd"));
        assert!(!html.contains("LOSSY"), "{html}");
    }

    #[test]
    fn a_ytdlp_row_shows_lossy_youtube_music_through_its_import() {
        for state in [DownloadState::InProgress, DownloadState::Imported] {
            let html = render(row(state, None).with_backend("ytdlp"));
            assert!(html.contains("LOSSY · YOUTUBE MUSIC"), "{html}");
        }
    }

    #[test]
    fn a_kept_row_offers_every_import_action_and_tucks_paths_in_technical_details() {
        for state in [
            DownloadState::ImportSkipped,
            DownloadState::Failed("Importer exited with code 1".into()),
        ] {
            let html = render(row(state.clone(), Some("/downloads/Album [12345678]")));
            assert!(html.contains("Retry import"), "{html}");
            assert!(html.contains("Import as-is"), "{html}");
            assert!(html.contains("Show matches"), "{html}");
            assert!(html.contains("Technical details"), "{html}");
            assert!(html.contains("<details"), "{html}");

            let gone = DownloadProgress {
                retryable: false,
                ..row(state, Some("/downloads/Album [12345678]"))
            };
            let html = render(gone);
            assert!(!html.contains("Import as-is"), "{html}");
            assert!(!html.contains("Show matches"), "{html}");
        }
    }

    #[test]
    fn diagnostics_toggle_appears_only_when_job_id_is_present() {
        let without_job = row(DownloadState::Failed("peer offline".into()), None);
        let html = render(without_job);
        assert!(!html.contains("Why?"), "{html}");
        assert!(!html.contains("Details"), "{html}");

        let failed_with_job = DownloadProgress {
            job_id: Some("job-123".into()),
            ..row(DownloadState::Failed("peer offline".into()), None)
        };
        let html = render(failed_with_job);
        assert!(html.contains("Why?"), "{html}");

        let active_with_job = DownloadProgress {
            job_id: Some("job-456".into()),
            ..row(DownloadState::InProgress, None)
        };
        let html = render(active_with_job);
        assert!(html.contains("Details"), "{html}");
    }

    #[test]
    fn album_batch_summary_aggregates_progress_and_statuses() {
        let mut r1 = row(DownloadState::Imported, None);
        r1.item = "Artist/Album/01.flac".into();
        let mut r2 = row(DownloadState::InProgress, None);
        r2.item = "Artist/Album/02.flac".into();
        r2.percent = 50.0;
        let mut r3 = row(DownloadState::ImportSkipped, Some("/downloads/Album"));
        r3.item = "Artist/Album/03.flac".into();
        let summary = AlbumBatchSummary::from_rows(&[r1, r2, r3]);
        assert_eq!(summary.total, 3);
        assert_eq!(summary.in_library, 1);
        assert_eq!(summary.downloading, 1);
        assert_eq!(summary.needing_match, 1);
        assert_eq!(summary.aggregate_percent, 83);
        assert_eq!(summary.badge().text, "Needs Match");
        assert_eq!(
            summary.summary_text(),
            "1/3 tracks in library · 1 downloading · 1 needing match"
        );
    }

    #[test]
    fn album_card_renders_collapsed_with_one_shared_picker() {
        let mut r1 = row(DownloadState::ImportSkipped, Some("/downloads/Album"));
        r1.item = "Artist/Album/01 - One.flac".into();
        r1.error = Some("No close match (3 candidates)".into());
        let mut r2 = row(DownloadState::ImportSkipped, Some("/downloads/Album"));
        r2.item = "Artist/Album/02 - Two.flac".into();
        r2.error = Some("No close match (3 candidates)".into());

        let mut dom = VirtualDom::new_with_props(
            |rows: Vec<DownloadProgress>| {
                let on_cancel: CancelHandler = Callback::new(|_: DownloadProgress| {
                    Box::pin(async { Ok(()) }) as Pin<Box<dyn Future<Output = Result<(), String>>>>
                });
                let on_import: ImportHandler = Callback::new(|_: (String, ImportChoice)| {
                    Box::pin(async { Ok(()) }) as Pin<Box<dyn Future<Output = Result<(), Failure>>>>
                });
                let on_load_choices: ChoicesLoader = Callback::new(|_: String| {
                    Box::pin(async { Err(Failure::OnRow) })
                        as Pin<Box<dyn Future<Output = Result<MatchChoices, Failure>>>>
                });
                let on_discard: DiscardHandler = Callback::new(|_: (String, bool)| {
                    Box::pin(async { Ok(()) }) as Pin<Box<dyn Future<Output = Result<(), Failure>>>>
                });
                rsx! {
                    DownloadAlbumCard {
                        batch_id: "batch-1".to_string(),
                        label: "Daft Punk - Discovery".to_string(),
                        rows,
                        on_cancel,
                        on_import,
                        on_load_choices,
                        on_discard: Some(on_discard),
                    }
                }
            },
            vec![r1, r2],
        );
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("Daft Punk - Discovery"), "{html}");
        assert!(html.contains("2 needing match"), "{html}");
        assert!(html.contains("data-testid=\"album-tracks-toggle\""), "{html}");
        assert!(html.contains("Show 2 tracks"), "{html}");
        assert!(html.contains("Discard"), "{html}");
        assert_eq!(html.matches("Show matches").count(), 1, "{html}");
        assert!(!html.contains("01 - One.flac"), "{html}");
    }

    #[test]
    fn already_in_library_skip_renders_in_library_badge_not_needs_match() {
        let mut already = row(DownloadState::ImportSkipped, None);
        already.skip = Some(SkipKind::AlreadyInLibrary);
        already.error = Some("Already in library".into());

        let b = row_badge(&already);
        assert_eq!(b.data_state, "already-in-library");
        assert_eq!(b.text, "In Library");
        assert_eq!(b.title, "Already in Library");

        let html = render(already.clone());
        assert!(html.contains("data-state=\"already-in-library\""), "{html}");
        assert!(html.contains("In Library"), "{html}");
        assert!(!html.contains("Needs Match"), "{html}");

        let mut already2 = already.clone();
        already2.item = "a\\b\\02.flac".into();
        let summary = AlbumBatchSummary::from_rows(&[already, already2]);
        assert_eq!(summary.needing_match, 0);
        assert_eq!(summary.in_library, 2);
        assert_eq!(summary.already_in_library, 2);
        assert_eq!(summary.badge().data_state, "already-in-library");
        assert_eq!(summary.badge().text, "In Library");
    }

    #[test]
    fn progress_bar_and_percent_only_render_for_active_transfers() {
        let mut active = row(DownloadState::InProgress, None);
        active.percent = 42.6;
        let active_html = render(active);
        assert!(active_html.contains("43%"), "{active_html}");
        assert!(active_html.contains("width: 43%"), "{active_html}");

        let mut queued = row(DownloadState::Queued, None);
        queued.queued_at_source = true;
        queued.queue_position = Some(3);
        let queued_html = render(queued);
        assert!(queued_html.contains("Queued #3 at source"), "{queued_html}");
        assert!(!queued_html.contains('%'), "{queued_html}");

        for state in [
            DownloadState::Imported,
            DownloadState::ImportSkipped,
            DownloadState::Failed("peer offline".into()),
            DownloadState::Cancelled,
        ] {
            let mut terminal = row(state, None);
            terminal.percent = 100.0;
            let html = render(terminal);
            assert!(!html.contains("100%"), "{html}");
            assert!(!html.contains("width: 100%"), "{html}");
        }
    }
}
