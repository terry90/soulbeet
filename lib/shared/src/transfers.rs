//! What the Transfers list shows, worked out once for every client: the section a download is in,
//! the line under its name and what may be done with it.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::backends::{self, BackendMeta, Delivery};
use crate::download::{
    batch_album, DownloadProgress, DownloadState, ImportChoice, ImportRefusal, IndexState, SkipKind,
};
use crate::failure::{Failure, FailureCode, Stage};

/// The sections of the list, in its order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferSection {
    NeedsSource,
    NeedsMatch,
    Failed,
    InProgress,
    Completed,
}

impl TransferSection {
    /// Whether it waits for its listener, which the badges count.
    pub fn needs_attention(self) -> bool {
        matches!(self, Self::NeedsSource | Self::NeedsMatch | Self::Failed)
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
    CurrentTags,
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
    Failed,
    Queued,
    /// Its share in percent.
    Downloading(u8),
    /// Behind other imports.
    Waiting,
    Adding,
    InLibrary,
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
    /// Imported, but the library does not list it.
    NotListed,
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

/// Why the server refused what was asked of a download, for clients to say in their own words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferRefusal {
    /// It ended, or another device took care of it.
    MovedOn,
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
        match refused_for(details) {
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

/// The line under a download's name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferNote {
    /// How many songs of an album the library already has.
    AlreadyIn(usize),
    Problem(TransferProblem),
    Downloading(u8),
    Queued {
        at_source: bool,
        position: Option<u32>,
    },
    Waiting {
        ahead: u32,
    },
    Adding,
    /// How many songs of a finished album were cancelled.
    Cancelled(usize),
}

/// The section a row is in by itself.
fn section(row: &DownloadProgress) -> TransferSection {
    if row.in_flight() {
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
        DownloadState::ImportQueued(_) => SongStatus::Waiting,
        DownloadState::Completed | DownloadState::Importing => SongStatus::Adding,
        DownloadState::Imported => match row.index {
            Some(IndexState::Waiting) => SongStatus::Adding,
            Some(IndexState::Failed(_)) => SongStatus::Failed,
            Some(IndexState::Listed) | None => SongStatus::InLibrary,
        },
        DownloadState::ImportSkipped if row.skip == Some(SkipKind::AlreadyInLibrary) => {
            SongStatus::InLibrary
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
        DownloadState::Imported if matches!(row.index, Some(IndexState::Failed(_))) => {
            return Problem::NotListed
        }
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
    InLibrary,
    Cancelled,
}

fn song_result(row: &DownloadProgress) -> Option<SongResult<'_>> {
    let failure = match &row.index {
        Some(IndexState::Failed(failure)) => Some(failure),
        _ => row.failure.as_ref(),
    };
    let said = match (failure, &row.state) {
        (Some(failure), _) => Some(&failure.message),
        (None, DownloadState::Failed(said)) => row.error.as_ref().or(Some(said)),
        (None, _) => row.error.as_ref().filter(|_| !row.in_flight()),
    };
    if let Some(said) = said {
        let problem = problem(row);
        return Some(SongResult::Problem { problem, said });
    }
    match song_status(row) {
        SongStatus::InLibrary => Some(SongResult::InLibrary),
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

    pub fn note(&self) -> Option<TransferNote> {
        match self.section() {
            TransferSection::NeedsSource => None,
            TransferSection::NeedsMatch => match self.count(SongStatus::InLibrary) {
                0 => None,
                n => Some(TransferNote::AlreadyIn(n)),
            },
            TransferSection::Failed => {
                let problems = || {
                    (self.rows.iter())
                        .filter(|row| section(row) == TransferSection::Failed)
                        .map(problem)
                };
                // What the button is about comes first. A song the library has lacks nothing, one
                // that failed does.
                (self.importable().map(problem))
                    .or_else(|| problems().find(|p| *p != TransferProblem::AlreadyOwned))
                    .or_else(|| problems().next())
                    .map(TransferNote::Problem)
            }
            TransferSection::InProgress => Some(self.progress_note()),
            TransferSection::Completed => match self.count(SongStatus::Cancelled) {
                n if n == 0 || n == self.rows.len() => None,
                n => Some(TransferNote::Cancelled(n)),
            },
        }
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
        let ahead = |row: &DownloadProgress| match row.state {
            DownloadState::ImportQueued(ahead) => Some(ahead),
            _ => None,
        };
        match self.rows.iter().filter_map(ahead).min() {
            Some(ahead) if ahead > 0 => TransferNote::Waiting { ahead },
            _ => TransferNote::Adding,
        }
    }

    fn count(&self, status: SongStatus) -> usize {
        (self.rows.iter())
            .filter(|row| song_status(row) == status)
            .count()
    }

    /// How much of it is downloaded, without the songs that were cancelled.
    pub fn percent(&self) -> u8 {
        let shares: Vec<f64> = (self.rows.iter())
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

    /// The kept song another import can still add. A song the library already has needs none.
    pub fn importable(&self) -> Option<&DownloadProgress> {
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

    /// Whether every song of it was cancelled.
    pub fn is_cancelled(&self) -> bool {
        self.count(SongStatus::Cancelled) == self.rows.len()
    }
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
            None => format!("item:{}", row.item),
        };
        grouped.entry(key).or_default().push(row.clone());
    }
    let mut cards: Vec<TransferCard> = (grouped.into_iter())
        .map(|(key, rows)| TransferCard::new(key, rows))
        .collect();
    cards.sort_by_cached_key(|card| (card.section(), card.title.to_lowercase()));
    cards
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

fn album_title(rows: &[DownloadProgress]) -> Option<String> {
    let label = |row: &DownloadProgress| {
        let album = batch_album(row.batch_label.as_deref()?);
        (!album.is_empty()).then(|| album.to_string())
    };
    let folder = || path_parts(&rows[0].item).into_iter().rev().nth(1);
    rows.iter().find_map(label).or_else(folder)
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
    let file = parts.last().map_or(row.item.trim(), String::as_str);
    let labelled = (row.batch_label.as_deref())
        .and_then(|label| label.split_once(" - "))
        .map(|(artist, _)| artist.trim())
        .filter(|artist| !artist.is_empty());
    let backend = row.backend.as_deref();
    let stem = strip_source_id(backend, strip_audio_extension(file));
    let from_item = || match backend {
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
    let title = if title.is_empty() { file } else { title };
    (artist, title.to_string())
}

fn strip_audio_extension(name: &str) -> &str {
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

fn strip_track_number(stem: &str, in_album: bool) -> &str {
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

    fn placed(row: DownloadProgress) -> (TransferSection, Option<TransferNote>) {
        let card = card(&[row]);
        (card.section(), card.note())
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
            (imported(None), Completed, None),
            (imported(Some(IndexState::Listed)), Completed, None),
            (
                imported(Some(IndexState::Waiting)),
                InProgress,
                Some(Adding),
            ),
            (
                missed(imported(None)),
                Failed,
                Some(Problem(TransferProblem::NotListed)),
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
                Some(Adding),
            ),
            (song("a.flac", State::Completed), InProgress, Some(Adding)),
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
            track("01 Cold Frame.flac", State::Imported),
            owned(track("02 Greenhouse Radio.flac", State::ImportSkipped)),
        ];
        assert_eq!(card(&rows).section(), TransferSection::Completed);
        rows.push(DownloadProgress {
            percent: 40.0,
            ..track("03 Moth Lantern.flac", State::InProgress)
        });
        let moving = card(&rows);
        assert_eq!(moving.section(), TransferSection::InProgress);
        assert_eq!(moving.note(), Some(TransferNote::Downloading(80)));
        rows.push(track("04 Wisteria.flac", State::Failed("offline".into())));
        assert_eq!(card(&rows).section(), TransferSection::Failed);
        rows.push(kept(track("05 Low Sun.flac", State::ImportSkipped)));
        let waiting = card(&rows);
        assert_eq!(waiting.section(), TransferSection::NeedsMatch);
        assert_eq!(waiting.note(), Some(TransferNote::AlreadyIn(2)));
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
            import.note(),
            Some(TransferNote::Problem(TransferProblem::NotAdded))
        );

        let download = card(&[had_before, lost.failed_with(offline)]);
        assert_eq!(download.importable(), None);
        assert_eq!(download.kept().unwrap().item, "01 Owned.flac");
        assert_eq!(
            download.note(),
            Some(TransferNote::Problem(TransferProblem::SourceOffline))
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
            album.note(),
            Some(TransferNote::Problem(TransferProblem::NotAdded))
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
        let done = track("01.flac", State::Imported);
        assert_eq!(with(done), (TransferSection::InProgress, 0));
    }

    #[test]
    fn a_refusal_is_read_from_a_failure_with_or_without_what_is_kept() {
        use crate::download::KeptImport;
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
            let kept = KeptImport::Kept;
            let import = serde_json::to_value(ImportRefusal { failure, kept }).unwrap();
            assert_eq!(TransferRefusal::of(&import), reason, "{code:?}");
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
            track("01.flac", State::Imported),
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
                vec![missed(track("01.flac", State::Imported))],
                Some(RemoveFromList),
                vec![Details],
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
            song("done.flac", State::Imported),
            song("moving.flac", State::Queued),
            song("failed.flac", State::Failed("offline".into())),
            kept(song("Undecided.flac", State::ImportSkipped)),
            kept(song("another undecided.flac", State::ImportSkipped)),
        ];
        let cards = transfer_cards(&rows);
        let titles: Vec<&str> = cards.iter().map(|card| card.title.as_str()).collect();
        assert_eq!(
            titles,
            ["another undecided", "Undecided", "failed", "moving", "done"]
        );
        assert!(TransferSection::NeedsSource < TransferSection::NeedsMatch);
        assert!(TransferSection::NeedsSource.needs_attention());
        assert_eq!(attention_count(&cards), 3);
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
            card(&rows).note(),
            Some(TransferNote::Queued {
                at_source: true,
                position: Some(3)
            })
        );
        assert_eq!(card(&rows).stoppable().count(), 2);
        let rows = [
            track("1.flac", State::ImportQueued(4)),
            track("2.flac", State::ImportQueued(2)),
            track("3.flac", State::Cancelled),
        ];
        assert_eq!(card(&rows).note(), Some(TransferNote::Waiting { ahead: 2 }));
        assert_eq!(card(&rows).stoppable().count(), 0);
        let rows = [
            track("1.flac", State::Imported),
            track("2.flac", State::Cancelled),
        ];
        assert_eq!(card(&rows).note(), Some(TransferNote::Cancelled(1)));
        assert!(!card(&rows).is_cancelled());
        assert!(card(&rows[1..]).is_cancelled());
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
