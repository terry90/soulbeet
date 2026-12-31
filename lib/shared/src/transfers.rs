//! What the Transfers list shows, worked out once for every client: the section a download is in,
//! the line under its name and what may be done with it.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::backends::{self, BackendMeta, Delivery};
use crate::download::{
    batch_album, DownloadProgress, DownloadState, ImportChoice, ImportRefusal, IndexState,
    KeptImport, LibraryCheck, SkipKind,
};
use crate::failure::{Failure, FailureCode, Stage};
use crate::freshness::Freshness;
use crate::search_norm::{canonical_artist_key, canonical_title_key, fold_search_text};

/// The sections of the list, in its order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferSection {
    NeedsSource,
    NeedsMatch,
    /// Imported, but the library does not show it.
    NeedsAttention,
    Failed,
    InProgress,
    Completed,
}

impl TransferSection {
    /// Whether it waits for its listener, which the badges count.
    pub fn needs_attention(self) -> bool {
        !matches!(self, Self::InProgress | Self::Completed)
    }
}

/// What a row of the list offers, in the order of its menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TransferAction {
    PickSource,
    /// The same request once more: the kept import, else what the list itself knows how to repeat.
    TryAgain,
    MatchAgain,
    ChooseMatch,
    /// Opens the match picker where its listener types the tags.
    EditTags,
    CurrentTags,
    /// Looks for the songs that miss once more. It downloads, imports and deletes nothing.
    CheckLibrary,
    /// Stops the songs of an album that still download behind the one it waits for.
    StopDownloads,
    Details,
    RemoveFromList,
    /// Opens the review of a discard. By itself it deletes nothing.
    Discard,
}

/// The button of a row, and what is behind its dots.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TransferOffer {
    pub main: Option<TransferAction>,
    pub menu: Vec<TransferAction>,
}

/// Where one song stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SongStatus {
    NeedsMatch,
    /// Imported, but the library does not show it.
    NeedsAttention,
    Failed,
    Queued,
    /// Its share in percent.
    Downloading(u8),
    /// Behind other imports.
    Waiting,
    /// Being imported.
    Organizing,
    /// Imported, and the library is about to show it.
    Adding,
    InLibrary,
    /// It was there before the download.
    AlreadyInLibrary,
    /// Imported, by a server that does not say whether the library shows it.
    Imported,
    Cancelled,
}

/// Why a download is under Failed, in no more detail than its listener needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferProblem {
    SourceOffline,
    SourceRefused,
    TookTooLong,
    BadFile,
    DiskFull,
    DownloadFailed,
    NotAdded,
    /// Imported, but a step after it failed.
    AddedWithProblem,
    /// The library has it, and the server still keeps the new copy.
    AlreadyOwned,
    /// No source had it.
    NotFound,
}

impl TransferProblem {
    /// What went wrong, from the reason the server gave.
    pub fn of(failure: &Failure) -> Self {
        use FailureCode as Code;
        match (failure.code, failure.stage) {
            (Code::PeerOffline | Code::TransferConnectionFailed, _) => Self::SourceOffline,
            (
                Code::TransferRejectedNotShared
                | Code::TransferRejectedPeerBusy
                | Code::TransferRejectedFailureLimit
                | Code::TransferRejectedOther,
                _,
            )
            | (Code::SourceFileChanged, Stage::Transfer) => Self::SourceRefused,
            (Code::TransferTimedOut | Code::TransferStuckInRemoteQueue, _) => Self::TookTooLong,
            (
                Code::AudioCorrupt
                | Code::AudioSilent
                | Code::AudioTruncated
                | Code::AudioFakeLossless
                | Code::ReplacementDurationMismatch
                | Code::TransferSizeMismatch
                | Code::TransferChecksumMismatch,
                _,
            ) => Self::BadFile,
            (Code::DownloadDiskFull | Code::ImportDiskFull, _) => Self::DiskFull,
            (Code::SourceFileChanged, _) | (_, Stage::Import | Stage::Index) => Self::NotAdded,
            (
                Code::SearchNoResults
                | Code::SearchAllFiltered
                | Code::SearchQueryRejected
                | Code::MetadataNotFound,
                _,
            ) => Self::NotFound,
            _ => Self::DownloadFailed,
        }
    }
}

/// Whether this is why the library does not show a song that was imported.
pub fn misses_in_library(failure: &Failure) -> bool {
    failure.stage == Stage::Index
}

/// Why the server refused what was asked of a download, for clients to say in their own words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferRefusal {
    /// It ended, or another device took care of it.
    MovedOn,
    /// Another import of it is kept by now than the one the choice was made for.
    Changed,
    /// What was downloaded is not there any more, or not as it was.
    FilesGone,
    /// The match picked does not fit.
    MatchUnusable,
    /// The link typed leads to another kind of thing than what is imported.
    LinkUnusable,
    /// What was typed cannot be read.
    InputUnusable,
    /// The source picked is not known any more, so another search has to find one.
    SourceGone,
    Other,
}

impl TransferRefusal {
    /// Reads the details a server sends with its refusal.
    pub fn of(details: &serde_json::Value) -> Self {
        let is_kept = KeptImport::of(details) == Some(KeptImport::Kept);
        match refused_for(details) {
            Some((FailureCode::UnknownHandle, _)) if is_kept => Self::Changed,
            Some((FailureCode::UnknownHandle | FailureCode::WrongJobState, _)) => Self::MovedOn,
            Some((
                FailureCode::ImportFilesGone
                | FailureCode::SourceFileChanged
                | FailureCode::ServerRestarted,
                _,
            )) => Self::FilesGone,
            Some((FailureCode::ImportChoiceInvalid, Stage::Input)) => Self::MatchUnusable,
            Some((FailureCode::InvalidInput, Stage::Input)) => Self::InputUnusable,
            Some((FailureCode::ExpiredHandle, _)) => Self::SourceGone,
            _ => Self::Other,
        }
    }

    /// Reads why a source was refused. The server does not say whether it is the source or the
    /// song that it does not know, and a list that shows the source has the song.
    pub fn of_source(details: &serde_json::Value) -> Self {
        match refused_for(details) {
            Some((FailureCode::UnknownHandle, _)) => Self::SourceGone,
            _ => Self::of(details),
        }
    }

    /// Why `choice` was refused. The server does not say whether it was picked or typed.
    pub fn of_choice(self, choice: &ImportChoice) -> Self {
        match (self, choice) {
            (Self::MatchUnusable, ImportChoice::MusicBrainz(_)) => Self::LinkUnusable,
            _ => self,
        }
    }
}

fn refused_for(details: &serde_json::Value) -> Option<(FailureCode, Stage)> {
    Failure::deserialize(details)
        .or_else(|_| ImportRefusal::deserialize(details).map(|refusal| refusal.failure))
        .map(|failure| (failure.code, failure.stage))
        .ok()
}

/// One part of the line under a download's name. A number is how many songs of an album it is
/// about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferNote {
    Problem(TransferProblem),
    NeedAttention(usize),
    AlreadyIn(usize),
    ImportedSongs(usize),
    StillDownloading(usize),
    AddingSongs(usize),
    Cancelled(usize),
    FailedSongs(usize),
    Downloading(u8),
    /// What was downloaded when the connection went.
    LastUpdate(u8),
    Queued {
        at_source: bool,
        position: Option<u32>,
    },
    Waiting {
        ahead: u32,
    },
    Organizing,
    Adding,
    Imported,
    /// The server is too old to look for the songs that miss.
    CheckNeedsUpdate,
    /// The server does not know the songs that miss any more.
    CheckGone,
    /// Nobody has to do anything: the import runs again by itself then, in Unix seconds.
    TriesAgain {
        at: i64,
    },
}

/// Whether the library can be asked again for the songs of a card that miss.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckOffer {
    Ready,
    /// The server was asked for it, and has not answered.
    Asked,
    /// The server asks the library.
    Running,
    NeedsUpdate,
    Gone,
}

impl CheckOffer {
    /// Whether nothing more can be asked for until it ended.
    pub fn is_on_its_way(self) -> bool {
        matches!(self, Self::Asked | Self::Running)
    }
}

/// How another look at the library ended that did not find every song.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LookEnd {
    NotThere,
    /// The library did not answer.
    NoAnswer,
    /// It answered, but could not be looked through. The details say why.
    Failed,
}

/// What a list saw of the looks at the library since it was opened, by the key of the card.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LooksSeen(HashMap<String, LookSeen>);

#[derive(Debug, Clone, PartialEq, Eq)]
struct LookSeen {
    /// The time of the look before it.
    before: Option<i64>,
    /// Whether the server took it on.
    ran: bool,
    is_over: bool,
    told: Option<LookEnd>,
}

impl LooksSeen {
    /// Notes how the card stands now, and tells how the last look for its songs ended.
    pub fn see(
        &mut self,
        key: &str,
        check: Option<CheckOffer>,
        last_check: Option<i64>,
        cut_short: Option<LookEnd>,
    ) -> Option<LookEnd> {
        // Without a song that misses there is nothing to tell, nor of the next one that does.
        let Some(check) =
            check.filter(|check| *check == CheckOffer::Ready || check.is_on_its_way())
        else {
            self.0.remove(key);
            return None;
        };
        if check.is_on_its_way() {
            let new = LookSeen {
                before: last_check,
                ran: false,
                is_over: false,
                told: None,
            };
            let seen = self.0.entry(key.to_string()).or_insert_with(|| new.clone());
            if seen.is_over {
                let told = seen.told;
                *seen = LookSeen { told, ..new };
            }
            seen.ran |= check == CheckOffer::Running;
            return None;
        }
        let seen = self.0.get_mut(key)?;
        seen.is_over = true;
        if last_check > seen.before {
            seen.told = Some(LookEnd::NotThere);
        } else if seen.ran {
            // Nobody knows how one ended that was lost with the connection.
            seen.told = cut_short.or(seen.told);
        } else if last_check.is_some() {
            // The server did not look, and how the look before it ended is still so.
            seen.told = (seen.told.or(cut_short)).or(Some(LookEnd::NotThere));
        }
        seen.told
    }
}

/// The entries of an open menu: those it was opened with, in their places, each with whether it is
/// `offered` still.
pub fn open_menu(
    opened: &[TransferAction],
    offered: &[TransferAction],
) -> Vec<(TransferAction, bool)> {
    (opened.iter())
        .map(|action| (*action, offered.contains(action)))
        .collect()
}

impl TransferNote {
    /// The note of a list this fresh. Only a share says that it is an old one: the words of the
    /// other states would need another line for that.
    pub fn when(self, freshness: Freshness) -> Self {
        match self {
            Self::Downloading(percent) if !freshness.allows_changes() => Self::LastUpdate(percent),
            note => note,
        }
    }
}

/// The section a row is in by itself.
fn section(row: &DownloadProgress) -> TransferSection {
    if row.is_missed() {
        TransferSection::NeedsAttention
    } else if row.in_flight() || row.is_unconfirmed() {
        TransferSection::InProgress
    } else if row.is_history() {
        TransferSection::Completed
    } else if song_status(row) == SongStatus::NeedsMatch {
        TransferSection::NeedsMatch
    } else {
        TransferSection::Failed
    }
}

