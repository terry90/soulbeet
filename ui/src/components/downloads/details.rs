//! The technical side of a row, which the list itself leaves out.

use dioxus::prelude::*;
use shared::backends::BackendMeta;
use shared::download::{DownloadProgress, DownloadState, IndexState};
use shared::transfers::{song_status, SongStatus, TransferCard};
use soulbeet_i18n::format::format_bytes;
use soulbeet_i18n::{use_i18n, Translator};

use super::diagnostics::JobDiagnosticsSection;
use crate::{
    button_classes, friendly_failure_message, ButtonShape, ButtonSize, ButtonVariant, LossyChip,
    Modal,
};

/// What is known of a row. The dialog leaves out what is not.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RowDetails {
    pub title: String,
    pub results: Vec<String>,
    pub service: Option<String>,
    pub backend: Option<&'static BackendMeta>,
    pub source: Option<String>,
    pub size: Option<String>,
    pub speed: Option<String>,
    pub file: Option<String>,
    /// Every file of a source to choose from.
    pub files: Vec<SourceFile>,
    /// The page of the source on its service's site.
    pub page: Option<String>,
    pub kept_in: Option<String>,
    pub output: Option<String>,
    pub job_id: Option<String>,
}

/// A file as its source names it.
#[derive(Debug, Clone, PartialEq)]
pub struct SourceFile {
    pub name: String,
    /// Its length and size, as far as they are known.
    pub about: String,
}

/// How the row ended, in the words of the server where it gave any.
fn result(t: Translator, row: &DownloadProgress) -> Option<String> {
    let failure = match &row.index {
        Some(IndexState::Failed(failure)) => Some(failure),
        _ => row.failure.as_ref(),
    };
    if let Some(failure) = failure {
        return Some(friendly_failure_message(failure, t));
    }
    if row.error.is_some() && !row.in_flight() {
        return row.error.clone();
    }
    match song_status(row) {
        SongStatus::InLibrary => Some(t.downloads_state_in_library().to_string()),
        SongStatus::Cancelled => Some(t.downloads_state_cancelled().to_string()),
        _ => None,
    }
}

/// Every different result, under the names of its songs when an album has more than one.
fn results(t: Translator, card: &TransferCard) -> Vec<String> {
    let mut found: Vec<(String, Vec<String>)> = Vec::new();
    for row in &card.rows {
        let Some(result) = result(t, row) else {
            continue;
        };
        let song = card.song_title(row);
        match found.iter_mut().find(|(known, _)| *known == result) {
            Some((_, songs)) => songs.push(song),
            None => found.push((result, vec![song])),
        }
    }
    let one = found.len() == 1;
    (found.into_iter())
        .map(|(result, songs)| match one {
            true => result,
            false => format!("{}: {result}", songs.join(", ")),
        })
        .collect()
}

pub(super) fn transfer_details(t: Translator, card: &TransferCard) -> RowDetails {
    let main = card.kept().unwrap_or(&card.rows[0]);
    let mut sources: Vec<&str> = Vec::new();
    for source in card.rows.iter().map(|row| row.source.trim()) {
        if !source.is_empty() && !sources.contains(&source) {
            sources.push(source);
        }
    }
    let bytes = |bytes: u64| (bytes > 0).then(|| format_bytes(t.0, bytes));
    let speed: f64 = (card.rows.iter())
        .filter(|row| row.state == DownloadState::InProgress)
        .map(|row| row.speed)
        .sum();
    let backend = main.backend.as_deref().and_then(shared::backends::meta);
    RowDetails {
        title: card.title.clone(),
        results: results(t, card),
        service: backend.map(|backend| backend.name.to_string()),
        backend,
        source: (!sources.is_empty()).then(|| sources.join(", ")),
        size: bytes(card.rows.iter().map(|row| row.size).sum()),
        speed: bytes(speed as u64).map(|speed| format!("{speed}/s")),
        file: (!card.is_album).then(|| main.item.clone()),
        kept_in: card.kept().and_then(|row| row.local_path.clone()),
        output: main.import_output.clone(),
        job_id: (main.job_id.clone())
            .or_else(|| card.rows.iter().find_map(|row| row.job_id.clone())),
        ..RowDetails::default()
    }
}

