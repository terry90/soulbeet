use chrono::{Datelike, NaiveDateTime, TimeZone};
use dioxus::prelude::ServerFnError;
use shared::failure::is_from_a_proxy;
use shared::import_card::{
    last_folder, open_songs, ImportCard, ImportReason, ImportRefusal, OpenKind,
};
use shared::import_list::Solved;
use shared::library_import::{
    LibraryImportBatch, LibraryImportBatchStatus as Status, LibraryImportMode,
};
use shared::transfers::TransferRefusal;
use soulbeet_i18n::format::{format_number, format_short_month};
use soulbeet_i18n::{Locale, Translator};

use crate::components::error_display::http_status;
use crate::refusal_text;

/// Why a song of an import needs its listener.
pub fn import_reason_text(t: Translator, reason: ImportReason) -> &'static str {
    match reason {
        ImportReason::LookupDown => t.activity_reason_lookup_down(),
        ImportReason::NoMatch => t.activity_reason_no_match(),
        ImportReason::RestOfAlbum => t.activity_reason_rest_of_album(),
        ImportReason::MissingTags => t.activity_reason_missing_tags(),
        ImportReason::ReleaseUnfit => t.activity_reason_release_unfit(),
        ImportReason::FolderReadOnly => t.activity_reason_folder_read_only(),
        ImportReason::DiskFull => t.downloads_problem_disk_full(),
        ImportReason::FilesGone => t.activity_reason_files_gone(),
        ImportReason::FilesChanged => t.activity_reason_files_changed(),
        ImportReason::NoMusic => t.activity_reason_no_music(),
        ImportReason::ImporterBroken => t.activity_reason_importer_broken(),
        ImportReason::NotAdded => t.downloads_problem_not_added(),
    }
}

/// What a request about a library import failed with.
pub fn library_import_refusal(error: &ServerFnError) -> ImportRefusal {
    match error {
        ServerFnError::ServerError {
            code: api::REFUSAL_CODE,
            details: Some(details),
            ..
        } => ImportRefusal::of(details),
        error => match http_status(error) {
            Some(status) if !is_from_a_proxy(status) => ImportRefusal::Said(TransferRefusal::Other),
            _ => ImportRefusal::NoAnswer,
        },
    }
}

/// Why the server refused what was asked of an import.
pub fn import_refusal_text(t: Translator, refusal: ImportRefusal) -> &'static str {
    match refusal {
        ImportRefusal::NoAnswer => t.errors_server_unreachable(),
        ImportRefusal::AnotherRunning => t.activity_another_running(),
        ImportRefusal::FilesGone => t.activity_reason_files_gone(),
        ImportRefusal::FilesChanged => t.activity_reason_files_changed(),
        ImportRefusal::Said(refusal) => refusal_text(t, refusal),
    }
}

pub(super) fn kind_label(t: Translator, kind: OpenKind, is_register_only: bool) -> &'static str {
    match kind {
        OpenKind::NeedsMatch if is_register_only => t.activity_needs_tags(),
        OpenKind::NeedsMatch => t.downloads_state_needs_match(),
        OpenKind::Failed => t.downloads_state_failed(),
    }
}

fn status_label(t: Translator, status: Status) -> &'static str {
    match status {
        Status::Queued => t.downloads_state_queued(),
        Status::Running => t.activity_status_running(),
        Status::Paused => t.activity_status_paused(),
        Status::Completed => t.downloads_state_completed(),
        Status::Cancelled => t.downloads_state_cancelled(),
        Status::Failed => t.downloads_state_failed(),
    }
}

/// What a listener on another page is told when an import is done.
pub fn import_finished_text(t: Translator, batch: &LibraryImportBatch) -> String {
    let folder = last_folder(&batch.source_path);
    let open = open_songs([batch]);
    let imported = t.activity_count_imported(
        batch.imported_units,
        format_number(t.0, batch.imported_units),
    );
    let arrived = match open {
        0 => imported,
        open => format!("{imported} · {}", t.activity_count_need_attention(open)),
    };
    format!("{}. {arrived}", t.activity_import_finished(folder))
}

