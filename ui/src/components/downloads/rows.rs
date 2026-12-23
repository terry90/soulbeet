//! What a row of the Transfers list says and offers, for downloads, Instant Play and playlist
//! imports alike.

use shared::backends::BackendMeta;
use shared::freshness::Freshness;
use shared::transfers::{
    is_active, problem, song_key, song_status, CheckOffer, LookEnd, SongStatus, TransferAction,
    TransferCard, TransferNote, TransferProblem, TransferRefusal, TransferSection,
};
use soulbeet_i18n::format::format_number;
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
    AlreadyInLibrary,
    /// Nobody says whether the library shows it.
    Imported,
    Over(&'static str),
}

/// The kept download the actions of a row import again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportTarget {
    pub item: String,
    pub batch_label: Option<String>,
}

/// The songs of a row the library does not show, and where another look for them stands.
#[derive(Debug, Clone, PartialEq)]
pub struct RowCheck {
    pub missing: usize,
    /// What is asked for.
    pub items: Vec<String>,
    pub offer: CheckOffer,
    pub last: Option<i64>,
    /// How a look ended that did not get through the library.
    pub cut_short: Option<LookEnd>,
    /// How the last look ended, as far as the list saw it.
    pub ended: Option<LookEnd>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SongRow {
    /// Its own, as if it stood on the list by itself.
    pub key: String,
    pub item: String,
    pub title: String,
    pub status: SongStatus,
    /// Why it failed.
    pub reason: Option<&'static str>,
    /// What it offers besides its album.
    pub menu: Vec<TransferAction>,
    /// Whether its own import is on its way already.
    pub busy: bool,
    /// Whether the library is looked through for it once more.
    pub checking: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ListRow {
    pub key: String,
    pub section: TransferSection,
    pub title: String,
    pub is_album: bool,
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
    pub check: Option<RowCheck>,
    /// The items whose download can still be stopped.
    pub stoppable: Vec<String>,
    /// Whether pressing the row itself opens its details.
    pub opens_details: bool,
    /// Whether it tells of a request made here, and not of the list: that one is never old.
    pub is_own: bool,
}

impl ListRow {
    fn song(&self, item: &str) -> Option<SongStatus> {
        (self.songs.iter())
            .find(|song| song.item == item)
            .map(|song| song.status)
    }

    /// Whether the row has this download and does not offer to import it.
    pub(super) fn has_moved_on(&self, item: &str) -> bool {
        let is_its_own = [item, &format!("item:{item}")].contains(&self.key.as_str())
            || self.song(item).is_some();
        is_its_own && (self.import.as_ref()).is_none_or(|import| import.item != item)
    }

    /// Whether an import of this download, which the server took, left the row or came back to it.
    pub(super) fn has_answered(&self, item: &str) -> bool {
        self.has_moved_on(item)
            || !self.busy && (self.import.as_ref()).is_some_and(|import| import.item == item)
    }

    /// Whether this download is over or starts from the beginning, so that nothing chosen for its
    /// import is of use any more. An import on its way can still come back.
    pub(super) fn needs_no_import(&self, item: &str) -> bool {
        self.has_moved_on(item)
            && match self.song(item) {
                Some(status) => !matches!(
                    status,
                    SongStatus::NeedsMatch
                        | SongStatus::Failed
                        | SongStatus::Waiting
                        | SongStatus::Organizing
                ),
                None => match self.section {
                    TransferSection::InProgress => !self.stoppable.is_empty(),
                    section => {
                        matches!(
                            section,
                            TransferSection::NeedsAttention | TransferSection::Completed
                        )
                    }
                },
            }
    }
}

/// The row of a card, from a list this fresh.
pub fn transfer_row(t: Translator, card: &TransferCard, freshness: Freshness) -> ListRow {
    let section = card.section();
    let offer = card.offer();
    let stoppable: Vec<String> = card.stoppable().map(|row| row.item.clone()).collect();
    let end = match section {
        TransferSection::InProgress if !stoppable.is_empty() => RowEnd::Stop(card.percent()),
        TransferSection::InProgress if card.rows.iter().any(is_active) => RowEnd::Working,
        TransferSection::Completed => match card.ending() {
            Some(SongStatus::InLibrary) => RowEnd::InLibrary,
            Some(SongStatus::AlreadyInLibrary) => RowEnd::AlreadyInLibrary,
            Some(SongStatus::Imported) => RowEnd::Imported,
            Some(SongStatus::Cancelled) => RowEnd::Over(t.downloads_state_cancelled()),
            _ => RowEnd::None,
        },
        _ => RowEnd::None,
    };
    let note = (card.notes().into_iter())
        .map(|note| note_text(t, note.when(freshness)))
        .collect();
    let songs = match card.is_album {
        true => &card.rows[..],
        false => &[],
    };
    ListRow {
        key: card.key.clone(),
        section,
        title: card.title.clone(),
        is_album: card.is_album,
        artist: card.artist.clone(),
        note,
        other_note: None,
        lossy: card.lossy_service(),
        end,
        main: offer.main,
        menu: offer.menu,
        songs: (songs.iter())
            .map(|row| {
                let status = song_status(row);
                SongRow {
                    key: song_key(row),
                    item: row.item.clone(),
                    title: card.song_title(row),
                    status,
                    reason: (status == SongStatus::Failed).then(|| problem_text(t, problem(row))),
                    menu: card.song_offer(row),
                    busy: row.import_sent,
                    checking: row.is_checking(),
                }
            })
            .collect(),
        import: card.importable().map(|row| ImportTarget {
            item: row.item.clone(),
            batch_label: (row.batch_label.clone())
                .or_else(|| card.is_album.then(|| card.title.clone())),
        }),
        busy: card.import_sent(),
        check: card.check().map(|offer| RowCheck {
            missing: card.missing(),
            items: card.checkable(),
            offer,
            last: card.last_check(),
            cut_short: card.cut_short(),
            ended: None,
        }),
        stoppable,
        opens_details: card.opens_details(),
        is_own: false,
    }
}

fn note_text(t: Translator, note: TransferNote) -> String {
    match note {
        TransferNote::Problem(problem) => problem_text(t, problem).to_string(),
        TransferNote::NeedAttention(songs) => t.downloads_need_attention(songs as u64),
        TransferNote::AlreadyIn(songs) => t.downloads_already_in(songs as u64),
        TransferNote::ImportedSongs(songs) => {
            let songs = songs as u64;
            t.activity_count_imported(songs, format_number(t.0, songs))
        }
        TransferNote::StillDownloading(songs) => t.downloads_still_downloading(songs),
        TransferNote::AddingSongs(songs) => t.downloads_adding_count(songs as u64),
        TransferNote::Cancelled(songs) => t.downloads_batch_cancelled(songs),
        TransferNote::FailedSongs(songs) => t.downloads_batch_failed(songs),
        TransferNote::Downloading(percent) => t.downloads_downloading_pct(percent),
        TransferNote::LastUpdate(percent) => t.downloads_last_update(percent),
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
        TransferNote::Organizing => t.downloads_state_organizing().to_string(),
        TransferNote::Adding => t.downloads_adding_to_library().to_string(),
        TransferNote::Imported => t.downloads_state_imported().to_string(),
        TransferNote::CheckNeedsUpdate => t.downloads_check_needs_update().to_string(),
        TransferNote::CheckGone => t.downloads_check_gone().to_string(),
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
        TransferProblem::AddedWithProblem => t.downloads_problem_added_with_problem(),
        TransferProblem::AlreadyOwned => t.downloads_problem_already_owned(),
        TransferProblem::NotFound => t.downloads_problem_not_found(),
    }
}

/// Why the server refused what was asked of a download.
pub fn refusal_text(t: Translator, refusal: TransferRefusal) -> &'static str {
    match refusal {
        TransferRefusal::MovedOn => t.downloads_refused_moved_on(),
        TransferRefusal::Changed => t.downloads_refused_changed(),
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

    /// The download on the list that was made for this request. The two are one row.
    pub(super) fn listed<'a>(&self, cards: &'a [TransferCard]) -> Option<&'a TransferCard> {
        let job = self.job_id.as_deref()?;
        (cards.iter()).find(|card| {
            card.rows
                .iter()
                .any(|row| row.job_id.as_deref() == Some(job))
        })
    }

