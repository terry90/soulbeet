//! What a row of the Transfers list says and offers, for downloads, Instant Play and playlist
//! imports alike.

use shared::backends::BackendMeta;
use shared::download::DownloadProgress;
use shared::transfers::{
    SongStatus, TransferAction, TransferCard, TransferNote, TransferProblem, TransferRefusal,
    TransferSection,
};
use soulbeet_i18n::Translator;

use super::details::RowDetails;

/// The end of a row, next to its actions.
#[derive(Debug, Clone, PartialEq)]
pub enum RowEnd {
    None,
    /// Stops what the row can stop, at this much downloaded.
    Stop(u8),
    Working,
    InLibrary,
    Over(&'static str),
}

/// The kept download the actions of a row import again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportTarget {
    pub item: String,
    pub batch_label: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SongRow {
    pub item: String,
    pub title: String,
    pub status: SongStatus,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ListRow {
    pub key: String,
    pub section: TransferSection,
    pub title: String,
    pub artist: String,
    /// Its parts, one behind the other.
    pub note: Vec<String>,
    /// What the note said before a new try or says during it. Its place has room for both.
    pub other_note: Option<String>,
    /// The service it comes from, where that has lossy files only.
    pub lossy: Option<&'static BackendMeta>,
    pub end: RowEnd,
    pub main: Option<TransferAction>,
    pub menu: Vec<TransferAction>,
    /// The songs of an album. A song by itself has none.
    pub songs: Vec<SongRow>,
    pub import: Option<ImportTarget>,
    /// Whether what its button asks for is on its way already.
    pub busy: bool,
    /// The items whose download can still be stopped.
    pub stoppable: Vec<String>,
    /// Whether pressing the row itself opens its details.
    pub opens_details: bool,
}

pub fn transfer_row(t: Translator, card: &TransferCard) -> ListRow {
    let section = card.section();
    let offer = card.offer();
    let still_downloading = card.still_downloading();
    let stoppable: Vec<String> = card.stoppable().map(|row| row.item.clone()).collect();
    let end = match section {
        TransferSection::InProgress if stoppable.is_empty() => RowEnd::Working,
        TransferSection::InProgress => RowEnd::Stop(card.percent()),
        TransferSection::Completed if card.is_cancelled() => {
            RowEnd::Over(t.downloads_state_cancelled())
        }
        TransferSection::Completed => RowEnd::InLibrary,
        _ => RowEnd::None,
    };
    let note = (card.note().map(|note| note_text(t, note)).into_iter())
        .chain((still_downloading > 0).then(|| t.downloads_still_downloading(still_downloading)))
        .collect();
    let songs = match card.is_album {
        true => &card.rows[..],
        false => &[],
    };
    ListRow {
        key: card.key.clone(),
        section,
        title: card.title.clone(),
        artist: card.artist.clone(),
        note,
        other_note: None,
        lossy: card.lossy_service(),
        end,
        main: offer.main,
        menu: offer.menu,
        songs: (songs.iter())
            .map(|row| SongRow {
                item: row.item.clone(),
                title: card.song_title(row),
                status: shared::transfers::song_status(row),
            })
            .collect(),
        import: card.importable().map(|row| ImportTarget {
            item: row.item.clone(),
            batch_label: (row.batch_label.clone())
                .or_else(|| card.is_album.then(|| card.title.clone())),
        }),
        busy: card.import_sent(),
        stoppable,
        opens_details: card.opens_details(),
    }
}

fn note_text(t: Translator, note: TransferNote) -> String {
    match note {
        TransferNote::AlreadyIn(songs) => t.downloads_already_in(songs as u64),
        TransferNote::Problem(problem) => problem_text(t, problem).to_string(),
        TransferNote::Downloading(percent) => t.downloads_downloading_pct(percent),
        TransferNote::Queued {
            at_source,
            position,
        } => match (at_source, position) {
            (true, Some(position)) => t.downloads_queued_pos_source(position),
            (true, None) => t.downloads_queued_at_source().to_string(),
            (false, Some(position)) => t.downloads_queued_pos(position),
            (false, None) => t.downloads_state_queued().to_string(),
        },
        TransferNote::Waiting { ahead } => t.downloads_state_waiting_ahead(ahead),
        TransferNote::Adding => t.downloads_adding_to_library().to_string(),
        TransferNote::Cancelled(songs) => t.downloads_batch_cancelled(songs),
    }
}

/// Why something is under Failed.
pub fn problem_text(t: Translator, problem: TransferProblem) -> &'static str {
    match problem {
        TransferProblem::SourceOffline => t.downloads_problem_source_offline(),
        TransferProblem::SourceRefused => t.downloads_problem_source_refused(),
        TransferProblem::TookTooLong => t.downloads_problem_too_long(),
        TransferProblem::BadFile => t.downloads_problem_bad_file(),
        TransferProblem::DiskFull => t.downloads_problem_disk_full(),
        TransferProblem::DownloadFailed => t.downloads_problem_download_failed(),
        TransferProblem::NotAdded => t.downloads_problem_not_added(),
        TransferProblem::NotListed => t.downloads_problem_not_listed(),
        TransferProblem::AddedWithProblem => t.downloads_problem_added_with_problem(),
        TransferProblem::AlreadyOwned => t.downloads_problem_already_owned(),
        TransferProblem::NotFound => t.downloads_problem_not_found(),
    }
}

/// Why the server refused what was asked of a download.
pub fn refusal_text(t: Translator, refusal: TransferRefusal) -> &'static str {
    match refusal {
        TransferRefusal::MovedOn => t.downloads_refused_moved_on(),
        TransferRefusal::FilesGone => t.downloads_refused_files_gone(),
        TransferRefusal::MatchUnusable => t.downloads_refused_match(),
        TransferRefusal::LinkUnusable => t.downloads_refused_link(),
        TransferRefusal::InputUnusable => t.downloads_refused_input(),
        TransferRefusal::SourceGone => t.downloads_refused_source_gone(),
        TransferRefusal::Other => t.errors_try_again(),
    }
}

