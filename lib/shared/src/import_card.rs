//! What the card of a library import says and offers, worked out once for every client.

use serde_json::Value;

use crate::download::{ImportChoice, MatchChoices, MatchKind};
use crate::failure::{Failure, FailureCode, RetryAdvice};
use crate::library_import::{
    LibraryImportBatch, LibraryImportBatchStatus as Status, LibraryImportItem,
    LibraryImportItemStatus as ItemStatus, LibraryImportMode, SKIP_AS_IS_MISSING_TAGS,
    SKIP_CHOICE_INVALID, SKIP_PARTLY_IMPORTED,
};
use crate::transfers::{strip_audio_extension, TransferAction, TransferOffer, TransferRefusal};

/// What an open song waits for: a match, or another try.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OpenKind {
    NeedsMatch,
    Failed,
}

impl OpenKind {
    pub const ALL: [Self; 2] = [Self::NeedsMatch, Self::Failed];

    pub fn of(status: ItemStatus) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.status() == status)
    }

    pub fn status(self) -> ItemStatus {
        match self {
            Self::NeedsMatch => ItemStatus::NeedsDecision,
            Self::Failed => ItemStatus::Failed,
        }
    }

    /// How many of them the server counted.
    pub fn count(self, batch: &LibraryImportBatch) -> u64 {
        match self {
            Self::NeedsMatch => batch.needs_decision_units,
            Self::Failed => batch.failed_units,
        }
    }
}

/// How many songs and albums of these imports need their listener.
pub fn open_songs<'a>(batches: impl IntoIterator<Item = &'a LibraryImportBatch>) -> u64 {
    (batches.into_iter())
        .flat_map(|batch| OpenKind::ALL.map(|kind| kind.count(batch)))
        .sum()
}

/// Why a song of an import needs its listener. Never told in the words of the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportReason {
    /// The music service did not answer.
    LookupDown,
    NoMatch,
    /// What is left of an album whose other songs are imported.
    RestOfAlbum,
    MissingTags,
    ReleaseUnfit,
    FolderReadOnly,
    DiskFull,
    FilesGone,
    /// They are not what the scan found, so it has to look at them again.
    FilesChanged,
    NoMusic,
    ImporterBroken,
    NotAdded,
}

impl ImportReason {
    pub fn of(item: &LibraryImportItem) -> Self {
        use FailureCode as Code;
        match item.failure.as_ref().map(|failure| failure.code) {
            Some(Code::ImportLookupFailed) => Self::LookupDown,
            Some(Code::ImportAsIsMissingTags) => Self::MissingTags,
            Some(Code::ImportChoiceInvalid) => Self::ReleaseUnfit,
            Some(Code::ImportTargetUnwritable) => Self::FolderReadOnly,
            Some(Code::ImportDiskFull | Code::DownloadDiskFull) => Self::DiskFull,
            Some(Code::ImportFilesGone) => Self::FilesGone,
            Some(Code::SourceFileChanged) => Self::FilesChanged,
            Some(Code::ImportNothingToImport) => Self::NoMusic,
            Some(Code::ImporterBroken) => Self::ImporterBroken,
            Some(Code::ImportNoMatch) | None if item.status != ItemStatus::Failed => {
                match item.skip_kind.as_deref() {
                    Some(SKIP_PARTLY_IMPORTED) => Self::RestOfAlbum,
                    Some(SKIP_AS_IS_MISSING_TAGS) => Self::MissingTags,
                    Some(SKIP_CHOICE_INVALID) => Self::ReleaseUnfit,
                    _ => Self::NoMatch,
                }
            }
            Some(Code::ImportNoMatch) => Self::NoMatch,
            _ => Self::NotAdded,
        }
    }

    /// What such a refusal says about the song itself, whatever it waited for before.
    pub fn of_refusal(refusal: ImportRefusal) -> Option<Self> {
        match refusal {
            ImportRefusal::FilesGone => Some(Self::FilesGone),
            ImportRefusal::FilesChanged => Some(Self::FilesChanged),
            ImportRefusal::NoAnswer | ImportRefusal::AnotherRunning | ImportRefusal::Said(_) => {
                None
            }
        }
    }
}