pub fn song_status(row: &DownloadProgress) -> SongStatus {
    match row.state {
        DownloadState::Queued => SongStatus::Queued,
        DownloadState::InProgress => SongStatus::Downloading(whole_percent(row.percent)),
        DownloadState::ImportQueued(ahead) if ahead > 0 => SongStatus::Waiting,
        DownloadState::Completed | DownloadState::ImportQueued(_) | DownloadState::Importing => {
            SongStatus::Organizing
        }
        DownloadState::Imported => match row.index {
            Some(IndexState::Waiting) => SongStatus::Adding,
            Some(IndexState::Failed(_)) => SongStatus::NeedsAttention,
            Some(IndexState::Listed) => SongStatus::InLibrary,
            None => SongStatus::Imported,
        },
        DownloadState::ImportSkipped if row.skip == Some(SkipKind::AlreadyInLibrary) => {
            SongStatus::AlreadyInLibrary
        }
        DownloadState::ImportSkipped if row.retryable => SongStatus::NeedsMatch,
        DownloadState::ImportSkipped | DownloadState::Failed(_) => SongStatus::Failed,
        DownloadState::Cancelled => SongStatus::Cancelled,
    }
}

fn whole_percent(percent: f64) -> u8 {
    percent.round().clamp(0.0, 100.0) as u8
}

/// Why a row is under Failed.
pub fn problem(row: &DownloadProgress) -> TransferProblem {
    use TransferProblem as Problem;
    match row.state {
        DownloadState::Imported => return Problem::AddedWithProblem,
        DownloadState::ImportSkipped if row.skip == Some(SkipKind::AlreadyInLibrary) => {
            return Problem::AlreadyOwned
        }
        DownloadState::ImportSkipped => return Problem::NotAdded,
        _ => {}
    }
    match row.failure.as_ref().map(TransferProblem::of) {
        None | Some(Problem::DownloadFailed | Problem::NotFound) if row.retryable => {
            Problem::NotAdded
        }
        None => Problem::DownloadFailed,
        Some(problem) => problem,
    }
}

/// How a song ended.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SongResult<'a> {
    Problem {
        problem: TransferProblem,
        /// In the words of the server, for the details only.
        said: &'a str,
    },
    /// Imported, and the library does not show it.
    NotListed(&'a Failure),
    /// Imported, and waiting for the library to show it.
    WaitingForScan,
    InLibrary,
    Imported,
    Cancelled,
}

fn song_result(row: &DownloadProgress) -> Option<SongResult<'_>> {
    if let Some(failure) = row.last_failure().filter(|_| row.is_missed()) {
        return Some(SongResult::NotListed(failure));
    }
    let said = match (&row.failure, &row.state) {
        (Some(failure), _) => Some(&failure.message),
        (None, DownloadState::Failed(said)) => row.error.as_ref().or(Some(said)),
        (None, _) => row.error.as_ref().filter(|_| !row.in_flight()),
    };
    if let Some(said) = said {
        let problem = problem(row);
        return Some(SongResult::Problem { problem, said });
    }
    match song_status(row) {
        SongStatus::Adding => Some(SongResult::WaitingForScan),
        SongStatus::InLibrary | SongStatus::AlreadyInLibrary => Some(SongResult::InLibrary),
        SongStatus::Imported => Some(SongResult::Imported),
        SongStatus::Cancelled => Some(SongResult::Cancelled),
        _ => None,
    }
}

/// The technical side of a card, which the list itself leaves out.
#[derive(Debug, Clone, PartialEq)]
pub struct TransferDetails {
    pub service: Option<&'static BackendMeta>,
    pub sources: Vec<String>,
    pub size_bytes: u64,
    pub speed_bps: f64,
    pub file: Option<String>,
    pub kept_in: Option<String>,
    pub output: Option<String>,
    pub job_id: Option<String>,
    /// When the library was last looked through for the songs that miss, in Unix seconds.
    pub last_check: Option<i64>,
    /// When its import runs again by itself, in Unix seconds.
    pub tries_again_at: Option<i64>,
}

/// One download on the list: an album, or a song by itself. It is in one section only.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TransferCard {
    pub key: String,
    pub is_album: bool,
    pub title: String,
    pub artist: String,
    /// Its songs, never none.
    pub rows: Vec<DownloadProgress>,
}

impl TransferCard {
    fn new(key: String, mut rows: Vec<DownloadProgress>) -> Self {
        rows.sort_by(|a, b| a.item.cmp(&b.item));
        let is_album = rows.len() > 1;
        let (artist, song) = song_name(&rows[0], is_album);
        let title = if is_album {
            album_title(&rows).unwrap_or(song)
        } else {
            song
        };
        Self {
            key,
            is_album,
            title,
            artist,
            rows,
        }
    }

    /// The first section any of its songs is in.
    pub fn section(&self) -> TransferSection {
        (self.rows.iter().map(section))
            .min()
            .unwrap_or(TransferSection::Completed)
    }

    /// What it offers, the same on every client.
    pub fn offer(&self) -> TransferOffer {
        use TransferAction as Action;
        let section = self.section();
        if !section.needs_attention() {
            return TransferOffer::default();
        }
        if section == TransferSection::NeedsAttention {
            return self.check_offer();
        }
        let (main, mut menu) = match self.importable() {
            Some(_) if section == TransferSection::Failed => (
                Some(Action::TryAgain),
                vec![Action::ChooseMatch, Action::CurrentTags],
            ),
            Some(_) => (
                Some(Action::ChooseMatch),
                vec![Action::MatchAgain, Action::CurrentTags],
            ),
            None if self.removable().is_empty() => (None, vec![]),
            None => (Some(Action::RemoveFromList), vec![]),
        };
        if self.still_downloading() > 0 {
            menu.push(Action::StopDownloads);
        }
        menu.push(Action::Details);
        if self.kept().is_some() {
            menu.push(Action::Discard);
        }
        TransferOffer { main, menu }
    }

    /// The files of the songs that miss are in the library folder, so there is nothing to discard.
    fn check_offer(&self) -> TransferOffer {
        use TransferAction as Action;
        let can_ask =
            (self.check()).is_some_and(|check| check == CheckOffer::Ready || check.is_on_its_way());
        let mut menu = vec![Action::Details];
        if self.still_downloading() > 0 {
            menu.insert(0, Action::StopDownloads);
        } else if !self.rows.iter().any(DownloadProgress::in_flight) && !self.removable().is_empty()
        {
            menu.push(Action::RemoveFromList);
        }
        TransferOffer {
            main: can_ask.then_some(Action::CheckLibrary),
            menu,
        }
    }

    /// What one of its songs offers by itself: only where the button of the card is about others.
    pub fn song_offer(&self, song: &DownloadProgress) -> Vec<TransferAction> {
        use TransferAction as Action;
        match song_status(song) {
            SongStatus::NeedsAttention if self.section() != TransferSection::NeedsAttention => {
                match song.can_check() || song.is_checking() {
                    true => vec![Action::CheckLibrary, Action::Details],
                    false => vec![Action::Details],
                }
            }
            SongStatus::Failed => {
                let kept = (self.rows.iter())
                    .filter(|row| row.keeps_download())
                    .count();
                let mut offer = vec![Action::Details];
                // Songs can share one kept import, which the button of the card asks for.
                if song.keeps_download() && kept == 1 {
                    offer.insert(0, Action::TryAgain);
                }
                if song.can_dismiss() {
                    offer.push(Action::RemoveFromList);
                }
                offer
            }
            _ => vec![],
        }
    }

    /// Whether the library can be asked for its songs that miss. None when none do.
    pub fn check(&self) -> Option<CheckOffer> {
        let missed = || self.rows.iter().filter(|row| row.is_missed());
        missed().next()?;
        Some(if missed().any(DownloadProgress::in_flight) {
            CheckOffer::Running
        } else if missed().any(|row| row.check_sent) {
            CheckOffer::Asked
        } else if missed().any(DownloadProgress::can_check) {
            CheckOffer::Ready
        } else if missed().any(|row| row.library_check == Some(LibraryCheck::Gone)) {
            CheckOffer::Gone
        } else {
            CheckOffer::NeedsUpdate
        })
    }

    /// The items the library can be asked for again.
    pub fn checkable(&self) -> Vec<String> {
        (self.rows.iter().filter(|row| row.can_check()))
            .map(|row| row.item.clone())
            .collect()
    }

    /// How many of its songs were imported and do not show in the library.
    pub fn missing(&self) -> usize {
        self.count(SongStatus::NeedsAttention)
    }

    /// When the first of its kept imports runs again by itself. One that was asked for does not
    /// wait any more.
    pub fn tries_again_at(&self) -> Option<i64> {
        (self.rows.iter().filter(|row| !row.import_sent))
            .filter_map(|row| row.tries_again_at)
            .min()
    }

    /// When the library was last looked through for the songs that miss.
    pub fn last_check(&self) -> Option<i64> {
        (self.rows.iter().filter(|row| row.is_missed()))
            .filter_map(|row| match row.library_check? {
                LibraryCheck::Missed { at } => at,
                LibraryCheck::Again { last } => last,
                LibraryCheck::NotNeeded | LibraryCheck::Gone => None,
            })
            .max()
    }

    /// How a look ended that did not get through the library for the songs that miss.
    pub fn cut_short(&self) -> Option<LookEnd> {
        (self.rows.iter().filter(|row| row.is_missed())).find_map(|row| match &row.index {
            Some(IndexState::Failed(failure)) => match failure.code {
                FailureCode::IndexNotFoundAfterScan | FailureCode::IndexNoScanPossible => None,
                FailureCode::NavidromeUnreachable | FailureCode::NavidromeCircuitOpen => {
                    Some(LookEnd::NoAnswer)
                }
                _ => Some(LookEnd::Failed),
            },
            _ => None,
        })
    }

    /// Whether pressing the row itself opens its details. An album shows its songs instead.
    pub fn opens_details(&self) -> bool {
        !self.is_album && !self.section().needs_attention()
    }

    pub fn details(&self) -> TransferDetails {
        let kept = self.kept();
        let main = kept.unwrap_or(&self.rows[0]);
        let mut sources: Vec<String> = Vec::new();
        for source in self.rows.iter().map(|row| row.source.trim()) {
            if !source.is_empty() && !sources.iter().any(|known| known == source) {
                sources.push(source.to_string());
            }
        }
        TransferDetails {
            service: main.backend.as_deref().and_then(backends::meta),
            sources,
            size_bytes: self.rows.iter().map(|row| row.size).sum(),
            speed_bps: (self.rows.iter())
                .filter(|row| row.state == DownloadState::InProgress)
                .map(|row| row.speed.max(0.0))
                .sum(),
            file: (!self.is_album).then(|| main.item.clone()),
            kept_in: kept.and_then(|row| row.local_path.clone()),
            output: main.import_output.clone(),
            last_check: self.last_check(),
            tries_again_at: self.tries_again_at(),
            job_id: (main.job_id.clone())
                .or_else(|| self.rows.iter().find_map(|row| row.job_id.clone())),
        }
    }