#[component]
pub fn DetailsDialog(details: RowDetails, on_close: EventHandler) -> Element {
    let t = use_i18n();
    let single = |label: &'static str, value: Option<String>| (label, value.into_iter().collect());
    let lines: Vec<(&'static str, Vec<String>)> = vec![
        (t.downloads_label_result(), details.results.clone()),
        single(t.downloads_label_service(), details.service),
        single(t.downloads_label_source(), details.source),
        single(t.downloads_label_size(), details.size),
        single(t.downloads_label_speed(), details.speed),
        single(t.downloads_label_file(), details.file),
        single(t.downloads_label_kept_in(), details.kept_in),
    ];
    let lines = (lines.into_iter()).filter(|(_, values)| !values.is_empty());
    rsx! {
        Modal {
            on_close,
            header: rsx! {
                h2 { class: "text-base font-semibold text-beet-text-primary font-display leading-snug [overflow-wrap:anywhere]",
                    "{t.downloads_details_for(&details.title)}"
                }
            },
            footer: rsx! {
                div { class: "flex justify-end",
                    button {
                        r#type: "button",
                        class: format!(
                            "{} max-sm:w-full",
                            button_classes(ButtonVariant::Secondary, ButtonSize::Lg, ButtonShape::Pill),
                        ),
                        onclick: move |_| on_close.call(()),
                        "{t.modal_close()}"
                    }
                }
            },
            div { class: "space-y-5 text-[13px] leading-normal",
                dl { class: "grid grid-cols-[auto_minmax(0,1fr)] gap-x-4 gap-y-2.5",
                    for (label, values) in lines {
                        dt { key: "{label}", class: "text-beet-text-secondary", "{label}" }
                        dd { class: "space-y-1 font-medium text-beet-text-primary [overflow-wrap:anywhere]",
                            for value in values {
                                p { key: "{value}", "{value}" }
                            }
                            if label == t.downloads_label_service() {
                                if let Some(meta) = details.backend {
                                    LossyChip { meta }
                                }
                            }
                        }
                    }
                }
                if !details.files.is_empty() {
                    ul { class: "rounded-[10px] bg-beet-surface border border-beet-border-subtle divide-y divide-beet-border-subtle",
                        for (nth, file) in details.files.into_iter().enumerate() {
                            li { key: "{nth}", class: "flex flex-wrap justify-between gap-x-[12px] px-[14px] py-[10px]",
                                span { class: "max-w-full text-beet-text-primary [overflow-wrap:anywhere]", "{file.name}" }
                                span { class: "shrink-0 text-beet-text-secondary", "{file.about}" }
                            }
                        }
                    }
                }
                if let Some(page) = details.page {
                    a {
                        href: "{page}",
                        target: "_blank",
                        rel: "noopener noreferrer",
                        class: "-my-[12px] inline-flex items-center min-h-[44px] font-medium text-beet-accent-text hover:underline",
                        "{t.search_source_page()}"
                    }
                }
                if let Some(output) = details.output {
                    div { class: "space-y-1.5",
                        p { class: "text-beet-text-secondary", "{t.downloads_importer_output()}" }
                        pre { class: "p-3 rounded-[8px] bg-beet-sunken border border-beet-border-subtle max-h-48 overflow-y-auto studio-scrollbar text-[11px] tabular-nums-mono text-beet-text-secondary whitespace-pre-wrap [overflow-wrap:anywhere]",
                            tabindex: "0",
                            "{output}"
                        }
                    }
                }
                if let Some(job_id) = details.job_id {
                    JobDiagnosticsSection { key: "{job_id}", job_id, said: details.results }
                }
            }
        }
    }
}
