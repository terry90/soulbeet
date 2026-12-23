//! The library imports for Android.

use std::sync::Arc;

use shared::import_card::{
    tell_apart, ImportBar, ImportCard, ImportControl, ImportDetails, ImportReason, ImportRefusal,
    ImportSong, OpenKind, OpenSongs, Sent,
};
use shared::import_list::{ImportsLoad, ImportsView, Solved};
use shared::library_import::{LibraryImportBatchStatus, LibraryImportMode};
use soulbeet_i18n::Translator;

use super::{
    AbortOnDrop, FfiImportChoice, FfiMatchChoices, FfiTransferAction, FfiTransferRefusal,
    SoulbeetCoreHandle,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiImportStatus {
    Queued,
    Running,
    Paused,
    Completed,
    Cancelled,
    Failed,
}

impl From<LibraryImportBatchStatus> for FfiImportStatus {
    fn from(v: LibraryImportBatchStatus) -> Self {
        match v {
            LibraryImportBatchStatus::Queued => Self::Queued,
            LibraryImportBatchStatus::Running => Self::Running,
            LibraryImportBatchStatus::Paused => Self::Paused,
            LibraryImportBatchStatus::Completed => Self::Completed,
            LibraryImportBatchStatus::Cancelled => Self::Cancelled,
            LibraryImportBatchStatus::Failed => Self::Failed,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiImportMode {
    TagAndOrganize,
    TagInPlace,
    RegisterAsIs,
    EnrichInPlace,
}

impl From<LibraryImportMode> for FfiImportMode {
    fn from(v: LibraryImportMode) -> Self {
        match v {
            LibraryImportMode::TagAndOrganize => Self::TagAndOrganize,
            LibraryImportMode::TagInPlace => Self::TagInPlace,
            LibraryImportMode::RegisterAsIs => Self::RegisterAsIs,
            LibraryImportMode::EnrichInPlace => Self::EnrichInPlace,
        }
    }
}

/// Which of its songs an import shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiOpenKind {
    NeedsMatch,
    Failed,
}

impl From<OpenKind> for FfiOpenKind {
    fn from(v: OpenKind) -> Self {
        match v {
            OpenKind::NeedsMatch => Self::NeedsMatch,
            OpenKind::Failed => Self::Failed,
        }
    }
}

impl From<FfiOpenKind> for OpenKind {
    fn from(v: FfiOpenKind) -> Self {
        match v {
            FfiOpenKind::NeedsMatch => Self::NeedsMatch,
            FfiOpenKind::Failed => Self::Failed,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiImportControl {
    Pause,
    Resume,
    /// Stops what is left. What is imported stays, and no file is deleted.
    Cancel,
}

impl From<ImportControl> for FfiImportControl {
    fn from(v: ImportControl) -> Self {
        match v {
            ImportControl::Pause => Self::Pause,
            ImportControl::Resume => Self::Resume,
            ImportControl::Cancel => Self::Cancel,
        }
    }
}

impl From<FfiImportControl> for ImportControl {
    fn from(v: FfiImportControl) -> Self {
        match v {
            FfiImportControl::Pause => Self::Pause,
            FfiImportControl::Resume => Self::Resume,
            FfiImportControl::Cancel => Self::Cancel,
        }
    }
}

/// Why the server refused what was asked of an import.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiImportRefusal {
    NoAnswer,
    /// One import runs at a time.
    AnotherRunning,
    FilesGone,
    /// They are not those of the scan any more.
    FilesChanged,
    Said {
        reason: FfiTransferRefusal,
    },
}

impl From<ImportRefusal> for FfiImportRefusal {
    fn from(v: ImportRefusal) -> Self {
        match v {
            ImportRefusal::NoAnswer => Self::NoAnswer,
            ImportRefusal::AnotherRunning => Self::AnotherRunning,
            ImportRefusal::FilesGone => Self::FilesGone,
            ImportRefusal::FilesChanged => Self::FilesChanged,
            ImportRefusal::Said(reason) => Self::Said {
                reason: reason.into(),
            },
        }
    }
}

/// Why a song of an import needs its listener.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiImportReason {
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
    /// They are not those of the scan any more.
    FilesChanged,
    NoMusic,
    ImporterBroken,
    NotAdded,
}

impl From<ImportReason> for FfiImportReason {
    fn from(v: ImportReason) -> Self {
        match v {
            ImportReason::LookupDown => Self::LookupDown,
            ImportReason::NoMatch => Self::NoMatch,
            ImportReason::RestOfAlbum => Self::RestOfAlbum,
            ImportReason::MissingTags => Self::MissingTags,
            ImportReason::ReleaseUnfit => Self::ReleaseUnfit,
            ImportReason::FolderReadOnly => Self::FolderReadOnly,
            ImportReason::DiskFull => Self::DiskFull,
            ImportReason::FilesGone => Self::FilesGone,
            ImportReason::FilesChanged => Self::FilesChanged,
            ImportReason::NoMusic => Self::NoMusic,
            ImportReason::ImporterBroken => Self::ImporterBroken,
            ImportReason::NotAdded => Self::NotAdded,
        }
    }
}

/// What a song was asked for, until the server answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiImportSent {
    Import,
    Remove,
}

impl From<Sent> for FfiImportSent {
    fn from(v: Sent) -> Self {
        match v {
            Sent::Import => Self::Import,
            Sent::Remove => Self::Remove,
        }
    }
}

/// One album folder or loose file of an import that needs its listener.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiImportSong {
    pub id: String,
    pub title: String,
    pub is_album: bool,
    pub files: u64,
    pub reason: FfiImportReason,
    pub main: Option<FfiTransferAction>,
    pub menu: Vec<FfiTransferAction>,
    /// In how many milliseconds it may be tried again.
    pub ready_in_ms: Option<u64>,
    pub choices: FfiMatchChoices,
    pub sent: Option<FfiImportSent>,
    pub source_path: String,
    /// The reason in the words of the server, for the details.
    pub said: Option<String>,
    /// What the importer printed, for the details.
    pub output: Option<String>,
}

impl FfiImportSong {
    fn at(song: ImportSong, now: u64, t: Translator) -> Self {
        let album = song.is_album.then_some(song.title.as_str());
        Self {
            choices: FfiMatchChoices::new(song.choices, &song.id, album, t),
            id: song.id,
            title: song.title,
            is_album: song.is_album,
            files: song.files,
            reason: song.reason.into(),
            main: song.offer.main.map(Into::into),
            menu: (song.offer.menu.into_iter())
                .map(Into::into)
                .collect(),
            ready_in_ms: (song.ready_at)
                .map(|ready_at| ready_at.saturating_sub(now))
                .filter(|left| *left > 0),
            sent: song.sent.map(Into::into),
            source_path: song.source_path,
            said: song.said,
            output: song.output,
        }
    }
}

/// The songs of an import that need their listener, of which one is shown at a time.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiOpenSongs {
    pub kind: FfiOpenKind,
    pub needs_match: u64,
    pub failed: u64,
    /// None while it loads, or when it could not.
    pub song: Option<FfiImportSong>,
    /// Its place among those of its kind, from 1.
    pub place: u64,
    /// Whether the song after it is on its way, or the one before it.
    pub turning: Option<bool>,
    /// Why the songs that are missing could not be read.
    pub load_refused: Option<FfiImportRefusal>,
    /// They could not be read again, so nothing may be done with the one that is shown.
    pub is_stale: bool,
    /// Another song of the import is on its way, and one goes at a time.
    pub waits_for_another: bool,
}

impl FfiOpenSongs {
    fn at(open: OpenSongs, now: u64, t: Translator) -> Self {
        Self {
            kind: open.kind.into(),
            needs_match: open.needs_match,
            failed: open.failed,
            song: open.song.map(|song| FfiImportSong::at(song, now, t)),
            place: open.place,
            turning: open.turning,
            load_refused: open.load_refused.map(Into::into),
            is_stale: open.is_stale,
            waits_for_another: open.waits_for_another,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct FfiImportBar {
    pub percent: u8,
    pub moves: bool,
}

impl From<ImportBar> for FfiImportBar {
    fn from(v: ImportBar) -> Self {
        Self {
            percent: v.percent,
            moves: v.moves,
        }
    }
}

/// What the card itself leaves out.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiImportDetails {
    pub mode: FfiImportMode,
    /// As the server writes it, in UTC.
    pub started: String,
    pub units: u64,
    pub files: u64,
    pub from: String,
    pub to: String,
    /// In the words of the server.
    pub error: Option<String>,
}

impl From<ImportDetails> for FfiImportDetails {
    fn from(v: ImportDetails) -> Self {
        Self {
            mode: v.mode.into(),
            started: v.started,
            units: v.units,
            files: v.files,
            from: v.from,
            to: v.to,
            error: v.error,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiImportCard {
    pub id: String,
    pub from: String,
    /// Where it goes, unless that is the same folder.
    pub to: Option<String>,
    /// When it started, where the list has another import of the same folder.
    pub started: Option<String>,
    pub status: FfiImportStatus,
    /// How many songs and albums are done, of `total`. No total before it is known.
    pub done: u64,
    pub total: Option<u64>,
    pub bar: Option<FfiImportBar>,
    pub imported: u64,
    pub skipped: u64,
    pub already_indexed: u64,
    /// Pause or resume, whichever it can do.
    pub control: Option<FfiImportControl>,
    /// Whether what is left can still be cancelled.
    pub can_cancel: bool,
    /// What it was asked to do, until the server answers.
    pub asked: Option<FfiImportControl>,
    /// Nothing is looked up, so what it needs are tags.
    pub is_register_only: bool,
    pub open: Option<FfiOpenSongs>,
    /// Changes when a song its listener dealt with made room for what is shown now.
    pub turn: u32,
    pub details: FfiImportDetails,
}

impl FfiImportCard {
    fn at(card: ImportCard, now: u64, t: Translator) -> Self {
        Self {
            control: card.control().map(Into::into),
            can_cancel: card.can_cancel(),
            id: card.id,
            from: card.from,
            to: card.to,
            started: card.started,
            status: card.status.into(),
            done: card.progress.map_or(0, |(done, _)| done),
            total: card.progress.map(|(_, total)| total),
            bar: card.bar.map(Into::into),
            imported: card.imported,
            skipped: card.skipped,
            already_indexed: card.already_indexed,
            asked: card.asked.map(Into::into),
            is_register_only: card.is_register_only,
            open: card.open.map(|open| FfiOpenSongs::at(open, now, t)),
            turn: card.turn,
            details: card.details.into(),
        }
    }
}

/// A song its listener dealt with, which needs nothing more.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiSolvedSong {
    /// Another number for each of them.
    pub nth: u32,
    pub import_id: String,
    pub song_id: String,
    pub title: String,
    /// Otherwise it only left the list.
    pub is_imported: bool,
}

impl From<Solved> for FfiSolvedSong {
    fn from(v: Solved) -> Self {
        Self {
            nth: v.nth,
            import_id: v.batch,
            song_id: v.item,
            title: v.title,
            is_imported: v.is_imported,
        }
    }
}

/// What a screen shows of the imports.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiLibraryImports {
    /// Whether the imports are on their way for the first time.
    pub is_loading: bool,
    /// Why they could not be read. With `cards`, those were known before.
    pub refused: Option<FfiImportRefusal>,
    /// Their listener waits for a new list.
    pub is_refreshing: bool,
    /// What is shown is old, so nothing on it may be changed.
    pub is_held: bool,
    /// The connection is gone, so the server cannot be asked for anything.
    pub is_offline: bool,
    /// What still goes on or needs its listener, newest first.
    pub cards: Vec<FfiImportCard>,
    /// How many songs of all imports need their listener.
    pub open_songs: u32,
    /// The last one, also when the card of its import left with it.
    pub solved: Option<FfiSolvedSong>,
}

impl FfiLibraryImports {
    fn at(view: ImportsView, now: u64, t: Translator) -> Self {
        let mut cards = view.cards;
        cards.retain(|card| !card.is_settled());
        tell_apart(&mut cards);
        let refused = match view.load {
            ImportsLoad::Failed(refusal) => Some(refusal),
            ImportsLoad::Loading | ImportsLoad::Known => view.refresh_refused,
        };
        Self {
            is_loading: view.load == ImportsLoad::Loading,
            refused: refused.map(Into::into),
            is_refreshing: view.is_refreshing,
            is_held: view.is_held,
            is_offline: view.is_offline,
            cards: (cards.into_iter())
                .map(|card| FfiImportCard::at(card, now, t))
                .collect(),
            open_songs: u32::try_from(view.open_songs).unwrap_or(u32::MAX),
            solved: view.solved.map(Into::into),
        }
    }
}

#[uniffi::export(callback_interface)]
pub trait LibraryImportsListener: Send + Sync {
    fn on_library_imports_changed(&self, imports: FfiLibraryImports);
}

/// The library imports. A refusal is an answer of its own, so nothing here throws.
#[uniffi::export]
impl SoulbeetCoreHandle {
    /// Tells `listener` what to show, now and after every change, in place of the one before it.
    pub fn set_library_imports_listener(&self, listener: Option<Box<dyn LibraryImportsListener>>) {
        let task = listener.map(|listener| {
            let listener: Arc<dyn LibraryImportsListener> = listener.into();
            let core = self.core.clone();
            let imports = core.library_imports().clone();
            let mut views = imports.subscribe();
            views.mark_changed();
            AbortOnDrop(self.runtime.handle().spawn(async move {
                while views.changed().await.is_ok() {
                    let view = views.borrow_and_update().clone();
                    let t = Translator(core.active_locale());
                    let view = FfiLibraryImports::at(view, imports.now_ms(), t);
                    let listener = listener.clone();
                    let told = tokio::task::spawn_blocking(move || {
                        listener.on_library_imports_changed(view);
                    });
                    if told.await.is_err_and(|error| error.is_panic()) {
                        tracing::error!("The listener of the library imports panicked");
                    }
                }
            }))
        });
        *(self.library_imports_task.lock()).unwrap_or_else(|poisoned| poisoned.into_inner()) = task;
    }

    /// Whether the imports are on the screen. Only then their songs are read.
    pub fn show_library_imports(&self, is_shown: bool) {
        self.core.library_imports().show(is_shown);
    }

    /// Asks the server for the imports again.
    pub fn refresh_library_imports(&self) {
        self.core.library_imports().refresh();
    }

    pub fn show_import_kind(&self, import_id: String, kind: FfiOpenKind) {
        self.core
            .library_imports()
            .show_kind(&import_id, kind.into());
    }

    /// To the song after the one shown, or the one before it.
    pub fn turn_import_song(&self, import_id: String, forward: bool) {
        self.core.library_imports().turn(&import_id, forward);
    }

    /// Reads the songs of an import that could not be loaded.
    pub fn read_import_songs_again(&self, import_id: String) {
        self.core.library_imports().read_again(&import_id);
    }

    /// Resolves to why the server refused, if it did. `held_ms` before now the finger or key of the
    /// press went down, here and below.
    pub async fn control_library_import(
        &self,
        import_id: String,
        control: FfiImportControl,
        held_ms: u64,
    ) -> Option<FfiImportRefusal> {
        let imports = self.core.library_imports();
        let answer = imports.control(&import_id, control.into(), held_ms).await;
        answer.err().map(Into::into)
    }

    /// Resolves to why the server refused, if it did.
    pub async fn import_library_song(
        &self,
        import_id: String,
        song_id: String,
        choice: FfiImportChoice,
        held_ms: u64,
    ) -> Option<FfiImportRefusal> {
        let imports = self.core.library_imports();
        let answer = (imports.import(&import_id, &song_id, choice.into(), held_ms)).await;
        answer.err().map(Into::into)
    }

    /// Takes a song off the list. No file is touched. Resolves to why the server refused, if it
    /// did.
    pub async fn remove_library_song(
        &self,
        import_id: String,
        song_id: String,
        held_ms: u64,
    ) -> Option<FfiImportRefusal> {
        let answer = self
            .core
            .library_imports()
            .remove(&import_id, &song_id, held_ms)
            .await;
        answer.err().map(Into::into)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use shared::download::{MatchCandidate, MatchChoices, MatchKind};
    use shared::library_import::{
        LibraryImportBatch, LibraryImportItem, LibraryImportItemStatus, LibraryImportOrigin,
    };
    use soulbeet_i18n::Locale;

    fn song(name: &str, is_album: bool) -> ImportSong {
        let item = LibraryImportItem {
            id: "0b8f".into(),
            batch_id: "one".into(),
            seq: 0,
            source_path: format!("/music/Incoming/{name}"),
            display_name: name.into(),
            is_album_dir: is_album,
            file_count: 3,
            status: LibraryImportItemStatus::NeedsDecision,
            skip_kind: None,
            failure: None,
            choices: None,
            updated_at: "2026-12-22 10:00:00".into(),
        };
        ImportSong::new(&item, LibraryImportMode::TagAndOrganize)
    }

    #[test]
    fn a_match_says_in_the_language_of_the_listener_what_differs() {
        let mut album = song("Night Garden", true);
        album.choices = MatchChoices {
            kind: MatchKind::Album,
            candidates: vec![MatchCandidate {
                data_source: "MusicBrainz".into(),
                id: "mb-1".into(),
                artist: "Hollow Pines".into(),
                title: "Night Garden".into(),
                album: None,
                year: Some(2021),
                country: None,
                disambig: None,
                per_mille: 714,
                differs: vec!["missing tracks".into()],
                length_secs: None,
                tracks: None,
            }],
            missing_tags: false,
            job: None,
            files: None,
        };
        let difference = |locale| {
            let shown = FfiImportSong::at(album.clone(), 0, Translator(locale));
            shown.choices.candidates[0].difference.clone()
        };
        assert!(difference(Locale::En).is_some());
        assert_ne!(difference(Locale::De), difference(Locale::En));
    }

    fn import(id: &str, source: &str, status: LibraryImportBatchStatus) -> ImportCard {
        ImportCard::new(&LibraryImportBatch {
            id: id.into(),
            user_id: "u1".into(),
            target_folder_id: "f1".into(),
            target_path: "/music/library".into(),
            source_path: source.into(),
            mode: LibraryImportMode::TagAndOrganize,
            status,
            total_units: 12,
            total_files: 12,
            completed_units: 12,
            imported_units: 12,
            needs_decision_units: 0,
            skipped_units: 0,
            failed_units: 0,
            already_indexed_files: 0,
            origin: LibraryImportOrigin::Ui,
            error: None,
            created_at: "2026-12-22 10:00:00".into(),
            updated_at: "2026-12-22 10:00:00".into(),
            finished_at: None,
        })
    }

    #[test]
    fn an_import_is_told_apart_only_from_those_that_are_shown_with_it() {
        use LibraryImportBatchStatus::{Completed, Paused, Running};
        let shown = |cards: Vec<ImportCard>| -> Vec<(String, bool)> {
            let view = ImportsView {
                load: ImportsLoad::Known,
                cards,
                ..ImportsView::default()
            };
            (FfiLibraryImports::at(view, 0, Translator(Locale::En)).cards)
                .into_iter()
                .map(|card| (card.from, card.started.is_some()))
                .collect()
        };
        let rips = import("one", "/music/2025/Rips", Running);
        let done = [
            import("two", "/music/2024/Rips", Completed),
            import("three", "/music/2025/Rips", Completed),
        ];
        let mut all = vec![rips.clone()];
        all.extend(done);
        assert_eq!(shown(all), [("Rips".to_string(), false)]);
        let older = import("two", "/music/2024/Rips", Paused);
        assert_eq!(
            shown(vec![rips, older]),
            [
                ("2025/Rips".to_string(), false),
                ("2024/Rips".to_string(), false)
            ]
        );
    }

    #[test]
    fn a_list_that_could_not_be_read_says_why_with_and_without_older_cards() {
        let refused = |load, refresh_refused| {
            let view = ImportsView {
                load,
                refresh_refused,
                ..ImportsView::default()
            };
            let shown = FfiLibraryImports::at(view, 0, Translator(Locale::En));
            (shown.is_loading, shown.refused)
        };
        let no_answer = Some(FfiImportRefusal::NoAnswer);
        let failed = ImportsLoad::Failed(ImportRefusal::NoAnswer);
        assert_eq!(refused(failed, None), (false, no_answer));
        let old = Some(ImportRefusal::NoAnswer);
        assert_eq!(refused(ImportsLoad::Known, old), (false, no_answer));
        assert_eq!(refused(ImportsLoad::Loading, None), (true, None));
        assert_eq!(refused(ImportsLoad::Known, None), (false, None));
    }

    #[test]
    fn tags_start_with_the_name_of_an_album_and_empty_for_a_loose_file() {
        let tags = |name, is_album| {
            let shown = FfiImportSong::at(song(name, is_album), 0, Translator(Locale::En));
            (shown.choices.tags.artist, shown.choices.tags.album)
        };
        let album = ("Hollow Pines".into(), Some("Night Garden".into()));
        assert_eq!(tags("Hollow Pines - Night Garden", true), album);
        // The folder above it is the one that is imported, not an artist.
        assert_eq!(
            tags("Low Water.flac", false),
            (String::new(), Some(String::new()))
        );
    }
}