    /// Every different result as `say` words it, with the songs it is about.
    pub fn results<T: PartialEq>(
        &self,
        say: impl Fn(SongResult<'_>) -> T,
    ) -> Vec<(T, Vec<String>)> {
        let mut found: Vec<(T, Vec<String>)> = Vec::new();
        for row in &self.rows {
            let Some(result) = song_result(row).map(&say) else {
                continue;
            };
            let song = self.song_title(row);
            match found.iter_mut().find(|(known, _)| *known == result) {
                Some((_, songs)) => songs.push(song),
                None => found.push((result, vec![song])),
            }
        }
        found
    }

    /// The service of its songs that has lossy files only, if there is one.
    pub fn lossy_service(&self) -> Option<&'static BackendMeta> {
        (self.rows.iter())
            .filter_map(|row| backends::meta(row.backend.as_deref()?))
            .find(|service| service.delivery == Delivery::LossyOnly)
    }

    /// The line under its name, part by part.
    pub fn notes(&self) -> Vec<TransferNote> {
        let tries_again = (self.tries_again_at()).map(|at| TransferNote::TriesAgain { at });
        match self.section() {
            TransferSection::NeedsSource => vec![],
            TransferSection::NeedsMatch => self.counts().into_iter().chain(tries_again).collect(),
            TransferSection::NeedsAttention => {
                let why_not = match self.check() {
                    Some(CheckOffer::NeedsUpdate) => Some(TransferNote::CheckNeedsUpdate),
                    Some(CheckOffer::Gone) => Some(TransferNote::CheckGone),
                    _ => None,
                };
                self.counts().into_iter().chain(why_not).collect()
            }
            TransferSection::Failed => {
                let about = self.problem_row();
                let says_failed = about.is_some_and(|row| song_status(row) == SongStatus::Failed);
                (about.map(problem).map(TransferNote::Problem).into_iter())
                    .chain(tries_again)
                    .chain(self.counts())
                    // The reason tells of this very song already.
                    .filter(|note| !(says_failed && *note == TransferNote::FailedSongs(1)))
                    .collect()
            }
            TransferSection::InProgress => vec![self.progress_note()],
            TransferSection::Completed if self.ending().is_none() => self.counts(),
            TransferSection::Completed => vec![],
        }
    }

    /// The song that says why the card is under Failed. What the button is about comes first. A
    /// song the library has lacks nothing, one that failed does.
    fn problem_row(&self) -> Option<&DownloadProgress> {
        let failed = || (self.rows.iter()).filter(|row| section(row) == TransferSection::Failed);
        (self.importable())
            .or_else(|| failed().find(|row| problem(row) != TransferProblem::AlreadyOwned))
            .or_else(|| failed().next())
    }

    /// The songs of an album, each counted once. Those that wait for a match are what the card
    /// itself is about.
    fn counts(&self) -> Vec<TransferNote> {
        use SongStatus as Song;
        if !self.is_album {
            return vec![];
        }
        let count = |is_counted: fn(SongStatus) -> bool| {
            (self.rows.iter())
                .filter(|row| is_counted(song_status(row)))
                .count()
        };
        let part = |note: fn(usize) -> TransferNote, songs: usize| (songs > 0).then(|| note(songs));
        [
            part(TransferNote::NeedAttention, self.missing()),
            part(
                TransferNote::AlreadyIn,
                count(|song| matches!(song, Song::InLibrary | Song::AlreadyInLibrary)),
            ),
            part(TransferNote::ImportedSongs, self.count(Song::Imported)),
            part(
                TransferNote::StillDownloading,
                count(|song| matches!(song, Song::Queued | Song::Downloading(_))),
            ),
            part(
                TransferNote::AddingSongs,
                count(|song| matches!(song, Song::Waiting | Song::Organizing | Song::Adding)),
            ),
            part(TransferNote::Cancelled, self.count(Song::Cancelled)),
            part(TransferNote::FailedSongs, self.count(Song::Failed)),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    fn progress_note(&self) -> TransferNote {
        let in_state = |state: DownloadState| self.rows.iter().any(|row| row.state == state);
        if in_state(DownloadState::InProgress) {
            return TransferNote::Downloading(self.percent());
        }
        if in_state(DownloadState::Queued) {
            let queued = || (self.rows.iter()).filter(|row| row.state == DownloadState::Queued);
            return TransferNote::Queued {
                at_source: queued().any(|row| row.queued_at_source),
                position: (queued().filter_map(|row| row.queue_position))
                    .filter(|&position| position > 0)
                    .min(),
            };
        }
        if self.count(SongStatus::Organizing) > 0 {
            return TransferNote::Organizing;
        }
        let ahead = |row: &DownloadProgress| match row.state {
            DownloadState::ImportQueued(ahead) => Some(ahead),
            _ => None,
        };
        match self.rows.iter().filter_map(ahead).min() {
            Some(ahead) => TransferNote::Waiting { ahead },
            None if self.count(SongStatus::Adding) > 0 => TransferNote::Adding,
            None => TransferNote::Imported,
        }
    }

    /// How it ended, when that is true of every song. None for one that is not over, or that
    /// ended in more than one way.
    pub fn ending(&self) -> Option<SongStatus> {
        if self.section() != TransferSection::Completed {
            return None;
        }
        let mut endings = self.rows.iter().map(song_status);
        endings.try_fold(song_status(self.rows.first()?), |all, song| {
            use SongStatus::{AlreadyInLibrary, InLibrary};
            match (all, song) {
                (InLibrary, AlreadyInLibrary) | (AlreadyInLibrary, InLibrary) => Some(InLibrary),
                (all, song) => (all == song).then_some(all),
            }
        })
    }

    fn count(&self, status: SongStatus) -> usize {
        (self.rows.iter())
            .filter(|row| song_status(row) == status)
            .count()
    }

    /// How much of it is downloaded, without the songs that were cancelled.
    pub fn percent(&self) -> u8 {
        percent_of(&self.rows)
    }

    /// The songs whose download can still be stopped.
    pub fn stoppable(&self) -> impl Iterator<Item = &DownloadProgress> {
        self.rows.iter().filter(|row| can_stop(row))
    }

    /// How many songs still download behind what the card waits for.
    pub fn still_downloading(&self) -> usize {
        match self.section().needs_attention() {
            true => self.stoppable().count(),
            false => 0,
        }
    }

    /// The song whose kept download another import, or a discard, is asked for.
    pub fn kept(&self) -> Option<&DownloadProgress> {
        (self.importable()).or_else(|| self.rows.iter().find(|row| row.keeps_download()))
    }

    /// The kept song another import can still add. A song the library already has needs none, and
    /// where songs miss, the card itself is about them.
    pub fn importable(&self) -> Option<&DownloadProgress> {
        if self.section() == TransferSection::NeedsAttention {
            return None;
        }
        (self.rows.iter())
            .filter(|row| row.keeps_download() && row.skip != Some(SkipKind::AlreadyInLibrary))
            .min_by_key(|row| section(row))
    }

    /// Whether its import was asked for already, and the server has not answered with a new row.
    pub fn import_sent(&self) -> bool {
        self.importable().is_some_and(|row| row.import_sent)
    }

    /// The items "Remove from list" takes off.
    pub fn removable(&self) -> Vec<String> {
        (self.rows.iter().filter(|row| row.can_dismiss()))
            .map(|row| row.item.clone())
            .collect()
    }

    pub fn song_title(&self, row: &DownloadProgress) -> String {
        song_name(row, self.is_album).1
    }
}

/// Whether the song is still on its way for the first time, which the badges count.
pub fn is_active(row: &DownloadProgress) -> bool {
    row.in_flight() && !row.is_missed()
}

/// How much of `rows` is downloaded, without the songs that were cancelled.
pub(crate) fn percent_of<'a>(rows: impl IntoIterator<Item = &'a DownloadProgress>) -> u8 {
    let shares: Vec<f64> = (rows.into_iter())
        .filter_map(|row| match row.state {
            DownloadState::Cancelled => None,
            DownloadState::Queued | DownloadState::InProgress | DownloadState::Failed(_) => {
                Some(row.percent.clamp(0.0, 100.0))
            }
            _ => Some(100.0),
        })
        .collect();
    whole_percent(shares.iter().sum::<f64>() / shares.len().max(1) as f64)
}

/// Whether the row's download can still be stopped.
pub fn can_stop(row: &DownloadProgress) -> bool {
    matches!(row.state, DownloadState::Queued | DownloadState::InProgress)
}

/// The new row of a song that moved to another source, when `gone` was its row. `known` are the
/// items that are not new.
pub fn moved_row<'a>(
    rows: &'a HashMap<String, DownloadProgress>,
    gone: &DownloadProgress,
    known: &HashSet<String>,
) -> Option<&'a DownloadProgress> {
    let same = |a: &Option<String>, b: &Option<String>| a.is_some() && a == b;
    (rows.values())
        .filter(|row| can_stop(row) && !known.contains(&row.item))
        .find(|row| same(&row.batch_id, &gone.batch_id) || same(&row.job_id, &gone.job_id))
}

/// The list, in its order.
pub fn transfer_cards<'a>(
    rows: impl IntoIterator<Item = &'a DownloadProgress>,
) -> Vec<TransferCard> {
    let mut grouped: BTreeMap<String, Vec<DownloadProgress>> = BTreeMap::new();
    for row in rows {
        let batch = row.batch_id.as_deref().map(str::trim);
        let key = match batch.filter(|id| !id.is_empty()) {
            Some(id) => format!("batch:{id}"),
            None => song_key(row),
        };
        grouped.entry(key).or_default().push(row.clone());
    }
    let mut cards: Vec<TransferCard> = (grouped.into_iter())
        .map(|(key, rows)| TransferCard::new(key, rows))
        .collect();
    cards.sort_by_cached_key(|card| (card.section(), card.title.to_lowercase()));
    cards
}

/// The card with this key, or the song of an album with it as a card of its own.
pub fn find_card(cards: &[TransferCard], key: &str) -> Option<TransferCard> {
    (cards.iter().find(|card| card.key == key).cloned()).or_else(|| {
        (cards.iter().flat_map(|card| &card.rows))
            .find(|row| song_key(row) == key)
            .map(|row| TransferCard::new(key.to_string(), vec![row.clone()]))
    })
}

/// The key of a song by itself.
pub fn song_key(row: &DownloadProgress) -> String {
    format!("item:{}", row.item)
}

/// How many downloads wait for their listener.
pub fn attention_count(cards: &[TransferCard]) -> usize {
    (cards.iter())
        .filter(|card| card.section().needs_attention())
        .count()
}

/// The items "Clear history" takes off: the songs of what is under Completed.
pub fn history_items(cards: &[TransferCard]) -> Vec<String> {
    (cards.iter())
        .filter(|card| card.section() == TransferSection::Completed)
        .flat_map(|card| card.rows.iter().map(|row| row.item.clone()))
        .collect()
}

/// The songs on the list, to find those a catalog names.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ListedSongs(Vec<ListedSong>);

#[derive(Debug, Clone, PartialEq, Eq)]
struct ListedSong {
    status: SongStatus,
    /// What its title can be, since a file name can say more than the title.
    titles: Vec<String>,
    /// Its file name, which can hold the number and the artist too.
    file: String,
    artist: String,
    albums: Vec<String>,
    /// All its names, for an artist that stands somewhere in them.
    named: String,
}

