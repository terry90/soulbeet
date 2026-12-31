//! The technical side of a row, which the list itself leaves out.

use std::cell::RefCell;
use std::rc::Rc;

use chrono::{DateTime, Local, TimeZone};
use dioxus::prelude::*;
use shared::backends::BackendMeta;
use shared::freshness::Freshness;
use shared::transfers::{SongResult, TransferCard};
use soulbeet_i18n::format::{format_bytes, format_short_iso_date};
use soulbeet_i18n::{use_i18n, Translator};

use super::diagnostics::{DiagnosticsLoader, JobDiagnosticsSection};
use super::problem_text;
use crate::{
    button_classes, failure_code_message, ButtonShape, ButtonSize, ButtonVariant, LossyChip, Modal,
};

/// What is known of a row. The dialog leaves out what is not.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RowDetails {
    pub title: String,
    pub results: Vec<String>,
    /// When the library was last looked through for it.
    pub last_check: Option<String>,
    pub next_try: Option<String>,
    /// What only rows of this kind have, under the names of these facts.
    pub facts: Vec<(&'static str, String)>,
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

/// Every different result in plain words, then in those of the server, under the names of its songs
/// when an album has more than one.
fn results(t: Translator, card: &TransferCard) -> Vec<String> {
    let found = card.results(|result| match result {
        SongResult::Problem { problem, said } => (problem_text(t, problem), said.to_string()),
        // The words of every client, not those of the server.
        SongResult::NotListed(failure) => (failure_code_message(failure.code, t), String::new()),
        SongResult::WaitingForScan => (t.downloads_result_waiting_scan(), String::new()),
        SongResult::InLibrary => (t.downloads_state_in_library(), String::new()),
        SongResult::Imported => (t.downloads_state_imported(), String::new()),
        SongResult::Cancelled => (t.downloads_state_cancelled(), String::new()),
    });
    let one = found.len() == 1;
    (found.into_iter())
        .flat_map(|((plain, said), songs)| match one {
            true => [plain.to_string(), said],
            false => [format!("{}: {plain}", songs.join(", ")), said],
        })
        .filter(|line| !line.trim().is_empty())
        .collect()
}

/// When an import runs again by itself, as the clock of the listener says it. It is never more
/// than an hour away.
pub(crate) fn tries_again_text(t: Translator, at: i64) -> Option<String> {
    let at = DateTime::from_timestamp(at, 0)?.with_timezone(&Local);
    Some(t.downloads_tries_again(at.format("%H:%M")))
}

/// `at`, in seconds, as the clock and the calendar of `now` say it.
pub(crate) fn clock_time<Z: TimeZone>(t: Translator, at: i64, now: &DateTime<Z>) -> Option<String> {
    let at = DateTime::from_timestamp(at, 0)?.with_timezone(&now.timezone());
    let (day, time) = (at.date_naive(), at.time().format("%H:%M"));
    Some(match day == now.date_naive() {
        true => t.downloads_last_check_today(time),
        false => format!("{}, {time}", format_short_iso_date(t.0, &day.to_string())),
    })
}

pub(super) fn transfer_details(
    t: Translator,
    card: &TransferCard,
    freshness: Freshness,
) -> RowDetails {
    let known = card.details();
    let bytes = |bytes: u64| (bytes > 0).then(|| format_bytes(t.0, bytes));
    RowDetails {
        title: card.title.clone(),
        results: results(t, card),
        last_check: (known.last_check).and_then(|at| clock_time(t, at, &Local::now())),
        next_try: (known.tries_again_at).and_then(|at| clock_time(t, at, &Local::now())),
        service: known.service.map(|service| service.name.to_string()),
        backend: known.service,
        source: (!known.sources.is_empty()).then(|| known.sources.join(", ")),
        size: bytes(known.size_bytes),
        speed: bytes(known.speed_bps as u64)
            .filter(|_| freshness.allows_changes())
            .map(|speed| format!("{speed}/s")),
        file: known.file,
        kept_in: known.kept_in,
        output: known.output,
        job_id: known.job_id,
        ..RowDetails::default()
    }
}

/// The details of a row that may change or leave the list while they are read: they stay, as they
/// were last known, until they are closed.
#[component]
pub fn LiveDetails(
    details: Option<RowDetails>,
    on_close: EventHandler,
    #[props(default)] load_diagnostics: Option<DiagnosticsLoader>,
) -> Element {
    let last = use_hook(|| Rc::new(RefCell::new(None::<RowDetails>)));
    if details.is_some() {
        last.replace(details);
    }
    let known = last.borrow().clone();
    match known {
        Some(details) => rsx! { DetailsDialog { details, on_close, load_diagnostics } },
        None => rsx! {},
    }
}

#[component]
pub fn DetailsDialog(
    details: RowDetails,
    on_close: EventHandler,
    /// None asks the server of the page.
    #[props(default)]
    load_diagnostics: Option<DiagnosticsLoader>,
) -> Element {
    let t = use_i18n();
    let single = |label: &'static str, value: Option<String>| (label, value.into_iter().collect());
    let lines: Vec<(&'static str, Vec<String>)> = vec![
        (t.downloads_label_result(), details.results.clone()),
        single(t.downloads_label_last_check(), details.last_check),
        single(t.downloads_label_next_try(), details.next_try),
        single(t.downloads_label_service(), details.service),
        single(t.downloads_label_source(), details.source),
        single(t.downloads_label_size(), details.size),
        single(t.downloads_label_speed(), details.speed),
        single(t.downloads_label_file(), details.file),
        single(t.downloads_label_kept_in(), details.kept_in),
    ];
    let facts = (details.facts.into_iter()).map(|(label, value)| (label, vec![value]));
    let lines = (lines.into_iter().chain(facts)).filter(|(_, values)| !values.is_empty());
    rsx! {
        Modal {
            on_close,
            grows: true,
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
                            for (nth , value) in values.into_iter().enumerate() {
                                p { key: "{nth}", "{value}" }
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
                    JobDiagnosticsSection { key: "{job_id}", job_id, said: details.results, load: load_diagnostics }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::FixedOffset;
    use soulbeet_i18n::Locale;

    #[test]
    fn the_last_look_is_told_in_the_time_of_the_listener() {
        let now = DateTime::parse_from_rfc3339("2026-12-21T23:40:00+02:00").unwrap();
        let told = |locale, at: &str| {
            let at = DateTime::parse_from_rfc3339(at).unwrap().timestamp();
            clock_time::<FixedOffset>(Translator(locale), at, &now).unwrap()
        };
        assert_eq!(told(Locale::En, "2026-12-21T12:32:00Z"), "Today, 14:32");
        // The day before in the time of the server.
        assert_eq!(told(Locale::De, "2026-12-20T22:05:00Z"), "Heute, 00:05");
        let earlier = "2026-12-20T21:59:00Z";
        assert_eq!(told(Locale::En, earlier), "Dec 20, 2026, 23:59");
        assert_eq!(told(Locale::Fr, earlier), "20 déc. 2026, 23:59");
    }
}