    /// Whether the request stands for the two: only it can start over once the download failed and
    /// left nothing behind.
    pub(super) fn stands_for(&self, card: &TransferCard) -> bool {
        matches!(
            self.stage,
            AcquireStage::Failed { .. } | AcquireStage::NeedsSource
        ) && card.section() == TransferSection::Failed
            && card.kept().is_none()
            && card.rows.iter().all(|row| row.job_id == self.job_id)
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

/// The rows of the list. A request and the download made for it are one.
pub(super) fn list_rows(
    t: Translator,
    requests: &[AcquireTransferRow],
    cards: &[TransferCard],
    freshness: Freshness,
) -> Vec<ListRow> {
    let mut rows = Vec::new();
    let mut behind = Vec::new();
    for item in requests {
        match item.listed(cards) {
            Some(card) if !item.stands_for(card) => continue,
            Some(card) => behind.push(&card.key),
            None => {}
        }
        rows.push(acquire_row(t, item));
    }
    rows.extend(
        (cards.iter())
            .filter(|card| !behind.contains(&&card.key))
            .map(|card| transfer_row(t, card, freshness)),
    );
    rows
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
        is_album: false,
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
        check: None,
        stoppable: vec![],
        opens_details: section == TransferSection::InProgress,
        is_own: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use shared::download::{
        DownloadProgress, DownloadState as State, IndexState, LibraryCheck, SkipKind,
    };
    use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};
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

    fn imported(row: DownloadProgress, index: Option<IndexState>) -> DownloadProgress {
        DownloadProgress {
            index,
            ..row.with_state(State::Imported)
        }
    }

    fn listed(rows: &[DownloadProgress]) -> ListRow {
        let cards = transfer_cards(rows);
        assert_eq!(cards.len(), 1, "{cards:?}");
        transfer_row(T, &cards[0], Freshness::Live)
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
        let ended = |state| song("a.flac", state);
        let owned = DownloadProgress {
            skip: Some(SkipKind::AlreadyInLibrary),
            ..ended(State::ImportSkipped)
        };
        let unneeded = DownloadProgress {
            library_check: Some(LibraryCheck::NotNeeded),
            ..ended(State::Imported)
        };
        for (row, ending) in [
            (ended(State::Importing), RowEnd::Working),
            (
                imported(ended(State::Queued), Some(IndexState::Waiting)),
                RowEnd::Working,
            ),
            (
                imported(ended(State::Queued), Some(IndexState::Listed)),
                RowEnd::InLibrary,
            ),
            (owned, RowEnd::AlreadyInLibrary),
            // A check is only for what the library shows.
            (unneeded, RowEnd::Imported),
            (ended(State::Imported), RowEnd::None),
            (ended(State::Cancelled), RowEnd::Over("Cancelled")),
            (ended(State::Failed("timed out".into())), RowEnd::None),
        ] {
            assert_eq!(end(&[row]), nothing_to_stop(ending));
        }
    }

    #[test]
    fn a_missed_song_has_no_files_to_import_or_discard_and_one_way_to_look_again() {
        let track = |item: &str, state| {
            song(item, state).with_batch("b1".into(), "Hollow Pines - Night Garden".into())
        };
        let missed = |item: &str| DownloadProgress {
            library_check: Some(LibraryCheck::Missed { at: Some(5) }),
            job_id: Some("j1".into()),
            ..imported(
                track(item, State::Queued),
                Some(IndexState::Failed(shared::failure::Failure::new(
                    shared::failure::FailureCode::IndexNotFoundAfterScan,
                    shared::failure::Stage::Index,
                    shared::failure::RetryAdvice::SameSourceLater,
                    "raw words",
                ))),
            )
        };
        let failed = DownloadProgress {
            import_sent: true,
            ..kept(track("03 C.flac", State::Failed("beets exited".into())))
        };
        let row = listed(&[missed("01 A.flac"), missed("02 B.flac"), failed]);
        assert_eq!(row.section, Section::NeedsAttention);
        assert_eq!((row.main, row.end), (Some(CheckLibrary), RowEnd::None));
        assert_eq!(row.menu, [Details, RemoveFromList]);
        assert_eq!((row.import, row.busy), (None, false));
        assert_eq!(row.note, ["2 need attention", "1 failed"]);
        let check = row.check.unwrap();
        assert_eq!(check.items, ["01 A.flac", "02 B.flac"]);
        assert_eq!((check.missing, check.last), (2, Some(5)));
        let [missed, _, failed] = &row.songs[..] else {
            panic!("{:?}", row.songs)
        };
        assert_eq!((missed.reason, &missed.menu[..]), (None, &[][..]));
        assert_eq!(failed.reason, Some("Could not be added to your library"));
        assert_eq!(failed.menu, [TryAgain, Details]);
        assert!(failed.busy);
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
    fn an_instant_play_request_and_its_download_are_one_row() {
        let of_job = |job: &str, row: DownloadProgress| DownloadProgress {
            job_id: Some(job.into()),
            ..row
        };
        let failed = || AcquireStage::Failed {
            reason: "Could not be added to your library".into(),
            told: None,
            can_pick_source: false,
        };
        let shown = |stage: AcquireStage, row: DownloadProgress| {
            let cards = transfer_cards(&[row]);
            let rows = list_rows(T, &[request(stage)], &cards, Freshness::Live);
            (rows.into_iter())
                .map(|row| (row.key, row.main))
                .collect::<Vec<_>>()
        };
        let its_download = |main| vec![("item:a.flac".to_string(), main)];
        let ended = |index| DownloadProgress {
            library_check: Some(LibraryCheck::Missed { at: Some(5) }),
            ..of_job("j1", imported(song("a.flac", State::Queued), index))
        };
        let missed = IndexState::Failed(Failure::new(
            FailureCode::IndexNotFoundAfterScan,
            Stage::Index,
            RetryAdvice::SameSourceLater,
            "x",
        ));
        let downloading = || of_job("j1", song("a.flac", State::InProgress));
        for (stage, row, main) in [
            (AcquireStage::Downloading, downloading(), None),
            (failed(), downloading(), None),
            (failed(), ended(Some(missed)), Some(CheckLibrary)),
            (failed(), ended(Some(IndexState::Listed)), None),
            (
                failed(),
                of_job("j1", kept(song("a.flac", State::ImportSkipped))),
                Some(ChooseMatch),
            ),
            (
                failed(),
                of_job("j1", song("a.flac", State::Cancelled)),
                None,
            ),
        ] {
            let said = format!("{stage:?} {:?}", row.state);
            assert_eq!(shown(stage, row), its_download(main), "{said}");
        }
        // Where the download left nothing behind, only the request can start over.
        let gone = || song("a.flac", State::Failed("no".into()));
        for (stage, main) in [
            (failed(), TryAgain),
            (AcquireStage::NeedsSource, PickSource),
        ] {
            let row = of_job("j1", gone());
            assert_eq!(shown(stage, row), [("play:k1".to_string(), Some(main))]);
        }
        // The download of another request is a row of its own.
        for row in [of_job("j2", gone()), gone()] {
            assert_eq!(shown(failed(), row).len(), 2);
        }
    }
}