/// Why the server refused what was asked of an import.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportRefusal {
    NoAnswer,
    /// One import runs at a time.
    AnotherRunning,
    /// The files of the song are not where the scan found them.
    FilesGone,
    /// They are not what the scan found.
    FilesChanged,
    Said(TransferRefusal),
}

impl ImportRefusal {
    /// Reads the details a server sends with its refusal.
    pub fn of(details: &Value) -> Self {
        let failure = serde_json::from_value::<Failure>(details.clone());
        match failure.map(|failure| failure.code) {
            Ok(FailureCode::AlreadyRunning) => Self::AnotherRunning,
            Ok(FailureCode::ImportFilesGone) => Self::FilesGone,
            Ok(FailureCode::SourceFileChanged) => Self::FilesChanged,
            _ => Self::Said(TransferRefusal::of(details)),
        }
    }

    /// Why `choice` was refused.
    pub fn of_choice(self, choice: &ImportChoice) -> Self {
        match self {
            Self::Said(refusal) => Self::Said(refusal.of_choice(choice)),
            refusal => refusal,
        }
    }
}

/// What a listener may ask of an import as a whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ImportControl {
    Pause,
    Resume,
    /// Stops what is left. What is imported stays, and no file is deleted.
    Cancel,
}

/// One album folder or loose file of an import that needs its listener.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportSong {
    pub id: String,
    pub title: String,
    pub is_album: bool,
    pub files: u64,
    pub reason: ImportReason,
    pub offer: TransferOffer,
    /// When it may be tried again, in milliseconds on the clock of its list.
    pub ready_at: Option<u64>,
    pub choices: MatchChoices,
    /// Whether it was asked to import, or to leave the list, and the answer is on its way.
    pub sent: Option<Sent>,
    pub source_path: String,
    /// The reason in the words of the server, for the details.
    pub said: Option<String>,
    /// What the importer printed, for the details.
    pub output: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sent {
    Import,
    Remove,
}

impl ImportSong {
    pub fn new(item: &LibraryImportItem, mode: LibraryImportMode) -> Self {
        let kind = match item.is_album_dir {
            true => MatchKind::Album,
            false => MatchKind::Track,
        };
        let failure = item.failure.as_ref();
        let words = |text: &str| Some(text.trim().to_string()).filter(|text| !text.is_empty());
        Self {
            id: item.id.clone(),
            title: match item.is_album_dir {
                true => item.display_name.clone(),
                false => strip_audio_extension(&item.display_name).to_string(),
            },
            is_album: item.is_album_dir,
            files: item.file_count,
            reason: ImportReason::of(item),
            offer: offer(item, mode),
            ready_at: None,
            choices: item.choices.clone().unwrap_or(MatchChoices {
                kind,
                candidates: vec![],
                missing_tags: false,
                job: None,
                files: None,
            }),
            sent: None,
            source_path: item.source_path.clone(),
            said: failure.and_then(|failure| words(&failure.message)),
            output: failure
                .and_then(|failure| failure.cause.as_ref())
                .and_then(|cause| words(&cause.raw)),
        }
    }

    /// The server found its files gone or changed, so no way to import it is left.
    pub fn without_its_files(self, reason: ImportReason) -> Self {
        Self {
            reason,
            offer: only_off_the_list(),
            ready_at: None,
            ..self
        }
    }
}

fn only_off_the_list() -> TransferOffer {
    TransferOffer {
        main: Some(TransferAction::RemoveFromList),
        menu: vec![TransferAction::Details],
    }
}