/// An Instant Play request on the list, until its song can be played.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcquireTransferRow {
    pub key: String,
    pub title: String,
    pub artist: String,
    pub stage: AcquireStage,
    /// The service it comes from, once one was picked.
    pub service: Option<String>,
    pub job_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AcquireStage {
    NeedsSource,
    /// Why, and whether its listener could still pick a source.
    Failed {
        reason: String,
        /// What the server said, for the details.
        told: Option<String>,
        can_pick_source: bool,
    },
    /// It failed for this reason, and the server has not answered the new try yet.
    AskedAgain {
        reason: String,
        told: Option<String>,
    },
    Downloading,
    Adding,
}

impl AcquireTransferRow {
    pub(super) fn list_key(&self) -> String {
        format!("play:{}", self.key)
    }

    /// Whether the song is on the list already as the download made for this request.
    pub(super) fn is_downloading_as_one_of<'a>(
        &self,
        mut rows: impl Iterator<Item = &'a DownloadProgress>,
    ) -> bool {
        matches!(self.stage, AcquireStage::Downloading | AcquireStage::Adding)
            && self.job_id.is_some()
            && rows.any(|row| row.job_id == self.job_id)
    }

    pub(super) fn details(&self) -> RowDetails {
        RowDetails {
            title: self.title.clone(),
            results: match &self.stage {
                AcquireStage::Failed { reason, told, .. }
                | AcquireStage::AskedAgain { reason, told } => {
                    let told = told.clone().filter(|told| told != reason);
                    [Some(reason.clone()), told].into_iter().flatten().collect()
                }
                _ => vec![],
            },
            service: self.service.clone(),
            job_id: self.job_id.clone(),
            ..RowDetails::default()
        }
    }
}

