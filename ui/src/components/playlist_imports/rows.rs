//! The songs of playlist imports as rows of the shared list.

use chrono::Local;
use shared::playlist_import::ImportJobSummary;
use shared::transfers::TransferProblem;
use soulbeet_i18n::Translator;

use crate::components::downloads::{clock_time, tries_again_text};
use crate::{
    problem_text, ImportTarget, ListRow, RowDetails, RowEnd, TransferAction, TransferSection,
};

/// A song of a playlist import on the shared list. Its download is a row of Transfers too, and
/// only there its files can be discarded.
pub(super) fn import_job_row(t: Translator, job: &ImportJobSummary, is_asked: bool) -> ListRow {
    use TransferAction as Action;
    use TransferSection as Section;
    let (section, note, main, menu, end) = match job.state.as_str() {
        "needs_source_choice" => (
            Section::NeedsSource,
            None,
            Some(Action::PickSource),
            vec![Action::Details],
            RowEnd::None,
        ),
        "needs_decision" => (
            Section::NeedsMatch,
            (job.tries_again_at).and_then(|at| tries_again_text(t, at)),
            Some(Action::ChooseMatch),
            vec![Action::MatchAgain, Action::CurrentTags, Action::Details],
            RowEnd::None,
        ),
        "failed" => (
            Section::Failed,
            Some(import_problem(t, job).to_string()),
            Some(Action::TryAgain),
            vec![Action::Details, Action::RemoveFromList],
            RowEnd::None,
        ),
        "done" => (Section::Completed, None, None, vec![], RowEnd::InLibrary),
        "cancelled" => (
            Section::Completed,
            None,
            None,
            vec![Action::TryAgain, Action::Details],
            RowEnd::Over(t.care_status_skipped()),
        ),
        "dismissed" => (
            Section::Completed,
            None,
            None,
            vec![],
            RowEnd::Over(t.activity_job_dismissed()),
        ),
        state => (
            Section::InProgress,
            Some(
                match state {
                    "searching" => t.activity_job_searching(),
                    "downloading" => t.downloads_state_downloading(),
                    "importing" => t.downloads_state_organizing(),
                    "indexing" => t.downloads_adding_to_library(),
                    _ => t.downloads_state_queued(),
                }
                .to_string(),
            ),
            None,
            vec![],
            RowEnd::Working,
        ),
    };
    ListRow {
        key: job.job_id.clone(),
        section,
        title: job.title.clone(),
        is_album: false,
        artist: job.artist.clone(),
        note: note.into_iter().collect(),
        other_note: None,
        lossy: None,
        end,
        main,
        menu,
        songs: vec![],
        import: (section == Section::NeedsMatch).then(|| ImportTarget {
            item: job.job_id.clone(),
            batch_label: None,
        }),
        busy: is_asked,
        check: None,
        stoppable: vec![],
        opens_details: matches!(section, Section::InProgress | Section::Completed),
        is_own: false,
    }
}

/// Why a song of a playlist import failed. The words of the server are for its details.
fn import_problem(t: Translator, job: &ImportJobSummary) -> &'static str {
    let problem =
        (job.failure.as_ref()).map_or(TransferProblem::DownloadFailed, TransferProblem::of);
    problem_text(t, problem)
}

pub(super) fn import_details(t: Translator, job: &ImportJobSummary) -> RowDetails {
    let problem = match job.state.as_str() {
        "failed" => Some(import_problem(t, job)),
        "needs_decision" => Some(problem_text(t, TransferProblem::NotAdded)),
        _ => None,
    };
    let problem = problem.map(String::from);
    RowDetails {
        title: job.title.clone(),
        results: problem.into_iter().chain(job.error.clone()).collect(),
        next_try: (job.tries_again_at).and_then(|at| clock_time(t, at, &Local::now())),
        job_id: Some(job.job_id.clone()),
        ..RowDetails::default()
    }
}

/// Whether a song waits for its listener.
pub(super) fn needs_its_listener(job: &ImportJobSummary) -> bool {
    matches!(
        job.state.as_str(),
        "needs_source_choice" | "needs_decision" | "failed"
    )
}

/// Whether the list has to be read again to know what became of a song.
pub(super) fn is_on_its_way(job: &ImportJobSummary) -> bool {
    !matches!(
        job.state.as_str(),
        "done" | "failed" | "cancelled" | "dismissed"
    )
}