fn offer(item: &LibraryImportItem, mode: LibraryImportMode) -> TransferOffer {
    use TransferAction::*;
    let reason = ImportReason::of(item);
    let needs_user = (item.failure.as_ref()).is_some_and(|f| f.retry == RetryAdvice::NeedsUser);
    let (main, menu) = match (OpenKind::of(item.status), reason) {
        (_, ImportReason::FilesGone | ImportReason::FilesChanged | ImportReason::NoMusic) => {
            return only_off_the_list();
        }
        (Some(OpenKind::Failed), reason)
            if needs_user
                || matches!(
                    reason,
                    ImportReason::FolderReadOnly
                        | ImportReason::DiskFull
                        | ImportReason::ImporterBroken
                ) =>
        {
            (Details, vec![TryAgain, RemoveFromList])
        }
        // Nothing is looked up, so there is no match to choose.
        _ if mode == LibraryImportMode::RegisterAsIs => (TryAgain, vec![Details, RemoveFromList]),
        (Some(OpenKind::NeedsMatch), ImportReason::MissingTags) => {
            (EditTags, vec![ChooseMatch, Details, RemoveFromList])
        }
        (Some(OpenKind::NeedsMatch), _) => (
            ChooseMatch,
            vec![MatchAgain, CurrentTags, Details, RemoveFromList],
        ),
        _ => (
            TryAgain,
            vec![ChooseMatch, CurrentTags, Details, RemoveFromList],
        ),
    };
    TransferOffer {
        main: Some(main),
        menu,
    }
}

/// How much of an import is done, and whether it goes on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImportBar {
    pub percent: u8,
    pub moves: bool,
}

/// The songs of an import that need their listener, of which one is shown at a time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenSongs {
    pub kind: OpenKind,
    pub needs_match: u64,
    pub failed: u64,
    /// None while it loads, or when it could not.
    pub song: Option<ImportSong>,
    /// Its place among those of its kind, from 1.
    pub place: u64,
    /// Whether the song after it is on its way, or the one before it.
    pub turning: Option<bool>,
    /// Why the songs that are missing could not be read.
    pub load_refused: Option<ImportRefusal>,
    /// They could not be read again, so nothing may be done with the one that is shown.
    pub is_stale: bool,
    /// Another song of the import is on its way, and one goes at a time.
    pub waits_for_another: bool,
}

impl OpenSongs {
    pub fn count(&self, kind: OpenKind) -> u64 {
        match kind {
            OpenKind::NeedsMatch => self.needs_match,
            OpenKind::Failed => self.failed,
        }
    }

    /// How many there are of the kind shown.
    pub fn total(&self) -> u64 {
        self.count(self.kind)
    }

    /// Whether there is another kind to switch to.
    pub fn has_both(&self) -> bool {
        self.needs_match > 0 && self.failed > 0
    }
}

/// What the card itself leaves out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportDetails {
    pub mode: LibraryImportMode,
    pub started: String,
    pub units: u64,
    pub files: u64,
    pub from: String,
    pub to: String,
    /// In the words of the server.
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportCard {
    pub id: String,
    /// The folder it imports, with the ones above it where another import has one of that name.
    pub from: String,
    /// Where it goes, unless that is the same folder.
    pub to: Option<String>,
    /// When it started, where the list has another import of the same folder.
    pub started: Option<String>,
    pub status: Status,
    /// How many songs and albums are done, and how many there are, once that is known.
    pub progress: Option<(u64, u64)>,
    pub bar: Option<ImportBar>,
    pub imported: u64,
    pub skipped: u64,
    pub already_indexed: u64,
    /// What it was asked to do, until the server answers.
    pub asked: Option<ImportControl>,
    /// Nothing is looked up, so what it needs are tags.
    pub is_register_only: bool,
    pub open: Option<OpenSongs>,
    /// Changes when a song its listener dealt with made room for what is shown now.
    pub turn: u32,
    pub details: ImportDetails,
}