impl ListedSongs {
    pub fn of<'a>(rows: impl IntoIterator<Item = &'a DownloadProgress>) -> Self {
        let rows: Vec<&DownloadProgress> = rows.into_iter().collect();
        let mut batches: HashMap<&str, usize> = HashMap::new();
        for batch in rows.iter().filter_map(|row| row.batch_id.as_deref()) {
            *batches.entry(batch).or_default() += 1;
        }
        let is_alone = |row: &DownloadProgress| {
            (row.batch_id.as_deref()).is_none_or(|batch| batches[batch] == 1)
        };
        Self(
            (rows.into_iter())
                .map(|row| ListedSong::of(row, is_alone(row)))
                .collect(),
        )
    }

    /// Where the download of a song stands. One that was imported and does not show comes first,
    /// since asking for it once more would download it a second time.
    pub fn status(&self, artist: &str, title: &str, album: Option<&str>) -> Option<SongStatus> {
        use SongStatus as Song;
        let rank = |status: &SongStatus| match status {
            Song::NeedsAttention => 0,
            Song::NeedsMatch => 1,
            Song::Queued
            | Song::Downloading(_)
            | Song::Waiting
            | Song::Organizing
            | Song::Adding => 2,
            Song::InLibrary | Song::AlreadyInLibrary => 3,
            Song::Imported => 4,
            Song::Failed | Song::Cancelled => 5,
        };
        let artist = canonical_artist_key(artist);
        let title = canonical_title_key(title);
        // An album called like its song does not tell whose song it is.
        let album = (album.map(canonical_title_key)).filter(|album| *album != title);
        (self.0.iter())
            .filter(|song| song.is_called(&artist, &title))
            .filter(|song| {
                song.is_by(&artist) || album.as_ref().is_some_and(|album| song.is_of(album))
            })
            .map(|song| song.status)
            .min_by_key(rank)
    }

    /// The same for a song that was asked for in Search. While that `is_pending` it says more than
    /// the list does, unless the song is there already. Once it is over the list comes first.
    pub fn status_beside(
        &self,
        (artist, title): (&str, &str),
        album: Option<&str>,
        is_pending: bool,
    ) -> Option<SongStatus> {
        use SongStatus as Song;
        self.status(artist, title, album).filter(|status| {
            let is_there = matches!(
                status,
                Song::NeedsAttention | Song::NeedsMatch | Song::Imported
            );
            !is_pending || is_there
        })
    }

    /// Whether songs of an album were imported and do not show. `songs` are the artists and titles
    /// of its songs, as far as they are known.
    pub fn misses_songs_of<'s>(
        &self,
        artist: &str,
        album: &str,
        songs: impl IntoIterator<Item = (&'s str, &'s str)>,
    ) -> bool {
        let by = canonical_artist_key(artist);
        let called = canonical_title_key(album);
        let missed = SongStatus::NeedsAttention;
        (self.0.iter()).any(|song| song.status == missed && song.is_of(&called) && song.is_by(&by))
            || (songs.into_iter())
                .any(|(artist, title)| self.status(artist, title, Some(album)) == Some(missed))
    }
}

impl ListedSong {
    fn of(row: &DownloadProgress, is_alone: bool) -> Self {
        let (artist, title) = song_name(row, true);
        let last = (title.rsplit_once(" - ")).map(|(_, last)| strip_track_number(last, true));
        let by_itself = song_name(row, false).1;
        let label = row.batch_label.as_deref().unwrap_or_default();
        let folder = album_folder(row).map(|folder| canonical_title_key(&folder));
        let file = canonical_title_key(file_stem(row));
        // A song asked for by itself is called as its label says, not as an album is.
        let asked = (label.split_once(" - ").filter(|_| is_alone))
            .map(|(_, title)| title)
            .filter(|title| {
                let title = canonical_title_key(title);
                let is_album = (folder.as_ref()).is_some_and(|folder| has_words(folder, &title));
                !is_album || has_words(&file, &title)
            });
        let titles = ([Some(title.as_str()), Some(&by_itself), last, asked]
            .into_iter()
            .flatten())
        .map(canonical_title_key)
        .collect();
        Self {
            status: song_status(row),
            titles,
            file,
            artist: canonical_artist_key(&artist),
            albums: ([Some(canonical_title_key(batch_album(label))), folder].into_iter())
                .flatten()
                .collect(),
            named: fold_search_text(&format!("{} {label}", row.item.replace('\\', "/"))),
        }
    }

    /// Whether it can have this title, which its file can have behind its number and its artist.
    fn is_called(&self, artist: &str, title: &str) -> bool {
        let in_front = || {
            let words = self.file.strip_suffix(title)?;
            (words.is_empty() || words.ends_with(' ')).then(|| words.split_whitespace().collect())
        };
        let is_by = |words: Vec<&str>| {
            let first = words.iter().take_while(|word| is_track_number(word));
            let last = words.iter().rev().take_while(|word| is_track_number(word));
            let (first, last) = (first.count(), words.len() - last.count());
            // A disc and a track, unlike the 7 of "02 7 Years".
            let is_place = words.is_sorted_by_key(|number| number.len());
            // A number can belong to the artist, as in "Maroon 5".
            (first == words.len() && is_place)
                || (0..=first).any(|from| {
                    (last..=words.len())
                        .filter_map(|to| words.get(from..to))
                        .any(|by| canonical_artist_key(&by.join(" ")) == artist)
                })
        };
        !title.is_empty()
            && (self.titles.iter().any(|name| name == title) || in_front().is_some_and(is_by))
    }

    /// Whether it can be by this artist. A song that names nobody is told by its title alone.
    fn is_by(&self, artist: &str) -> bool {
        self.artist.is_empty() || has_words(&self.named, artist) || has_words(artist, &self.artist)
    }

    fn is_of(&self, album: &String) -> bool {
        !album.is_empty() && self.albums.contains(album)
    }
}

fn has_words(text: &str, words: &str) -> bool {
    !words.is_empty() && format!(" {text} ").contains(&format!(" {words} "))
}

/// A number, or one with the side of a record, as in "A3".
fn is_track_number(word: &str) -> bool {
    let digits = word.trim_start_matches(|c: char| ('a'..='h').contains(&c));
    let is_number = !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit());
    is_number
        && match word.len() - digits.len() {
            0 => digits.len() <= 3,
            1 => digits.len() <= 2,
            _ => false,
        }
}

fn album_title(rows: &[DownloadProgress]) -> Option<String> {
    let label = |row: &DownloadProgress| {
        let album = batch_album(row.batch_label.as_deref()?);
        (!album.is_empty()).then(|| album.to_string())
    };
    (rows.iter().find_map(label)).or_else(|| album_folder(&rows[0]))
}

fn album_folder(row: &DownloadProgress) -> Option<String> {
    path_parts(&row.item).into_iter().rev().nth(1)
}

fn path_parts(item: &str) -> Vec<String> {
    (item.split(['/', '\\']).map(str::trim))
        .filter(|part| !part.is_empty())
        .map(str::to_string)
        .collect()
}

/// The artist, which may be empty, and the title of a row's song, from its batch and file name.
/// Only `in_album` is a bare number in front of the title, as in "7 Years", its track number.
pub fn song_name(row: &DownloadProgress, in_album: bool) -> (String, String) {
    let parts = path_parts(&row.item);
    let labelled = (row.batch_label.as_deref())
        .and_then(|label| label.split_once(" - "))
        .map(|(artist, _)| artist.trim())
        .filter(|artist| !artist.is_empty());
    let stem = file_stem(row);
    let from_item = || match row.backend.as_deref() {
        // Its files are named "Artist - Title".
        Some(crate::ytdlp::BACKEND_ID) => stem.split_once(" - ").map(|(artist, _)| artist),
        // The folder is an id of theirs.
        Some(crate::gdstudio::BACKEND_ID | crate::archive::BACKEND_ID) => None,
        _ => match parts.len() {
            0 | 1 => None,
            2 => parts.first().map(String::as_str),
            n => parts.get(n - 3).map(String::as_str),
        },
    };
    let artist = labelled.or_else(from_item).unwrap_or_default().to_string();
    let title = strip_track_number(stem, in_album);
    let title = (title.strip_prefix(artist.as_str()))
        .and_then(|rest| rest.strip_prefix(" - "))
        .map(str::trim)
        .filter(|rest| !artist.is_empty() && !rest.is_empty())
        .unwrap_or(title);
    let title = if title.is_empty() {
        file_name(row)
    } else {
        title
    };
    (artist, title.to_string())
}

fn file_name(row: &DownloadProgress) -> &str {
    (row.item.rsplit(['/', '\\']).map(str::trim))
        .find(|part| !part.is_empty())
        .unwrap_or(row.item.trim())
}

/// The name of its file, without what the kind of the file and the source put behind it.
fn file_stem(row: &DownloadProgress) -> &str {
    strip_source_id(
        row.backend.as_deref(),
        strip_audio_extension(file_name(row)),
    )
}

pub(crate) fn strip_audio_extension(name: &str) -> &str {
    const EXTENSIONS: [&str; 14] = [
        "flac", "mp3", "m4a", "opus", "ogg", "oga", "wav", "aiff", "aif", "alac", "aac", "wma",
        "wv", "ape",
    ];
    match name.rsplit_once('.') {
        Some((stem, extension))
            if !stem.is_empty()
                && (EXTENSIONS.iter()).any(|known| extension.eq_ignore_ascii_case(known)) =>
        {
            stem
        }
        _ => name,
    }
}

/// These services end the names of their files with their own id for the song, as in "Title [id]".
fn strip_source_id<'a>(backend: Option<&str>, stem: &'a str) -> &'a str {
    if !matches!(
        backend,
        Some(crate::ytdlp::BACKEND_ID | crate::gdstudio::BACKEND_ID)
    ) {
        return stem;
    }
    (stem.strip_suffix(']'))
        .and_then(|rest| rest.rsplit_once(" ["))
        .map(|(title, _)| title)
        .filter(|title| !title.is_empty())
        .unwrap_or(stem)
}