pub(super) fn acquire_row(t: Translator, item: &AcquireTransferRow) -> ListRow {
    use TransferAction as Action;
    let (section, note, main, menu) = match &item.stage {
        AcquireStage::NeedsSource => (
            TransferSection::NeedsSource,
            None,
            Some(Action::PickSource),
            vec![Action::TryAgain, Action::Details, Action::RemoveFromList],
        ),
        AcquireStage::Failed {
            reason,
            can_pick_source,
            ..
        } => {
            let mut menu = vec![Action::Details, Action::RemoveFromList];
            if *can_pick_source {
                menu.insert(0, Action::PickSource);
            }
            (
                TransferSection::Failed,
                Some(reason.clone()),
                Some(Action::TryAgain),
                menu,
            )
        }
        AcquireStage::AskedAgain { .. } => (
            TransferSection::Failed,
            Some(t.downloads_asking_again().to_string()),
            Some(Action::TryAgain),
            vec![Action::Details],
        ),
        AcquireStage::Downloading => (
            TransferSection::InProgress,
            Some(t.downloads_state_downloading().to_string()),
            None,
            vec![],
        ),
        AcquireStage::Adding => (
            TransferSection::InProgress,
            Some(t.downloads_adding_to_library().to_string()),
            None,
            vec![],
        ),
    };
    ListRow {
        key: item.list_key(),
        end: match section {
            TransferSection::InProgress => RowEnd::Working,
            _ => RowEnd::None,
        },
        section,
        title: item.title.clone(),
        artist: item.artist.clone(),
        note: note.into_iter().collect(),
        other_note: match &item.stage {
            AcquireStage::Failed { .. } => Some(t.downloads_asking_again().to_string()),
            AcquireStage::AskedAgain { reason, .. } => Some(reason.clone()),
            _ => None,
        },
        lossy: None,
        main,
        menu,
        songs: vec![],
        import: None,
        busy: matches!(item.stage, AcquireStage::AskedAgain { .. }),
        stoppable: vec![],
        opens_details: section == TransferSection::InProgress,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use shared::download::DownloadState as State;
    use shared::transfers::transfer_cards;
    use soulbeet_i18n::Locale;
    use TransferAction::*;
    use TransferSection as Section;

    const T: Translator = Translator(Locale::En);

    fn song(item: &str, state: State) -> DownloadProgress {
        DownloadProgress::queued(item.into(), "peer".into(), item.into(), 1).with_state(state)
    }

    fn kept(row: DownloadProgress) -> DownloadProgress {
        DownloadProgress {
            retryable: true,
            ..row
        }
    }

    fn listed(rows: &[DownloadProgress]) -> ListRow {
        let cards = transfer_cards(rows);
        assert_eq!(cards.len(), 1, "{cards:?}");
        transfer_row(T, &cards[0])
    }

    #[test]
    fn the_end_of_a_row_stops_what_still_downloads_or_says_how_it_ended() {
        let end = |rows: &[DownloadProgress]| {
            let row = listed(rows);
            (row.end, row.stoppable.join(" "))
        };
        let nothing_to_stop = |end| (end, String::new());
        let track = |item: &str, state| {
            song(item, state).with_batch("b1".into(), "Hollow Pines - Night Garden".into())
        };
        let half = DownloadProgress {
            percent: 50.0,
            ..track("01 A.flac", State::InProgress)
        };
        assert_eq!(
            end(&[
                half,
                track("02 B.flac", State::Queued),
                track("03 C.flac", State::Imported),
            ]),
            (RowEnd::Stop(50), "01 A.flac 02 B.flac".into())
        );
        for (state, ending) in [
            (State::Importing, RowEnd::Working),
            (State::Imported, RowEnd::InLibrary),
            (State::Cancelled, RowEnd::Over("Cancelled")),
            (State::Failed("timed out".into()), RowEnd::None),
        ] {
            assert_eq!(end(&[song("a.flac", state)]), nothing_to_stop(ending));
        }
    }

    #[test]
    fn what_still_downloads_behind_a_song_that_waits_can_be_stopped() {
        let track = |item: &str, state| {
            song(item, state).with_batch("b1".into(), "Hollow Pines - Night Garden".into())
        };
        let undecided = kept(track("01 A.flac", State::ImportSkipped));
        let failed = track("01 A.flac", State::Failed("timed out".into()));
        for (first, note) in [
            (undecided, vec!["2 still downloading"]),
            (
                failed,
                vec!["The download did not finish", "2 still downloading"],
            ),
        ] {
            let rows = [
                first,
                track("02 B.flac", State::InProgress),
                track("03 C.flac", State::Queued),
            ];
            let row = listed(&rows);
            assert_eq!(row.note, note);
            assert!(row.menu.contains(&StopDownloads), "{:?}", row.menu);
            assert_eq!(row.stoppable, ["02 B.flac", "03 C.flac"]);
            assert!(!listed(&rows[..1]).menu.contains(&StopDownloads));
        }
    }

    fn request(stage: AcquireStage) -> AcquireTransferRow {
        AcquireTransferRow {
            key: "k1".into(),
            title: "Roygbiv".into(),
            artist: "Boards of Canada".into(),
            stage,
            service: None,
            job_id: Some("j1".into()),
        }
    }

    #[test]
    fn an_instant_play_request_waits_for_a_source_or_a_new_try() {
        let failed = |can_pick_source| AcquireStage::Failed {
            reason: "No source has this song".into(),
            told: Some("No peer answered".into()),
            can_pick_source,
        };
        let cases = [
            (
                AcquireStage::NeedsSource,
                Section::NeedsSource,
                Some(PickSource),
                vec![TryAgain, Details, RemoveFromList],
            ),
            (
                failed(true),
                Section::Failed,
                Some(TryAgain),
                vec![PickSource, Details, RemoveFromList],
            ),
            (
                failed(false),
                Section::Failed,
                Some(TryAgain),
                vec![Details, RemoveFromList],
            ),
            (
                AcquireStage::AskedAgain {
                    reason: "No source has this song".into(),
                    told: None,
                },
                Section::Failed,
                Some(TryAgain),
                vec![Details],
            ),
            (AcquireStage::Adding, Section::InProgress, None, vec![]),
        ];
        for (stage, section, main, menu) in cases {
            let is_asked = matches!(stage, AcquireStage::AskedAgain { .. });
            let row = acquire_row(T, &request(stage));
            assert_eq!(row.busy, is_asked);
            assert_eq!((row.section, row.main, row.menu), (section, main, menu));
        }
        // What the server said is for the details, after the same words as on the row.
        let failed = request(failed(false));
        assert_eq!(acquire_row(T, &failed).note, ["No source has this song"]);
        assert_eq!(
            failed.details().results,
            ["No source has this song", "No peer answered"]
        );
    }

    #[test]
    fn an_instant_play_download_is_on_the_list_once() {
        let of_job = |job: &str| DownloadProgress {
            job_id: Some(job.into()),
            ..song("a.flac", State::InProgress)
        };
        let downloading = request(AcquireStage::Downloading);
        assert!(downloading.is_downloading_as_one_of([&of_job("j1")].into_iter()));
        assert!(!downloading.is_downloading_as_one_of([&of_job("j2")].into_iter()));
        // What still needs its listener stays.
        let waiting = request(AcquireStage::NeedsSource);
        assert!(!waiting.is_downloading_as_one_of([&of_job("j1")].into_iter()));
        let new = AcquireTransferRow {
            job_id: None,
            ..downloading
        };
        let other = song("a.flac", State::InProgress);
        assert!(!new.is_downloading_as_one_of([&other].into_iter()));
    }
}