impl ImportCard {
    pub fn new(batch: &LibraryImportBatch) -> Self {
        let is_same = batch.source_path == batch.target_path;
        let open = open_songs([batch]) > 0;
        let is_over = batch.status.is_terminal();
        let total = batch.total_units;
        let done = batch.completed_units.min(total);
        Self {
            id: batch.id.clone(),
            from: last_folder(&batch.source_path).to_string(),
            to: (!is_same).then(|| last_folder(&batch.target_path).to_string()),
            started: None,
            status: batch.status,
            progress: (total > 0).then_some((done, total)),
            bar: (open || !is_over).then(|| ImportBar {
                percent: (done * 100).checked_div(total).unwrap_or(0) as u8,
                moves: matches!(batch.status, Status::Running | Status::Queued),
            }),
            imported: batch.imported_units,
            skipped: batch.skipped_units,
            already_indexed: batch.already_indexed_files,
            asked: None,
            is_register_only: batch.mode == LibraryImportMode::RegisterAsIs,
            open: None,
            turn: 0,
            details: ImportDetails {
                mode: batch.mode,
                started: batch.created_at.clone(),
                units: total,
                files: batch.total_files,
                from: batch.source_path.clone(),
                to: batch.target_path.clone(),
                error: batch.error.clone().filter(|error| !error.trim().is_empty()),
            },
        }
    }

    /// Pause or resume, whichever it can do.
    pub fn control(&self) -> Option<ImportControl> {
        control_of(self.status)
    }

    pub fn can_cancel(&self) -> bool {
        !self.status.is_terminal()
    }

    /// Whether it is over and needs nothing.
    pub fn is_settled(&self) -> bool {
        self.status.is_terminal() && self.open.is_none()
    }
}

pub fn control_of(status: Status) -> Option<ImportControl> {
    match status {
        Status::Queued | Status::Running => Some(ImportControl::Pause),
        Status::Paused => Some(ImportControl::Resume),
        Status::Completed | Status::Cancelled | Status::Failed => None,
    }
}

/// How many imports a list shows before it is asked for all.
const FIRST_CARDS: usize = 5;

/// The cards a list shows first. What still runs or needs its listener is never left out.
pub fn first_cards(cards: &[ImportCard]) -> Vec<ImportCard> {
    (cards.iter().enumerate())
        .filter(|(nth, card)| *nth < FIRST_CARDS || !card.is_settled())
        .map(|(_, card)| card.clone())
        .collect()
}

fn folders(path: &str) -> impl DoubleEndedIterator<Item = &str> {
    path.split(['/', '\\']).filter(|part| !part.is_empty())
}

pub fn last_folder(path: &str) -> &str {
    folders(path).next_back().unwrap_or(path)
}

fn last_folders(path: &str, count: usize) -> String {
    let mut names: Vec<&str> = folders(path).rev().take(count).collect();
    names.reverse();
    match names.is_empty() {
        true => path.to_string(),
        false => names.join("/"),
    }
}

fn is_same_folder(a: &str, b: &str) -> bool {
    folders(a).eq(folders(b))
}

/// Gives the imports that are shown together names of their own: with the folders above, and with
/// the day of those that are of the same folder.
pub fn tell_apart(cards: &mut [ImportCard]) {
    let names: Vec<_> = (cards.iter())
        .map(|card| {
            let path = &card.details.from;
            let is_repeated = (cards.iter())
                .any(|other| other.id != card.id && is_same_folder(&other.details.from, path));
            let started = is_repeated.then(|| card.details.started.clone());
            (folder_name(path, cards), started)
        })
        .collect();
    for (card, (from, started)) in cards.iter_mut().zip(names) {
        (card.from, card.started) = (from, started);
    }
}