pub(crate) fn strip_track_number(stem: &str, in_album: bool) -> &str {
    let stem = stem.trim();
    let rest = stem.trim_start_matches(|c: char| c.is_ascii_digit());
    let digits = stem.len() - rest.len();
    if !(1..=3).contains(&digits) {
        return stem;
    }
    let bare = (in_album || stem.starts_with('0')).then_some(" ");
    ([" - ", ". ", " _ ", "-", "."].into_iter().chain(bare))
        .find_map(|separator| rest.strip_prefix(separator))
        .map(str::trim)
        .filter(|title| !title.is_empty())
        .unwrap_or(stem)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::failure::{Failure, RetryAdvice};
    use DownloadState as State;

    fn song(item: &str, state: State) -> DownloadProgress {
        DownloadProgress::queued(item.into(), "peer".into(), item.into(), 100).with_state(state)
    }

    fn track(item: &str, state: State) -> DownloadProgress {
        song(item, state).with_batch("b1".into(), "Hollow Pines - Night Garden".into())
    }

    fn kept(row: DownloadProgress) -> DownloadProgress {
        DownloadProgress {
            retryable: true,
            ..row
        }
    }

    fn failure(code: FailureCode, stage: Stage) -> Failure {
        Failure::new(code, stage, RetryAdvice::SameSourceLater, "raw words")
    }

    fn missed(row: DownloadProgress) -> DownloadProgress {
        DownloadProgress {
            index: Some(IndexState::Failed(failure(
                FailureCode::IndexNotFoundAfterScan,
                Stage::Index,
            ))),
            ..row
        }
    }

    fn owned(row: DownloadProgress) -> DownloadProgress {
        DownloadProgress {
            skip: Some(SkipKind::AlreadyInLibrary),
            ..row
        }
    }

    fn card(rows: &[DownloadProgress]) -> TransferCard {
        let mut cards = transfer_cards(rows);
        assert_eq!(cards.len(), 1, "{cards:?}");
        cards.remove(0)
    }

    /// Missed, on a server that can look again.
    fn checkable(row: DownloadProgress, at: i64) -> DownloadProgress {
        DownloadProgress {
            library_check: Some(LibraryCheck::Missed { at: Some(at) }),
            job_id: Some("j1".into()),
            ..missed(row)
        }
    }

    fn listed(item: &str) -> DownloadProgress {
        DownloadProgress {
            index: Some(IndexState::Listed),
            ..track(item, State::Imported)
        }
    }

    fn placed(row: DownloadProgress) -> (TransferSection, Option<TransferNote>) {
        let card = card(&[row]);
        let notes = card.notes();
        assert!(notes.len() < 2, "{notes:?}");
        (card.section(), notes.first().copied())
    }

    #[test]
    fn a_song_a_catalog_names_is_found_among_the_downloads() {
        let status = |rows: &[DownloadProgress], artist: &str, title: &str, album| {
            ListedSongs::of(rows).status(artist, title, album)
        };
        let imported = |item: &str| missed(song(item, State::Imported));
        let is_missed = Some(SongStatus::NeedsAttention);
        for item in [
            r"music\Hollow Pines\Night Garden\07 - Tin Roof.flac",
            r"Hollow Pines\Night Garden (Deluxe)\Hollow Pines - Night Garden - 07 - Tin Roof.mp3",
            r"shared\Hollow Pines - Tin Roof (Remastered 2009).flac",
            r"Night Garden\07. Tin Roof.flac",
            "Tin Roof.flac",
        ] {
            let rows = [imported(item)];
            let album = Some("Night Garden");
            assert_eq!(
                status(&rows, "Hollow Pines", "Tin Roof", album),
                is_missed,
                "{item}"
            );
            assert_eq!(status(&rows, "Hollow Pines", "Roof", album), None, "{item}");
            assert_eq!(
                status(&rows, "Hollow Pines", "Tin Roof (Live)", album),
                None,
                "{item}"
            );
        }
        // Neither the artist nor the album fits, and an album called like the song tells nothing.
        let other = [imported("Fen Orchard/Early Demos/07 - Tin Roof.flac")];
        assert_eq!(status(&other, "Hollow Pines", "Tin Roof", None), None);
        let single = [DownloadProgress {
            batch_label: Some("Tin Roof".into()),
            ..imported("Fen Orchard/Early Demos/07 - Tin Roof.flac")
        }];
        assert_eq!(
            status(&single, "Hollow Pines", "Tin Roof", Some("Tin Roof")),
            None
        );
        assert_eq!(status(&single, "Hollow Pines", "", None), None);
    }

    #[test]
    fn a_song_is_found_whatever_its_file_is_called() {
        const FILES: [&str; 9] = [
            "music/Kowloon - Come Over (2021)/03 - Wake Up.flac",
            "dl/Kowloon-Come_Over-WEB-2021-GRP/03-kowloon-wake_up.flac",
            "dl/Kowloon - Come Over/03. Kowloon - Wake Up.flac",
            "dl/Kowloon/Come Over/A3 Wake Up.flac",
            "dl/Kowloon/Come Over/1-03 Wake Up.flac",
            "dl/Kowloon/Come Over/1-03 - Wake Up.flac",
            "dl/Kowloon/Come Over/Kowloon_-_Wake_Up.flac",
            "dl/Kowloon/Come Over/(03) [Kowloon] Wake Up.flac",
            "Kowloon - Wake Up (Official Video) [abcdef].opus",
        ];
        let row = |item: &str, label: &str| {
            let row = missed(song(item, State::Imported)).with_batch("b3".into(), label.into());
            match item.ends_with(".opus") {
                true => row.with_backend(crate::ytdlp::BACKEND_ID),
                false => row,
            }
        };
        let is_listed = |rows: &[DownloadProgress], artist: &str, title: &str| {
            let song = ListedSongs::of(rows).status(artist, title, Some("Come Over"));
            song == Some(SongStatus::NeedsAttention)
        };
        for file in FILES {
            // Of an album, the label says what the album is called.
            let of_album = (!file.ends_with(".opus")).then_some("Kowloon - Come Over");
            for label in ["Kowloon - Wake Up"].into_iter().chain(of_album) {
                let rows = [row(file, label)];
                assert!(is_listed(&rows, "Kowloon", "Wake Up"), "{file}, {label}");
                assert!(!is_listed(&rows, "Kowloon", "Up"), "{file}, {label}");
                assert!(!is_listed(&rows, "Kowloon", "Wake Up (Live)"), "{file}");
                assert!(!is_listed(&rows, "Kowloon", "Come Over"), "{file}, {label}");
            }
        }
        // The label of a song asked for by itself names it where its file does not.
        let both = ["track", "other"]
            .map(|name| row(&format!("dl/0a1b2c3d/{name}.flac"), "Kowloon - Wake Up"));
        assert!(is_listed(&both[..1], "Kowloon", "Wake Up"));
        assert!(!is_listed(&both[..1], "Kowloon", "Rain"));
        assert!(!is_listed(&both, "Kowloon", "Wake Up"));
        // Its folder is called like it, and its file says more than the title.
        for file in [
            "Kowloon - Wake Up (Single)/01 - Wake Up feat. Mira.flac",
            "Kowloon-Wake_Up-SINGLE-WEB-2021-GRP/01-kowloon-wake_up-grp.mp3",
            "Kowloon - Wake Up/01 - Wake Up - Kowloon.mp3",
            "Kowloon - Wake Up/Kowloon - Wake Up [FLAC].flac",
            "Kowloon - Wake Up/Kowloon - Wake Up (24bit-96kHz).flac",
        ] {
            let rows = [row(file, "Kowloon - Wake Up")];
            assert!(is_listed(&rows, "Kowloon", "Wake Up"), "{file}");
            assert!(!is_listed(&rows, "Kowloon", "Wake Up (Live)"), "{file}");
        }
        // One song of an album is not the one the album is called like.
        let rain = row(
            "dl/Kowloon - Wake Up (2021)/04 - Rain.flac",
            "Kowloon - Wake Up",
        );
        assert!(!is_listed(&[rain], "Kowloon", "Wake Up"));
    }

    #[test]
    fn a_number_belongs_to_the_artist_or_the_title_before_it_is_a_track_number() {
        let is_listed = |file: &str, artist: &str, title: &str| {
            let row = missed(song(&format!("dl/{file}"), State::Imported))
                .with_batch("b3".into(), format!("{artist} - Some Album"));
            ListedSongs::of([&row]).status(artist, title, None).is_some()
        };
        for (file, artist, title) in [
            ("02-maroon_5-this_love.flac", "Maroon 5", "This Love"),
            ("05-50_cent-in_da_club.mp3", "50 Cent", "In da Club"),
            ("01-blink-182-dumpweed.mp3", "blink-182", "Dumpweed"),
            ("Sum 41 - 08 - Pieces.mp3", "Sum 41", "Pieces"),
            ("03 - Kowloon feat. Mira - Wake Up.flac", "Kowloon", "Wake Up"),
            ("01-07 Kowloon - Wake Up.flac", "Kowloon", "Wake Up"),
            ("02 - 7 Years.flac", "Lukas Graham", "7 Years"),
        ] {
            assert!(is_listed(file, artist, title), "{file}");
        }
        for (file, artist, title) in [
            ("02 - 7 Years.flac", "Lukas Graham", "Years"),
            ("03 - Wake Up (Live).flac", "Kowloon", "Wake Up"),
            ("03 - Wake Up (Mira Remix).flac", "Kowloon", "Wake Up"),
            ("03 - Kowloon - Dont Wake Up.flac", "Kowloon", "Wake Up"),
            ("07 - Interlude 2.flac", "Kowloon", "Interlude"),
            ("07 - Interlude 2.flac", "Kowloon", "2"),
        ] {
            assert!(!is_listed(file, artist, title), "{file}");
        }
    }

    #[test]
    fn a_song_that_does_not_show_counts_before_every_other_copy_of_it() {
        let names = ("Hollow Pines", "Tin Roof");
        let status =
            |rows: &[DownloadProgress]| ListedSongs::of(rows).status(names.0, names.1, None);
        let copy =
            |folder: &str, state| song(&format!("Hollow Pines/{folder}/Tin Roof.flac"), state);
        let shown = DownloadProgress {
            index: Some(IndexState::Listed),
            ..copy("b", State::Imported)
        };
        let mut rows = vec![copy("a", State::Failed("no".into()))];
        for (row, expected) in [
            (copy("c", State::Imported), SongStatus::Imported),
            (shown, SongStatus::InLibrary),
            (copy("d", State::Importing), SongStatus::Organizing),
            (
                missed(copy("e", State::Imported)),
                SongStatus::NeedsAttention,
            ),
        ] {
            rows.push(row);
            assert_eq!(status(&rows), Some(expected));
        }
    }

    #[test]
    fn the_list_comes_before_a_request_that_is_over_and_after_one_that_is_pending() {
        let beside = |row: DownloadProgress, is_pending| {
            let song = ("Hollow Pines", "Tin Roof");
            ListedSongs::of([&row]).status_beside(song, None, is_pending)
        };
        let file = "Hollow Pines/a/Tin Roof.flac";
        let found = listed(file);
        assert_eq!(beside(found.clone(), false), Some(SongStatus::InLibrary));
        assert_eq!(beside(found, true), None);
        let imported = song(file, State::Imported);
        for (row, status) in [
            (missed(imported.clone()), SongStatus::NeedsAttention),
            (imported, SongStatus::Imported),
        ] {
            assert_eq!(beside(row.clone(), true), Some(status));
            assert_eq!(beside(row, false), Some(status));
        }
    }

    #[test]
    fn an_album_misses_the_songs_that_do_not_show() {
        let misses =
            |rows: &[DownloadProgress], artist: &str, album: &str, songs: &[(&str, &str)]| {
                ListedSongs::of(rows).misses_songs_of(artist, album, songs.iter().copied())
            };
        let rows = [
            track("x/01 - Night Swim.flac", State::Imported),
            missed(track("x/02 - Tin Roof.flac", State::Imported)),
        ];
        assert!(misses(&rows, "Hollow Pines", "Night Garden (Deluxe)", &[]));
        assert!(!misses(&rows[..1], "Hollow Pines", "Night Garden", &[]));
        assert!(!misses(&rows, "Hollow Pines", "Day Garden", &[]));
        // The song came by itself, and the album it stands on would bring it a second time.
        let alone = [missed(song("p/Tin Roof.flac", State::Imported))
            .with_batch("b2".into(), "Hollow Pines - Tin Roof".into())];
        assert!(!misses(&alone, "Hollow Pines", "Day Garden", &[]));
        assert!(misses(
            &alone,
            "Hollow Pines",
            "Day Garden",
            &[("Hollow Pines", "Tin Roof")]
        ));
    }

    #[test]
    fn every_ending_is_in_one_section_and_says_why() {
        use TransferNote::*;
        use TransferSection::*;
        let skipped = || song("a.flac", State::ImportSkipped);
        let imported = |index| DownloadProgress {
            index,
            ..song("a.flac", State::Imported)
        };
        for (row, section, note) in [
            (kept(skipped()), NeedsMatch, None),
            (skipped(), Failed, Some(Problem(TransferProblem::NotAdded))),
            (owned(skipped()), Completed, None),
            (
                kept(owned(skipped())),
                Failed,
                Some(Problem(TransferProblem::AlreadyOwned)),
            ),
            (imported(None), InProgress, Some(Imported)),
            (
                DownloadProgress {
                    library_check: Some(LibraryCheck::NotNeeded),
                    ..imported(None)
                },
                Completed,
                None,
            ),
            (imported(Some(IndexState::Listed)), Completed, None),
            (
                imported(Some(IndexState::Waiting)),
                InProgress,
                Some(Adding),
            ),
            (checkable(imported(None), 1), NeedsAttention, None),
            (
                missed(imported(None)),
                NeedsAttention,
                Some(CheckNeedsUpdate),
            ),
            (
                DownloadProgress {
                    library_check: Some(LibraryCheck::Gone),
                    ..checkable(imported(None), 1)
                },
                NeedsAttention,
                Some(CheckGone),
            ),
            (
                imported(Some(IndexState::Listed))
                    .with_failure(failure(FailureCode::RetagFailed, Stage::Retag)),
                Failed,
                Some(Problem(TransferProblem::AddedWithProblem)),
            ),
            (song("a.flac", State::Cancelled), Completed, None),
            (
                song("a.flac", State::ImportQueued(2)),
                InProgress,
                Some(Waiting { ahead: 2 }),
            ),
            (
                song("a.flac", State::ImportQueued(0)),
                InProgress,
                Some(Organizing),
            ),
            (
                song("a.flac", State::Completed),
                InProgress,
                Some(Organizing),
            ),
            (
                song("a.flac", State::Importing),
                InProgress,
                Some(Organizing),
            ),
        ] {
            assert_eq!(placed(row.clone()), (section, note), "{row:?}");
        }
    }

    #[test]
    fn a_failure_reads_as_a_plain_reason() {
        for (code, stage, problem) in [
            (
                FailureCode::PeerOffline,
                Stage::Transfer,
                TransferProblem::SourceOffline,
            ),
            (
                FailureCode::TransferRejectedNotShared,
                Stage::Transfer,
                TransferProblem::SourceRefused,
            ),
            (
                FailureCode::TransferTimedOut,
                Stage::Transfer,
                TransferProblem::TookTooLong,
            ),
            (
                FailureCode::AudioCorrupt,
                Stage::Verify,
                TransferProblem::BadFile,
            ),
            (
                FailureCode::DownloadDiskFull,
                Stage::Transfer,
                TransferProblem::DiskFull,
            ),
            (
                FailureCode::TransferAborted,
                Stage::Transfer,
                TransferProblem::DownloadFailed,
            ),
            (
                FailureCode::ImportBeetsFailed,
                Stage::Import,
                TransferProblem::NotAdded,
            ),
            (
                FailureCode::SourceFileChanged,
                Stage::Transfer,
                TransferProblem::SourceRefused,
            ),
            (
                FailureCode::SearchNoResults,
                Stage::SourceSearch,
                TransferProblem::NotFound,
            ),
            // The files changed here, after the source sent them.
            (
                FailureCode::SourceFileChanged,
                Stage::Verify,
                TransferProblem::NotAdded,
            ),
        ] {
            let row = song("a.flac", State::Queued).failed_with(failure(code, stage));
            assert_eq!(
                placed(row).1,
                Some(TransferNote::Problem(problem)),
                "{code:?}"
            );
        }
        // An older server gives no code.
        let failed = song("a.flac", State::Failed("raw words".into()));
        assert_eq!(
            placed(failed.clone()).1,
            Some(TransferNote::Problem(TransferProblem::DownloadFailed))
        );
        assert_eq!(
            placed(kept(failed)).1,
            Some(TransferNote::Problem(TransferProblem::NotAdded))
        );
    }

    #[test]
    fn an_album_is_one_card_in_the_first_section_that_fits() {
        let mut rows = vec![
            listed("01 Cold Frame.flac"),
            owned(track("02 Greenhouse Radio.flac", State::ImportSkipped)),
        ];
        assert_eq!(card(&rows).section(), TransferSection::Completed);
        rows.push(DownloadProgress {
            percent: 40.0,
            ..track("03 Moth Lantern.flac", State::InProgress)
        });
        let moving = card(&rows);
        assert_eq!(moving.section(), TransferSection::InProgress);
        assert_eq!(moving.notes(), [TransferNote::Downloading(80)]);
        rows.push(track("04 Wisteria.flac", State::Failed("offline".into())));
        assert_eq!(card(&rows).section(), TransferSection::Failed);
        rows.push(kept(track("05 Low Sun.flac", State::ImportSkipped)));
        let waiting = card(&rows);
        assert_eq!(waiting.section(), TransferSection::NeedsMatch);
        assert_eq!(
            waiting.notes(),
            [
                TransferNote::AlreadyIn(2),
                TransferNote::StillDownloading(1),
                TransferNote::FailedSongs(1)
            ]
        );
        assert_eq!(waiting.kept().unwrap().item, "05 Low Sun.flac");
        assert_eq!(waiting.removable(), ["04 Wisteria.flac"]);
        assert_eq!(
            (waiting.title.as_str(), waiting.artist.as_str()),
            ("Night Garden", "Hollow Pines")
        );
        assert!(history_items(&[waiting]).is_empty());
    }

    #[test]
    fn another_import_is_offered_only_for_a_song_the_library_lacks() {
        let waiting = kept(track("01.flac", State::ImportSkipped));
        let had_before = kept(owned(track("02.flac", State::ImportSkipped)));
        let both = card(&[waiting, had_before.clone()]);
        assert_eq!(both.importable().unwrap().item, "01.flac");
        let owned_only = card(&[had_before]);
        assert_eq!(owned_only.importable(), None);
        assert_eq!(owned_only.kept().unwrap().item, "02.flac");
    }

    #[test]
    fn an_import_that_runs_again_by_itself_says_when_and_moves_nowhere() {
        let refused = failure(FailureCode::ImportLookupFailed, Stage::Import);
        let waiting = |tries_again_at| DownloadProgress {
            tries_again_at,
            ..kept(song("a", State::Queued)).failed_with(refused.clone())
        };
        let not_added = TransferNote::Problem(TransferProblem::NotAdded);

        let waits = card(&[waiting(Some(90))]);
        let given_up = card(&[waiting(None)]);
        assert_eq!(waits.section(), given_up.section());
        assert_eq!(waits.offer(), given_up.offer());
        assert_eq!(given_up.notes(), [not_added]);
        assert_eq!(waits.notes(), [not_added, TransferNote::TriesAgain { at: 90 }]);
        assert_eq!(waits.details().tries_again_at, Some(90));

        let mut asked = waiting(Some(90));
        asked.import_sent = true;
        assert_eq!(card(&[asked]).tries_again_at(), None);
    }

    #[test]
    fn a_song_the_library_has_hides_no_failed_song_of_its_album() {
        let had_before = kept(owned(track("01 Owned.flac", State::ImportSkipped)));
        let lost = track("02 Lost.flac", State::Queued);
        let not_added = failure(FailureCode::ImportBeetsFailed, Stage::Import);
        let offline = failure(FailureCode::PeerOffline, Stage::Transfer);

        let import = card(&[
            had_before.clone(),
            kept(lost.clone().failed_with(not_added)),
        ]);
        assert_eq!(import.importable().unwrap().item, "02 Lost.flac");
        assert_eq!(import.kept().unwrap().item, "02 Lost.flac");
        assert_eq!(
            import.notes()[0],
            TransferNote::Problem(TransferProblem::NotAdded)
        );

        let download = card(&[had_before, lost.failed_with(offline)]);
        assert_eq!(download.importable(), None);
        assert_eq!(download.kept().unwrap().item, "01 Owned.flac");
        assert_eq!(
            download.notes(),
            [
                TransferNote::Problem(TransferProblem::SourceOffline),
                TransferNote::AlreadyIn(1),
            ]
        );
    }

    #[test]
    fn a_failed_album_counts_its_failed_songs_once_there_are_more_than_the_reason_is_about() {
        let failed = |name: &str| track(name, State::Failed("timed out".into()));
        let coming = track("9.flac", State::InProgress);
        let reason = TransferNote::Problem(TransferProblem::DownloadFailed);
        assert_eq!(
            card(&[failed("1.flac"), coming.clone()]).notes(),
            [reason, TransferNote::StillDownloading(1)]
        );
        assert_eq!(
            card(&[failed("1.flac"), failed("2.flac"), coming]).notes(),
            [
                reason,
                TransferNote::StillDownloading(1),
                TransferNote::FailedSongs(2)
            ]
        );
    }

    #[test]
    fn a_failed_song_is_counted_beside_a_reason_that_is_about_another_one() {
        let retag = failure(FailureCode::RetagFailed, Stage::Retag);
        let album = card(&[
            listed("1.flac").with_failure(retag),
            track("2.flac", State::Failed("timed out".into())),
        ]);
        assert_eq!(
            album.notes(),
            [
                TransferNote::Problem(TransferProblem::AddedWithProblem),
                TransferNote::AlreadyIn(1),
                TransferNote::FailedSongs(1)
            ]
        );
    }

    #[test]
    fn the_reason_of_a_failed_album_is_about_what_its_button_tries_again() {
        let offline = failure(FailureCode::PeerOffline, Stage::Transfer);
        let not_added = failure(FailureCode::ImportBeetsFailed, Stage::Import);
        let album = card(&[
            track("01 Offline.flac", State::Queued).failed_with(offline),
            kept(track("02 Kept.flac", State::Queued).failed_with(not_added)),
        ]);
        assert_eq!(album.importable().unwrap().item, "02 Kept.flac");
        assert_eq!(
            album.notes()[0],
            TransferNote::Problem(TransferProblem::NotAdded)
        );
    }

    #[test]
    fn a_card_that_waits_says_how_much_still_downloads() {
        let coming = [
            track("02.flac", State::InProgress),
            track("03.flac", State::Queued),
            track("04.flac", State::Importing),
        ];
        let with = |first: DownloadProgress| {
            let card = card(&[&[first], &coming[..]].concat());
            (card.section(), card.still_downloading())
        };
        let failed = track("01.flac", State::Failed("offline".into()));
        assert_eq!(with(failed), (TransferSection::Failed, 2));
        let undecided = kept(track("01.flac", State::ImportSkipped));
        assert_eq!(with(undecided), (TransferSection::NeedsMatch, 2));
        let missing = checkable(track("01.flac", State::Imported), 1);
        assert_eq!(with(missing), (TransferSection::NeedsAttention, 2));
        let done = listed("01.flac");
        assert_eq!(with(done), (TransferSection::InProgress, 0));
    }

    #[test]
    fn a_refusal_is_read_from_a_failure_with_or_without_what_is_kept() {
        use TransferRefusal::*;
        for (code, stage, reason) in [
            (FailureCode::UnknownHandle, Stage::Input, MovedOn),
            (FailureCode::ImportFilesGone, Stage::Import, FilesGone),
            (FailureCode::SourceFileChanged, Stage::Verify, FilesGone),
            (
                FailureCode::ImportChoiceInvalid,
                Stage::Input,
                MatchUnusable,
            ),
            (FailureCode::InvalidInput, Stage::Input, InputUnusable),
            (FailureCode::ExpiredHandle, Stage::Input, SourceGone),
            (FailureCode::WrongJobState, Stage::Input, MovedOn),
            (FailureCode::ImportChoiceInvalid, Stage::Import, Other),
            (FailureCode::BackendUnreachable, Stage::Transfer, Other),
        ] {
            let failure = failure(code, stage);
            let alone = serde_json::to_value(&failure).unwrap();
            assert_eq!(TransferRefusal::of(&alone), reason, "{code:?}");
            let with = |kept| {
                let failure = failure.clone();
                serde_json::to_value(ImportRefusal { failure, kept }).unwrap()
            };
            assert_eq!(
                TransferRefusal::of(&with(KeptImport::Gone)),
                reason,
                "{code:?}"
            );
            // What is not known any more is the choice, where something else is kept.
            let beside_another = match code {
                FailureCode::UnknownHandle => Changed,
                _ => reason,
            };
            let kept = with(KeptImport::Kept);
            assert_eq!(TransferRefusal::of(&kept), beside_another, "{code:?}");
        }
        let link = ImportChoice::MusicBrainz("a link to an artist".into());
        assert_eq!(MatchUnusable.of_choice(&link), LinkUnusable);
        assert_eq!(MatchUnusable.of_choice(&ImportChoice::Auto), MatchUnusable);
        assert_eq!(FilesGone.of_choice(&link), FilesGone);
        let unknown = serde_json::json!({ "code": "from_a_newer_server" });
        assert_eq!(TransferRefusal::of(&unknown), Other);
    }

    #[test]
    fn a_source_that_is_not_known_any_more_asks_for_another_search() {
        for (code, reason) in [
            (FailureCode::UnknownHandle, TransferRefusal::SourceGone),
            (FailureCode::ExpiredHandle, TransferRefusal::SourceGone),
            // Another device took one already, so another search would load the song twice.
            (FailureCode::WrongJobState, TransferRefusal::MovedOn),
            (FailureCode::BackendUnreachable, TransferRefusal::Other),
        ] {
            let details = serde_json::to_value(failure(code, Stage::Input)).unwrap();
            assert_eq!(TransferRefusal::of_source(&details), reason, "{code:?}");
        }
    }

    #[test]
    fn a_failed_song_taken_off_its_album_leaves_it_finished() {
        let rows = [
            listed("01.flac"),
            track("02.flac", State::Failed("offline".into())),
        ];
        assert_eq!(attention_count(&transfer_cards(&rows)), 1);
        let mut panel = (rows.iter())
            .map(|row| (row.item.clone(), row.clone()))
            .collect();
        let removable = card(&rows).removable();
        assert_eq!(crate::download::dismiss_rows(&mut panel, &removable), 1);
        let left = transfer_cards(panel.values());
        assert_eq!(attention_count(&left), 0);
        assert_eq!(left[0].section(), TransferSection::Completed);
        assert_eq!(history_items(&left), ["01.flac"]);
    }

    #[test]
    fn a_card_offers_what_is_left_to_do_and_deleting_only_while_files_are_kept() {
        use TransferAction::*;
        let failed = || State::Failed("timed out".into());
        let undecided = kept(track("01.flac", State::ImportSkipped));
        let cases = [
            (
                vec![undecided.clone()],
                Some(ChooseMatch),
                vec![MatchAgain, CurrentTags, Details, Discard],
            ),
            (
                vec![kept(track("01.flac", failed()))],
                Some(TryAgain),
                vec![ChooseMatch, CurrentTags, Details, Discard],
            ),
            (
                vec![undecided, track("02.flac", State::InProgress)],
                Some(ChooseMatch),
                vec![MatchAgain, CurrentTags, StopDownloads, Details, Discard],
            ),
            (
                vec![track("01.flac", failed())],
                Some(RemoveFromList),
                vec![Details],
            ),
            (
                vec![checkable(track("01.flac", State::Imported), 1)],
                Some(CheckLibrary),
                vec![Details, RemoveFromList],
            ),
            (
                vec![missed(track("01.flac", State::Imported))],
                None,
                vec![Details, RemoveFromList],
            ),
            (
                vec![
                    checkable(track("01.flac", State::Imported), 1),
                    track("02.flac", State::InProgress),
                ],
                Some(CheckLibrary),
                vec![StopDownloads, Details],
            ),
            (
                vec![kept(owned(track("01.flac", State::ImportSkipped)))],
                None,
                vec![Details, Discard],
            ),
            (vec![track("01.flac", State::InProgress)], None, vec![]),
            (vec![track("01.flac", State::Imported)], None, vec![]),
        ];
        for (rows, main, menu) in cases {
            let offer = card(&rows).offer();
            assert!(offer.menu.is_sorted(), "{:?}", offer.menu);
            assert_eq!(offer, TransferOffer { main, menu }, "{rows:?}");
        }
    }

    #[test]
    fn a_download_from_a_service_with_lossy_files_only_is_known() {
        let from = |backend: &str| DownloadProgress {
            backend: Some(backend.into()),
            ..track(backend, State::Imported)
        };
        let peer = from(crate::slskd::BACKEND_ID);
        assert_eq!(card(std::slice::from_ref(&peer)).lossy_service(), None);
        let service = card(&[peer, from(crate::ytdlp::BACKEND_ID)]).lossy_service();
        assert_eq!(service.unwrap().name, "YouTube Music");
    }

    #[test]
    fn the_list_is_ordered_by_section_then_name() {
        let rows = [
            song("cancelled.flac", State::Cancelled),
            song("moving.flac", State::Queued),
            checkable(song("missing.flac", State::Imported), 1),
            song("failed.flac", State::Failed("offline".into())),
            kept(song("Undecided.flac", State::ImportSkipped)),
            kept(song("another undecided.flac", State::ImportSkipped)),
        ];
        let cards = transfer_cards(&rows);
        let titles: Vec<&str> = cards.iter().map(|card| card.title.as_str()).collect();
        assert_eq!(
            titles,
            [
                "another undecided",
                "Undecided",
                "missing",
                "failed",
                "moving",
                "cancelled"
            ]
        );
        assert!(TransferSection::NeedsSource < TransferSection::NeedsMatch);
        assert!(TransferSection::NeedsSource.needs_attention());
        assert_eq!(attention_count(&cards), 4);
    }

    #[test]
    fn the_line_of_an_album_on_its_way() {
        let queued = |item: &str, position| DownloadProgress {
            queued_at_source: true,
            queue_position: position,
            ..track(item, State::Queued)
        };
        let rows = [queued("1.flac", Some(5)), queued("2.flac", Some(3))];
        assert_eq!(
            card(&rows).notes(),
            [TransferNote::Queued {
                at_source: true,
                position: Some(3)
            }]
        );
        assert_eq!(card(&rows).stoppable().count(), 2);
        let rows = [
            track("1.flac", State::ImportQueued(4)),
            track("2.flac", State::ImportQueued(2)),
            track("3.flac", State::Cancelled),
        ];
        assert_eq!(card(&rows).notes(), [TransferNote::Waiting { ahead: 2 }]);
        assert_eq!(card(&rows).stoppable().count(), 0);
        let organizing = [&rows[..], &[track("4.flac", State::Importing)]].concat();
        assert_eq!(card(&organizing).notes(), [TransferNote::Organizing]);
    }

    #[test]
    fn a_finished_album_says_only_what_is_true_of_every_song() {
        let had = || owned(track("0.flac", State::ImportSkipped));
        let cancelled = || track("9.flac", State::Cancelled);
        let unlisted = |item: &str| DownloadProgress {
            library_check: Some(LibraryCheck::NotNeeded),
            ..track(item, State::Imported)
        };
        for (rows, ending, notes) in [
            (vec![listed("1.flac")], Some(SongStatus::InLibrary), vec![]),
            (vec![had()], Some(SongStatus::AlreadyInLibrary), vec![]),
            (
                vec![had(), listed("1.flac")],
                Some(SongStatus::InLibrary),
                vec![],
            ),
            (
                vec![unlisted("1.flac"), unlisted("2.flac")],
                Some(SongStatus::Imported),
                vec![],
            ),
            (vec![cancelled()], Some(SongStatus::Cancelled), vec![]),
            (
                vec![had(), listed("1.flac"), cancelled()],
                None,
                vec![TransferNote::AlreadyIn(2), TransferNote::Cancelled(1)],
            ),
            (
                vec![unlisted("1.flac"), cancelled()],
                None,
                vec![TransferNote::ImportedSongs(1), TransferNote::Cancelled(1)],
            ),
        ] {
            let card = card(&rows);
            assert_eq!(card.section(), TransferSection::Completed);
            assert_eq!((card.ending(), card.notes()), (ending, notes), "{rows:?}");
        }
        assert_eq!(
            card(&[
                cancelled(),
                listed("1.flac"),
                track("2.flac", State::Queued)
            ])
            .ending(),
            None
        );
    }

    #[test]
    fn an_imported_song_is_in_the_library_only_once_the_library_shows_it() {
        let imported = |index, library_check| DownloadProgress {
            index,
            library_check,
            ..song("a.flac", State::Imported)
        };
        for (row, status) in [
            (imported(None, None), SongStatus::Imported),
            (
                imported(None, Some(LibraryCheck::NotNeeded)),
                SongStatus::Imported,
            ),
            (
                imported(Some(IndexState::Waiting), None),
                SongStatus::Adding,
            ),
            (
                imported(Some(IndexState::Listed), None),
                SongStatus::InLibrary,
            ),
            (missed(imported(None, None)), SongStatus::NeedsAttention),
            (
                owned(song("a.flac", State::ImportSkipped)),
                SongStatus::AlreadyInLibrary,
            ),
        ] {
            assert_eq!(song_status(&row), status, "{row:?}");
        }
    }

    #[test]
    fn an_album_counts_every_song_once_and_misses_come_first() {
        let rows = [
            checkable(track("1.flac", State::Imported), 1),
            listed("2.flac"),
            owned(track("3.flac", State::ImportSkipped)),
            track("4.flac", State::InProgress),
            track("5.flac", State::Queued),
            DownloadProgress {
                index: Some(IndexState::Waiting),
                ..track("6.flac", State::Imported)
            },
            track("7.flac", State::Cancelled),
            track("8.flac", State::Failed("offline".into())),
        ];
        let album = card(&rows);
        assert_eq!(album.section(), TransferSection::NeedsAttention);
        assert_eq!(
            album.notes(),
            [
                TransferNote::NeedAttention(1),
                TransferNote::AlreadyIn(2),
                TransferNote::StillDownloading(2),
                TransferNote::AddingSongs(1),
                TransferNote::Cancelled(1),
                TransferNote::FailedSongs(1),
            ]
        );
        assert_eq!(album.missing(), 1);
        assert_eq!(attention_count(&[album]), 1);
        assert_eq!(rows.iter().filter(|row| is_active(row)).count(), 3);
    }

    #[test]
    fn a_missing_song_is_never_offered_for_deleting_or_another_import() {
        use TransferAction::*;
        let missing = kept(checkable(track("1.flac", State::Imported), 1));
        let unconfirmed = kept(track("2.flac", State::Imported));
        for rows in [
            vec![missing.clone()],
            vec![unconfirmed.clone()],
            vec![missing, unconfirmed, listed("3.flac")],
        ] {
            let card = card(&rows);
            assert_eq!((card.kept(), card.importable()), (None, None));
            assert!(!card.offer().menu.contains(&Discard));
            assert!(history_items(&[card]).is_empty());
        }

        // A song that failed beside it goes on with its own import, from its own dots.
        let failed = kept(track("4.flac", State::Failed("beets exited".into())));
        let sent = DownloadProgress {
            import_sent: true,
            ..failed
        };
        let card = card(&[checkable(track("1.flac", State::Imported), 1), sent]);
        assert_eq!((card.importable(), card.import_sent()), (None, false));
        assert_eq!(card.song_offer(&card.rows[1]), [TryAgain, Details]);
    }

    #[test]
    fn a_repeated_check_keeps_its_place_until_it_is_answered() {
        let row = |library_check| DownloadProgress {
            library_check: Some(library_check),
            ..checkable(song("a.flac", State::Imported), 5)
        };
        let again = card(&[row(LibraryCheck::Again { last: Some(5) })]);
        assert_eq!(again.section(), TransferSection::NeedsAttention);
        assert_eq!(again.check(), Some(CheckOffer::Running));
        assert_eq!(again.offer().main, Some(TransferAction::CheckLibrary));
        assert_eq!(again.offer().menu, [TransferAction::Details]);
        assert!(again.checkable().is_empty());
        assert!(!is_active(&again.rows[0]));

        let sent = DownloadProgress {
            check_sent: true,
            ..again.rows[0].clone()
        };
        assert_eq!(card(&[sent]).check(), Some(CheckOffer::Running));
        let sent = card(&[DownloadProgress {
            check_sent: true,
            ..row(LibraryCheck::Missed { at: Some(5) })
        }]);
        assert_eq!(sent.check(), Some(CheckOffer::Asked));
        assert_eq!(sent.offer(), again.offer());

        let back = card(&[row(LibraryCheck::Missed { at: Some(9) })]);
        assert_eq!(back.check(), Some(CheckOffer::Ready));
        assert_eq!(back.checkable(), ["a.flac"]);
        assert_eq!(back.details().last_check, Some(9));
        assert_eq!(
            card(&[row(LibraryCheck::Gone)]).check(),
            Some(CheckOffer::Gone)
        );
    }

    #[test]
    fn a_list_tells_how_the_looks_it_saw_ended_until_the_next_one() {
        use CheckOffer::*;
        let mut seen = LooksSeen::default();
        let mut see = |check, last| seen.see("a", Some(check), last, None);
        // It ended before the list was opened.
        assert_eq!(see(Ready, Some(3)), None);
        assert_eq!(see(Asked, Some(3)), None);
        assert_eq!(see(Running, Some(3)), None);
        // The first of two imports of an album ended.
        assert_eq!(see(Running, Some(8)), None);
        assert_eq!(see(Ready, Some(8)), Some(LookEnd::NotThere));
        assert_eq!(see(Ready, Some(8)), Some(LookEnd::NotThere));
        // The server did not look so soon again, or the request did not get through, which has a
        // reason of its own.
        assert_eq!(see(Asked, Some(8)), None);
        assert_eq!(see(Ready, Some(8)), Some(LookEnd::NotThere));
        // It ended before the list was drawn again.
        assert_eq!(see(Asked, Some(8)), None);
        assert_eq!(see(Ready, Some(10)), Some(LookEnd::NotThere));

        // Another device asked, and the library did not answer.
        let no_answer = Some(LookEnd::NoAnswer);
        assert_eq!(seen.see("a", Some(Running), Some(10), None), None);
        let ended = seen.see("a", Some(Ready), Some(10), no_answer);
        assert_eq!(ended, no_answer);
        assert_eq!(seen.see("a", Some(Running), Some(10), no_answer), None);
        let ended = seen.see("a", Some(Ready), Some(11), None);
        assert_eq!(ended, Some(LookEnd::NotThere));
        assert_eq!(seen.see("b", Some(Ready), Some(9), no_answer), None);

        // It was found, and missed for the first time after another download.
        assert_eq!(seen.see("a", None, None, None), None);
        assert_eq!(seen.see("a", Some(Ready), Some(20), None), None);
        // How this one ended was lost with the connection.
        assert_eq!(seen.see("a", Some(Running), Some(20), None), None);
        assert_eq!(seen.see("a", Some(Ready), Some(20), None), None);

        // The list was opened a moment after a look, so the server did not look so soon again.
        for (cut_short, end) in [(None, Some(LookEnd::NotThere)), (no_answer, no_answer)] {
            let mut seen = LooksSeen::default();
            let mut see = |check| seen.see("a", Some(check), Some(3), cut_short);
            assert_eq!([see(Ready), see(Asked), see(Ready)], [None, None, end]);
        }
        // It was never looked for, and the request did not get through.
        let mut seen = LooksSeen::default();
        let mut see = |check| seen.see("a", Some(check), None, None);
        assert_eq!([see(Ready), see(Asked), see(Ready)], [None; 3]);
    }

    #[test]
    fn a_look_that_did_not_get_through_the_library_says_whether_it_answered() {
        for (code, end) in [
            (FailureCode::IndexNotFoundAfterScan, None),
            (FailureCode::IndexNoScanPossible, None),
            (FailureCode::NavidromeUnreachable, Some(LookEnd::NoAnswer)),
            (FailureCode::NavidromeCircuitOpen, Some(LookEnd::NoAnswer)),
            (FailureCode::NavidromeAuthFailed, Some(LookEnd::Failed)),
            (FailureCode::ScanFailed, Some(LookEnd::Failed)),
        ] {
            let why = Failure::new(code, Stage::Index, RetryAdvice::SameSourceLater, "");
            let missed = DownloadProgress {
                index: Some(IndexState::Failed(why)),
                ..track("1.flac", State::Imported)
            };
            assert_eq!(card(&[missed]).cut_short(), end, "{code:?}");
        }
    }

    #[test]
    fn a_song_of_an_album_is_found_by_its_own_key() {
        let failed = track("2.flac", State::Failed("offline".into()));
        let cards = transfer_cards(&[listed("1.flac"), failed.clone()]);
        let song = find_card(&cards, &song_key(&failed)).unwrap();
        assert!(!song.is_album);
        assert_eq!(song.rows, [failed]);
        assert_eq!(song.removable(), ["2.flac"]);
        assert_eq!(find_card(&cards, &cards[0].key), Some(cards[0].clone()));
        assert_eq!(find_card(&cards, "item:gone"), None);
    }

    #[test]
    fn one_button_asks_for_every_song_that_can_be_looked_for() {
        let gone = DownloadProgress {
            library_check: Some(LibraryCheck::Gone),
            ..checkable(track("3.flac", State::Imported), 1)
        };
        let album = card(&[
            checkable(track("1.flac", State::Imported), 4),
            checkable(track("2.flac", State::Imported), 7),
            gone,
            track("4.flac", State::Failed("offline".into())),
        ]);
        assert_eq!(album.check(), Some(CheckOffer::Ready));
        assert_eq!(album.checkable(), ["1.flac", "2.flac"]);
        assert_eq!(album.missing(), 3);
        assert_eq!(album.details().last_check, Some(7));
        assert_eq!(album.removable(), ["1.flac", "2.flac", "3.flac", "4.flac"]);
        assert_eq!(
            album.notes(),
            [TransferNote::NeedAttention(3), TransferNote::FailedSongs(1)]
        );
    }

    #[test]
    fn a_song_in_another_kind_of_trouble_than_its_album_has_its_own_way_out() {
        use TransferAction::*;
        let missing = checkable(track("1.flac", State::Imported), 1);
        let failed = track("2.flac", State::Failed("offline".into()));
        let undecided = kept(track("3.flac", State::ImportSkipped));
        let offered = |rows: &[DownloadProgress]| {
            let card = card(rows);
            let songs = card.rows.iter().map(|row| card.song_offer(row)).collect();
            (card.section(), songs)
        };
        assert_eq!(
            offered(&[missing.clone(), failed.clone(), listed("4.flac")]),
            (
                TransferSection::NeedsAttention,
                vec![vec![], vec![Details, RemoveFromList], vec![]]
            )
        );
        assert_eq!(
            offered(&[missing.clone(), kept(failed.clone())]).1,
            [vec![], vec![TryAgain, Details]]
        );
        assert_eq!(
            offered(&[missing.clone(), failed, undecided.clone()]),
            (
                TransferSection::NeedsMatch,
                vec![
                    vec![CheckLibrary, Details],
                    vec![Details, RemoveFromList],
                    vec![]
                ]
            )
        );
        // Nothing to press where the server cannot look.
        let old = DownloadProgress {
            library_check: None,
            ..missing
        };
        assert_eq!(offered(&[old, undecided]).1[0], [Details]);
    }

    #[test]
    fn names_are_read_without_numbers_folders_and_extensions() {
        let name = |item: &str, in_album| song_name(&song(item, State::Queued), in_album);
        for (item, in_album, artist, title) in [
            (
                "Music\\FLAC\\Static Harbor\\Glass Atlas\\03 - Undertow.flac",
                false,
                "Static Harbor",
                "Undertow",
            ),
            (
                "Marrow Choir/Vesper Bells.MP3",
                false,
                "Marrow Choir",
                "Vesper Bells",
            ),
            (
                "Marrow Choir/Marrow Choir - Vesper Bells.mp3",
                false,
                "Marrow Choir",
                "Vesper Bells",
            ),
            ("7 Years.flac", false, "", "7 Years"),
            ("7 Years.flac", true, "", "Years"),
            ("01 Cold Frame.flac", false, "", "Cold Frame"),
            ("1999.flac", false, "", "1999"),
            ("St. Elsewhere", false, "", "St. Elsewhere"),
        ] {
            assert_eq!(
                name(item, in_album),
                (artist.to_string(), title.to_string()),
                "{item}"
            );
        }
    }

    #[test]
    fn what_a_service_adds_to_a_file_name_is_not_shown() {
        let name = |item: &str, backend: &str| {
            let mut row = song(item, State::Queued);
            row.backend = Some(backend.to_string());
            let (artist, title) = song_name(&row, true);
            format!("{artist} / {title}")
        };
        let netease = "1903015120/01 - Dot Dash [1903015120].mp3";
        assert_eq!(name(netease, crate::gdstudio::BACKEND_ID), " / Dot Dash");
        let youtube = "Orchid Telegraph - Dot Dash (Live) [e2eMorse-01].opus";
        assert_eq!(
            name(youtube, crate::ytdlp::BACKEND_ID),
            "Orchid Telegraph / Dot Dash (Live)"
        );
        let archive = "wireless-orchards-1999/02 - Dot Dash.flac";
        assert_eq!(name(archive, crate::archive::BACKEND_ID), " / Dot Dash");
        let shared = "Music/Static Harbor/Glass Atlas/03 - Undertow [Remaster].flac";
        assert_eq!(
            name(shared, crate::slskd::BACKEND_ID),
            "Static Harbor / Undertow [Remaster]"
        );
    }
}