/// What a listener hears once a song needs nothing more, with the place of the next one.
pub(super) fn solved_text(t: Translator, solved: &Solved, cards: &[ImportCard]) -> String {
    let words = match solved.is_imported {
        true => t.activity_song_imported(&solved.title),
        false => t.activity_song_off_the_list(&solved.title),
    };
    let card = cards.iter().find(|card| card.id == solved.batch);
    match card.and_then(|card| card.open.as_ref()) {
        Some(open) if open.total() > 1 => {
            format!("{words} {}", t.activity_place_of(open.place, open.total()))
        }
        _ => words,
    }
}

/// Where an import stands, and what it says instead while that is old. One that is over does not
/// go on meanwhile.
pub(super) fn status_texts(t: Translator, card: &ImportCard) -> (String, Option<String>) {
    let number = |value| format_number(t.0, value);
    let started = card.started.as_deref().and_then(local_time);
    let since = |far: String| match started {
        Some(started) => format!("{} · {far}", day(t.0, started)),
        None => far,
    };
    let status = status_label(t, card.status);
    let (now, last) = match card.progress {
        Some((done, total)) => (
            t.activity_batch_progress(status, number(done), number(total)),
            t.activity_last_update_progress(number(done), number(total)),
        ),
        None => (status.to_string(), t.activity_last_update().to_string()),
    };
    (
        since(now),
        (!card.status.is_terminal()).then(|| since(last)),
    )
}

/// What arrived, part by part.
pub(super) fn arrived(t: Translator, card: &ImportCard) -> Vec<String> {
    let number = |value| format_number(t.0, value);
    let (imported, skipped, indexed) = (card.imported, card.skipped, card.already_indexed);
    [
        (card.status != Status::Queued)
            .then(|| t.activity_count_imported(imported, number(imported))),
        (skipped > 0).then(|| t.activity_count_skipped(skipped, number(skipped))),
        (indexed > 0).then(|| t.activity_count_already_indexed(indexed, number(indexed))),
    ]
    .into_iter()
    .flatten()
    .collect()
}

pub(super) fn song_line(t: Translator, is_album: bool, files: u64) -> String {
    match is_album {
        true => t.activity_album_n_tracks(files),
        false => t.activity_single_track().to_string(),
    }
}

pub(super) fn mode_label(t: Translator, mode: LibraryImportMode) -> &'static str {
    match mode {
        LibraryImportMode::RegisterAsIs => t.settings_import_mode_register_title(),
        LibraryImportMode::TagInPlace => t.settings_import_mode_tag_in_place_title(),
        LibraryImportMode::TagAndOrganize => t.settings_import_mode_organize_title(),
        LibraryImportMode::EnrichInPlace => t.settings_import_mode_enrich_title(),
    }
}

/// The server writes times as `2026-12-22 09:41:00`, in UTC.
fn local_time(raw: &str) -> Option<NaiveDateTime> {
    let utc = NaiveDateTime::parse_from_str(raw, "%Y-%m-%d %H:%M:%S").ok()?;
    Some(chrono::Local.from_utc_datetime(&utc).naive_local())
}

fn day(locale: Locale, time: NaiveDateTime) -> String {
    let (day, month) = (time.day(), format_short_month(locale, time.month() as u8));
    match locale {
        Locale::Fr | Locale::Es | Locale::Ru => format!("{day} {month}"),
        Locale::De => format!("{day}. {month}"),
        _ => format!("{month} {day}"),
    }
}

pub(super) fn started_text(t: Translator, raw: &str) -> String {
    match local_time(raw) {
        Some(time) => format!("{}, {}", day(t.0, time), time.format("%H:%M")),
        None => raw.to_string(),
    }
}