/// The last folders of `path`, as many as it takes to tell it from those of the other imports.
fn folder_name(path: &str, cards: &[ImportCard]) -> String {
    let depth = folders(path).count();
    (1..=depth)
        .map(|count| last_folders(path, count))
        .find(|name| {
            let is_other = |other: &str| {
                !is_same_folder(other, path) && last_folders(other, folders(name).count()) == *name
            };
            !cards.iter().any(|card| is_other(&card.details.from))
        })
        .unwrap_or_else(|| path.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::failure::Stage;
    use crate::library_import::{LibraryImportOrigin, SKIP_NO_MATCH};
    use TransferAction::*;

    fn batch(id: &str, source: &str) -> LibraryImportBatch {
        LibraryImportBatch {
            id: id.into(),
            user_id: "u1".into(),
            target_folder_id: "f1".into(),
            target_path: "/music/library".into(),
            source_path: source.into(),
            mode: LibraryImportMode::TagAndOrganize,
            status: Status::Running,
            total_units: 12,
            total_files: 1_300,
            completed_units: 8,
            imported_units: 6,
            needs_decision_units: 1,
            skipped_units: 0,
            failed_units: 1,
            already_indexed_files: 1_204,
            origin: LibraryImportOrigin::Ui,
            error: None,
            created_at: format!("2026-12-22 10:00:0{}", id.len()),
            updated_at: "2026-12-22 10:00:00".into(),
            finished_at: None,
        }
    }

    fn with_status(status: Status) -> LibraryImportBatch {
        LibraryImportBatch {
            status,
            ..batch("one", "/music/Incoming")
        }
    }

    fn card(batch: &LibraryImportBatch) -> ImportCard {
        ImportCard::new(batch)
    }

    fn item(status: ItemStatus) -> LibraryImportItem {
        LibraryImportItem {
            id: "i1".into(),
            batch_id: "one".into(),
            seq: 4,
            source_path: "/music/Incoming/Greenhouse Radio.flac".into(),
            display_name: "Greenhouse Radio.flac".into(),
            is_album_dir: false,
            file_count: 1,
            status,
            skip_kind: None,
            failure: None,
            choices: None,
            updated_at: "2026-12-22 10:00:00".into(),
        }
    }

    fn failed(code: FailureCode, retry: RetryAdvice) -> LibraryImportItem {
        let failure = Failure::new(code, Stage::Import, retry, "beets said no in English");
        LibraryImportItem {
            failure: Some(failure),
            ..item(ItemStatus::Failed)
        }
    }

    fn waits(mark: &str, code: FailureCode) -> LibraryImportItem {
        LibraryImportItem {
            status: ItemStatus::NeedsDecision,
            skip_kind: Some(mark.into()),
            ..failed(code, RetryAdvice::NeedsDecision)
        }
    }

    fn offered(item: &LibraryImportItem) -> (ImportReason, TransferAction, Vec<TransferAction>) {
        let song = ImportSong::new(item, LibraryImportMode::TagAndOrganize);
        (
            song.reason,
            song.offer.main.expect("a button"),
            song.offer.menu,
        )
    }

    #[test]
    fn a_song_that_needs_a_match_offers_what_leads_to_one() {
        use FailureCode as Code;
        use ImportReason as Why;
        let all = vec![MatchAgain, CurrentTags, Details, RemoveFromList];
        for (item, why) in [
            (waits(SKIP_NO_MATCH, Code::ImportNoMatch), Why::NoMatch),
            (
                waits(SKIP_PARTLY_IMPORTED, Code::ImportNoMatch),
                Why::RestOfAlbum,
            ),
            (
                waits(SKIP_CHOICE_INVALID, Code::ImportChoiceInvalid),
                Why::ReleaseUnfit,
            ),
            // Put back by a restart of the server, without a reason or with the last one.
            (item(ItemStatus::NeedsDecision), Why::NoMatch),
            (
                LibraryImportItem {
                    status: ItemStatus::NeedsDecision,
                    ..failed(Code::ImportLookupFailed, RetryAdvice::SameSourceLater)
                },
                Why::LookupDown,
            ),
        ] {
            assert_eq!(offered(&item), (why, ChooseMatch, all.clone()));
        }
        assert_eq!(
            offered(&waits(SKIP_AS_IS_MISSING_TAGS, Code::ImportAsIsMissingTags)),
            (
                Why::MissingTags,
                EditTags,
                vec![ChooseMatch, Details, RemoveFromList]
            )
        );
    }

    #[test]
    fn a_failed_song_offers_what_can_help_and_nothing_that_cannot() {
        use FailureCode as Code;
        use ImportReason as Why;
        use RetryAdvice as Retry;
        let again = (
            TryAgain,
            vec![ChooseMatch, CurrentTags, Details, RemoveFromList],
        );
        let told = (Details, vec![TryAgain, RemoveFromList]);
        let gone = (RemoveFromList, vec![Details]);
        for (code, retry, why, (main, menu)) in [
            (
                Code::ImportLookupFailed,
                Retry::SameSourceLater,
                Why::LookupDown,
                &again,
            ),
            (
                Code::ImportBeetsFailed,
                Retry::SameSourceLater,
                Why::NotAdded,
                &again,
            ),
            (
                Code::ImporterBroken,
                Retry::NeedsUser,
                Why::ImporterBroken,
                &told,
            ),
            (Code::ImportDiskFull, Retry::NeedsUser, Why::DiskFull, &told),
            (
                Code::ImportTargetUnwritable,
                Retry::NotRetryable,
                Why::FolderReadOnly,
                &told,
            ),
            (
                Code::ImportFilesGone,
                Retry::NotRetryable,
                Why::FilesGone,
                &gone,
            ),
            (
                Code::ImportNothingToImport,
                Retry::NotRetryable,
                Why::NoMusic,
                &gone,
            ),
        ] {
            let item = failed(code, retry);
            assert_eq!(offered(&item), (why, *main, menu.clone()), "{code:?}");
        }
        assert_eq!(offered(&item(ItemStatus::Failed)).0, Why::NotAdded);
    }

    #[test]
    fn an_import_without_a_lookup_never_offers_a_match() {
        let mode = LibraryImportMode::RegisterAsIs;
        let untagged = waits(SKIP_AS_IS_MISSING_TAGS, FailureCode::ImportAsIsMissingTags);
        for item in [
            untagged,
            failed(FailureCode::ImportBeetsFailed, RetryAdvice::SameSourceLater),
        ] {
            let offer = ImportSong::new(&item, mode).offer;
            assert_eq!(offer.main, Some(TryAgain));
            assert_eq!(offer.menu, [Details, RemoveFromList]);
        }
    }

    #[test]
    fn a_song_is_named_without_the_ending_of_its_file_and_an_album_as_its_folder() {
        let mode = LibraryImportMode::TagAndOrganize;
        let song = ImportSong::new(&item(ItemStatus::Failed), mode);
        assert_eq!(
            (song.title.as_str(), song.is_album),
            ("Greenhouse Radio", false)
        );
        let album = LibraryImportItem {
            is_album_dir: true,
            display_name: "Demos.mp3".into(),
            file_count: 9,
            ..item(ItemStatus::Failed)
        };
        let album = ImportSong::new(&album, mode);
        assert_eq!((album.title.as_str(), album.files), ("Demos.mp3", 9));
        assert_eq!(album.choices.kind, MatchKind::Album);
    }

    #[test]
    fn words_of_the_server_are_only_in_the_details() {
        let broken = failed(FailureCode::ImporterBroken, RetryAdvice::NeedsUser);
        let song = ImportSong::new(&broken, LibraryImportMode::TagAndOrganize);
        assert_eq!(song.said.as_deref(), Some("beets said no in English"));
        let stopped = LibraryImportBatch {
            error: Some("No such file or directory".into()),
            ..with_status(Status::Failed)
        };
        assert_eq!(
            card(&stopped).details.error.as_deref(),
            Some("No such file or directory")
        );
    }

    #[test]
    fn an_import_says_how_far_it_is_and_never_more_than_is_known() {
        let running = card(&with_status(Status::Running));
        assert_eq!(running.progress, Some((8, 12)));
        assert_eq!(
            running.bar,
            Some(ImportBar {
                percent: 66,
                moves: true
            })
        );

        // Counted while the folder is still read: nothing is done yet, not everything.
        let uncounted = LibraryImportBatch {
            total_units: 0,
            completed_units: 0,
            ..with_status(Status::Queued)
        };
        let uncounted = card(&uncounted);
        assert_eq!(uncounted.progress, None);
        assert_eq!(
            uncounted.bar,
            Some(ImportBar {
                percent: 0,
                moves: true
            })
        );

        let moves = |status| card(&with_status(status)).bar.map(|bar| bar.moves);
        assert_eq!(moves(Status::Paused), Some(false));
        assert_eq!(
            moves(Status::Completed),
            Some(false),
            "songs are still open"
        );
        let settled = LibraryImportBatch {
            needs_decision_units: 0,
            failed_units: 0,
            ..with_status(Status::Completed)
        };
        assert_eq!(card(&settled).bar, None);
    }

    #[test]
    fn only_an_import_that_goes_on_can_be_paused_resumed_or_cancelled() {
        use ImportControl::*;
        for (status, control, can_cancel) in [
            (Status::Queued, Some(Pause), true),
            (Status::Running, Some(Pause), true),
            (Status::Paused, Some(Resume), true),
            (Status::Completed, None, false),
            (Status::Cancelled, None, false),
            (Status::Failed, None, false),
        ] {
            let card = card(&with_status(status));
            assert_eq!((card.control(), card.can_cancel()), (control, can_cancel));
        }
    }

    #[test]
    fn imports_are_told_apart_by_the_folders_above_and_by_their_day() {
        let named = |batches: &[LibraryImportBatch]| -> Vec<(String, Option<String>, bool)> {
            let mut cards: Vec<_> = batches.iter().map(ImportCard::new).collect();
            tell_apart(&mut cards);
            (cards.into_iter())
                .map(|card| (card.from, card.to, card.started.is_some()))
                .collect()
        };
        let library = || Some("library".to_string());
        let is = |from: &str, is_dated| (from.to_string(), library(), is_dated);
        assert_eq!(
            named(&[
                batch("a", "/music/Incoming/"),
                batch("bb", "/music/2025/Rips"),
                batch("ccc", "/music/2024/Rips"),
                batch("dddd", "/music/Incoming"),
                batch("eeeee", "D:\\Music\\Vinyl"),
            ]),
            [
                is("Incoming", true),
                is("2025/Rips", false),
                is("2024/Rips", false),
                is("Incoming", true),
                is("Vinyl", false),
            ]
        );
        let own = batch("a", "/music/library");
        assert_eq!(named(&[own]), [("library".to_string(), None, false)]);
        assert_eq!(named(&[batch("a", "/")])[0].0, "/");
    }

    #[test]
    fn an_import_that_needs_its_listener_is_never_behind_the_button() {
        let settled = LibraryImportBatch {
            needs_decision_units: 0,
            failed_units: 0,
            ..with_status(Status::Completed)
        };
        let mut cards: Vec<ImportCard> = (0..8)
            .map(|nth| ImportCard {
                id: nth.to_string(),
                ..card(&settled)
            })
            .collect();
        cards[6] = ImportCard {
            id: "6".into(),
            open: Some(OpenSongs {
                kind: OpenKind::Failed,
                needs_match: 0,
                failed: 1,
                song: None,
                place: 1,
                turning: None,
                load_refused: None,
                is_stale: false,
                waits_for_another: false,
            }),
            ..card(&settled)
        };
        let first: Vec<String> = first_cards(&cards)
            .into_iter()
            .map(|card| card.id)
            .collect();
        assert_eq!(first, ["0", "1", "2", "3", "4", "6"]);
        assert!(!cards[6].is_settled() && cards[7].is_settled());
    }

    #[test]
    fn the_open_songs_of_all_imports_are_counted_and_nothing_else() {
        let batches = [
            with_status(Status::Running),
            with_status(Status::Cancelled),
            LibraryImportBatch {
                needs_decision_units: 0,
                failed_units: 0,
                skipped_units: 9,
                ..with_status(Status::Completed)
            },
        ];
        assert_eq!(open_songs(&batches), 4);
    }
}
