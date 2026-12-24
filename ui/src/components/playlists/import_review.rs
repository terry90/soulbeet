//! What a playlist review knows: the songs behind a link, which are picked, what keeps the
//! import from starting and what became of it. [`use_playlist_review`] makes one, the parts in
//! `review_view` show it.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};

use dioxus::core::spawn_forever;
use dioxus::prelude::*;
use futures::channel::oneshot;
use shared::playlist_import::{
    CommitPlaylistImportRequest, CommitPlaylistImportResponse, CommitPlaylistImportTrack,
    ImportMatchStatus, ImportOutcome, ImportOutcomeStatus, ImportPreviewTrack, ImportRefusal,
    PlaylistImportPreview, PlaylistImportTarget, RetryPlaylistImportRequest,
    RetryPlaylistImportTrack,
};

use super::import_calls::{ImportEnd, ImportFailure, ImportService};
use super::kept_import::KeptImport;
use crate::components::simple::{use_press_place, PressPlace};

/// What the review shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewStage {
    /// The link is being read. Grey rows hold the place of its songs.
    Reading,
    Choosing,
    Importing,
    /// What became of the songs.
    Result,
    /// The songs that could not start.
    Refused,
    Retrying,
}

/// What has to change before the import can start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Blocker {
    Offline,
    LibraryUnchecked,
    Folder,
    Name,
    NameTaken,
    NoSongs,
}

/// What the picked songs mean. Each song counts once.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Totals {
    pub in_library: usize,
    pub to_download: usize,
    /// Songs with a similar version in the library, to look at before importing.
    pub to_check: usize,
    /// Songs the library did not answer for.
    pub unchecked: usize,
}

pub(super) fn totals_of(tracks: &[ImportPreviewTrack], chosen: &HashSet<usize>) -> Totals {
    let mut totals = Totals::default();
    for track in tracks.iter().filter(|t| chosen.contains(&t.index)) {
        match track.match_status {
            _ if track.lookup_failed => totals.unchecked += 1,
            ImportMatchStatus::InLibrary => totals.in_library += 1,
            ImportMatchStatus::Fuzzy => totals.to_check += 1,
            ImportMatchStatus::Missing => totals.to_download += 1,
        }
    }
    totals
}

/// The picks for `new`, the songs of the same link read again: what was left out of `old` stays
/// out, a song that was not there before is picked. The second time a song is listed is its own.
fn carry_picks(
    old: &[ImportPreviewTrack],
    chosen: &HashSet<usize>,
    new: &[ImportPreviewTrack],
) -> HashSet<usize> {
    fn each_time(tracks: &[ImportPreviewTrack]) -> Vec<((&str, &str, usize), usize)> {
        let mut seen: HashMap<(&str, &str), usize> = HashMap::new();
        (tracks.iter())
            .map(|t| {
                let times = seen.entry((&t.artist, &t.title)).or_default();
                *times += 1;
                ((t.artist.as_str(), t.title.as_str(), *times), t.index)
            })
            .collect()
    }
    let left_out: HashSet<_> = (each_time(old).into_iter())
        .filter(|(_, index)| !chosen.contains(index))
        .map(|(song, _)| song)
        .collect();
    (each_time(new).into_iter())
        .filter(|(song, _)| !left_out.contains(song))
        .map(|(_, index)| index)
        .collect()
}

fn submitted(track: &ImportPreviewTrack) -> CommitPlaylistImportTrack {
    CommitPlaylistImportTrack {
        artist: track.artist.clone(),
        title: track.title.clone(),
        album: track.album.clone(),
        duration_s: track.duration_s,
        recording_mbid: track.recording_mbid.clone(),
    }
}

/// Names one press of Import, so that repeating it gets the same import.
fn new_request_id() -> String {
    static LAST: AtomicU64 = AtomicU64::new(0);
    let nth = LAST.fetch_add(1, Ordering::Relaxed);
    format!("{}-{nth}", chrono::Utc::now().timestamp_micros())
}

fn request_of(
    preview: &PlaylistImportPreview,
    picked: &[ImportPreviewTrack],
    name: &str,
) -> CommitPlaylistImportRequest {
    CommitPlaylistImportRequest {
        target: PlaylistImportTarget::Create {
            name: name.trim().to_string(),
            comment: Some(format!(
                "Imported from {} ({})",
                preview.platform.display_name(),
                preview.source_url
            )),
            allow_duplicate_name: false,
        },
        tracks: picked.iter().map(submitted).collect(),
        request_id: Some(new_request_id()),
    }
}

/// A song that could not start, at its position in the import.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct RefusedSong {
    pub position: usize,
    pub track: ImportPreviewTrack,
    pub reason: ImportRefusal,
    pub can_retry: bool,
}

/// What became of an import, kept right while refused songs are tried again.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct ImportResult {
    batch_id: Option<String>,
    pub playlist_name: String,
    pub owned: usize,
    pub queued: usize,
    pub running: usize,
    pub refused: usize,
    /// Empty when the server says how many, but not which.
    pub refused_songs: Vec<RefusedSong>,
}

impl ImportResult {
    fn new(answer: CommitPlaylistImportResponse, picked: &[ImportPreviewTrack]) -> Self {
        let refused_songs = (answer.outcomes.iter())
            .filter(|o| o.status == ImportOutcomeStatus::Refused)
            .filter_map(|o| {
                Some(RefusedSong {
                    position: o.position,
                    track: picked.get(o.position)?.clone(),
                    reason: o.reason.unwrap_or(ImportRefusal::Other),
                    can_retry: o.can_retry && answer.batch_id.is_some(),
                })
            })
            .collect();
        Self {
            batch_id: answer.batch_id,
            playlist_name: answer.playlist_name,
            owned: answer.already_in_library,
            queued: answer.queued_for_download,
            running: answer.already_running,
            refused: answer.refused,
            refused_songs,
        }
    }

    pub fn started(&self) -> usize {
        self.owned + self.queued + self.running
    }

    pub fn total(&self) -> usize {
        self.started() + self.refused
    }

    pub fn can_retry(&self) -> bool {
        self.refused_songs.iter().any(|song| song.can_retry)
    }

    pub(super) fn is_of(&self, batch: &str) -> bool {
        self.batch_id.as_deref() == Some(batch)
    }

    fn retry(&self, picked: &HashSet<usize>) -> Option<RetryPlaylistImportRequest> {
        let tracks: Vec<_> = (self.refused_songs.iter())
            .filter(|song| song.can_retry && picked.contains(&song.position))
            .map(|song| RetryPlaylistImportTrack {
                position: song.position,
                track: submitted(&song.track),
            })
            .collect();
        (!tracks.is_empty()).then_some(RetryPlaylistImportRequest {
            batch_id: self.batch_id.clone()?,
            tracks,
        })
    }

    /// Takes in the answer to a second try.
    pub(super) fn learn(&mut self, answer: &Result<Vec<ImportOutcome>, ImportFailure>) {
        match answer {
            Ok(outcomes) => self.take(outcomes),
            Err(ImportFailure::Gone) => self.forget(),
            Err(_) => {}
        }
    }

    fn take(&mut self, outcomes: &[ImportOutcome]) {
        for outcome in outcomes {
            let song = |s: &RefusedSong| s.position == outcome.position;
            let Some(at) = self.refused_songs.iter().position(song) else {
                continue;
            };
            let count = match outcome.status {
                ImportOutcomeStatus::Refused => {
                    let song = &mut self.refused_songs[at];
                    song.reason = outcome.reason.unwrap_or(ImportRefusal::Other);
                    song.can_retry = outcome.can_retry;
                    continue;
                }
                ImportOutcomeStatus::InLibrary => &mut self.owned,
                ImportOutcomeStatus::AlreadyRunning => &mut self.running,
                ImportOutcomeStatus::Queued | ImportOutcomeStatus::Unknown => &mut self.queued,
            };
            *count += 1;
            self.refused -= 1;
            self.refused_songs.remove(at);
        }
    }

    /// The server no longer keeps where the songs belong.
    fn forget(&mut self) {
        for song in &mut self.refused_songs {
            song.can_retry = false;
        }
    }
}

/// A request with what the answer is read against.
#[derive(Clone)]
struct Sent {
    /// The link it was found by.
    asked: String,
    request: CommitPlaylistImportRequest,
    preview: PlaylistImportPreview,
    picked: Vec<ImportPreviewTrack>,
    /// The listener had a playlist of this name before the first try.
    had_name: bool,
}

impl Sent {
    fn name(&self) -> &str {
        match &self.request.target {
            PlaylistImportTarget::Create { name, .. } => name,
            PlaylistImportTarget::Existing { .. } => "",
        }
    }

    /// `after_lost`: a try of the same name had no answer, so it may have made the playlist.
    fn end(
        &self,
        answer: Result<CommitPlaylistImportResponse, ImportFailure>,
        after_lost: bool,
    ) -> ImportEnd {
        let answer = answer.map_err(|failure| match failure {
            ImportFailure::NameTaken if after_lost && !self.had_name => ImportFailure::AlreadyThere,
            ImportFailure::Unreachable if after_lost => ImportFailure::NoAnswer,
            failure => failure,
        });
        let result = answer
            .clone()
            .map(|answer| ImportResult::new(answer, &self.picked));
        let kept = (result
            .ok()
            .filter(|result| !result.refused_songs.is_empty()))
        .map(|result| KeptImport {
            preview: self.preview.clone(),
            result,
        });
        ImportEnd {
            asked: self.asked.clone(),
            playlist_name: self.name().to_string(),
            answer,
            unseen: false,
            kept,
        }
    }
}

/// A review, shown by `ReviewSource`, `ReviewBody` and `ReviewFoot`. Open it with
/// [`PlaylistReview::read`] while a link is looked up and [`PlaylistReview::show`] with its songs.
#[derive(Clone, Copy, PartialEq)]
pub struct PlaylistReview {
    service: Signal<ImportService>,
    stage: Signal<ReviewStage>,
    pub(super) link: Signal<String>,
    /// The link as the listener wrote it. The server can name another one.
    asked: Signal<String>,
    pub(super) preview: Signal<Option<PlaylistImportPreview>>,
    pub(super) name: Signal<String>,
    pub(super) chosen: Signal<HashSet<usize>>,
    /// Whether the listener has a folder for new songs, once known.
    folder: Signal<Option<bool>>,
    /// The library or the folder is being checked again.
    checking: Signal<bool>,
    /// What went wrong last, until something changes.
    pub(super) trouble: Signal<Option<ImportFailure>>,
    /// The last request nothing came back for, until its name has an answer. Repeated as it is
    /// while the review still asks for the same.
    lost: Signal<Option<Sent>>,
    pub(super) result: Signal<Option<ImportResult>>,
    /// The positions picked to try again.
    pub(super) again: Signal<HashSet<usize>>,
    /// How many songs the last try refused once more.
    pub(super) still_refused: Signal<usize>,
    /// Counts what is shown, so that an answer for an earlier link is not.
    shown: Signal<u64>,
    /// Where Preview or Review songs is pressed and the rows of the songs come.
    place: PressPlace,
    /// A press on a row counted, so the next ones do however quickly they come.
    ticking: Signal<bool>,
    /// Runs in the review's own scope: its tasks live as long as the review, not as the button
    /// that was pressed.
    act: Callback<(PlaylistReview, Act)>,
}

#[derive(Clone, Copy)]
pub(super) enum Act {
    Import,
    Check,
    Retry,
}

pub fn use_playlist_review(service: ImportService) -> PlaylistReview {
    let service = use_signal(|| service);
    let stage = use_signal(|| ReviewStage::Reading);
    let link = use_signal(String::new);
    let asked = use_signal(String::new);
    let preview = use_signal(|| None);
    let name = use_signal(String::new);
    let chosen = use_signal(HashSet::new);
    let folder = use_signal(|| None);
    let checking = use_signal(|| false);
    let trouble = use_signal(|| None);
    let lost = use_signal(|| None);
    let result = use_signal(|| None);
    let again = use_signal(HashSet::new);
    let still_refused = use_signal(|| 0);
    let shown = use_signal(|| 0u64);
    let place = use_press_place();
    let ticking = use_signal(|| false);
    let act = use_callback(|(review, act): (PlaylistReview, Act)| match act {
        Act::Import => review.run_import(),
        Act::Check => review.run_check(),
        Act::Retry => review.run_retry(),
    });
    let review = PlaylistReview {
        service,
        stage,
        link,
        asked,
        preview,
        name,
        chosen,
        folder,
        checking,
        trouble,
        lost,
        result,
        again,
        still_refused,
        shown,
        place,
        ticking,
        act,
    };
    use_future(move || {
        let answer = service.peek().has_folder();
        async move { review.set_folder(answer.await) }
    });
    review
}

impl PlaylistReview {
    /// The link is being looked up.
    pub fn read(mut self, link: &str) {
        self.press_before_rows();
        self.reset();
        self.link.set(link.to_string());
        self.asked.set(link.to_string());
        self.stage.set(ReviewStage::Reading);
    }

    /// Shows the songs of a link, every one picked.
    pub fn show(mut self, preview: PlaylistImportPreview) {
        self.reset();
        self.name.set(preview.title.clone());
        (self.chosen).set(preview.tracks.iter().map(|t| t.index).collect());
        self.link.set(preview.source_url.clone());
        self.preview.set(Some(preview));
        self.stage.set(ReviewStage::Choosing);
    }

    /// Shows what became of an import that ended earlier.
    pub fn show_kept(mut self, kept: KeptImport) {
        self.reset();
        self.link.set(kept.preview.source_url.clone());
        self.preview.set(Some(kept.preview));
        self.result.set(Some(kept.result));
        self.stage.set(ReviewStage::Result);
    }

    fn reset(&mut self) {
        *self.shown.write() += 1;
        self.trouble.set(None);
        self.lost.set(None);
        self.result.set(None);
        self.preview.set(None);
        self.checking.set(false);
        self.name.set(String::new());
        self.chosen.set(HashSet::new());
        self.again.set(HashSet::new());
        self.still_refused.set(0);
    }

    pub fn stage(&self) -> ReviewStage {
        *self.stage.read()
    }

    /// Counts what the listener works on: the songs of the link, the result, then the songs that
    /// could not start, with and without another try.
    pub(super) fn step(&self) -> u8 {
        match self.stage() {
            ReviewStage::Reading | ReviewStage::Choosing | ReviewStage::Importing => 1,
            ReviewStage::Result => 2,
            _ if self.result.read().as_ref().is_some_and(|r| r.can_retry()) => 3,
            ReviewStage::Refused | ReviewStage::Retrying => 4,
        }
    }

    /// The playlist's name once it was made, for the title of the place the review stands in.
    pub fn imported_name(&self) -> Option<String> {
        (self.result.read().as_ref()).map(|result| result.playlist_name.clone())
    }

    /// An import is running, its answer never came or it was made before, so nothing may change.
    pub fn locked(&self) -> bool {
        !matches!(self.stage(), ReviewStage::Choosing | ReviewStage::Refused)
            || matches!(
                *self.trouble.read(),
                Some(ImportFailure::NoAnswer | ImportFailure::AlreadyThere)
            )
    }

    /// Something changed, so what went wrong before no longer holds. Before the import only
    /// looking at the library again tells whether that answers, and only another name is free.
    fn trouble_is_over(&mut self) {
        let choosing = *self.stage.peek() == ReviewStage::Choosing;
        let trouble = *self.trouble.peek();
        if trouble.is_some_and(|trouble| {
            !choosing
                || !matches!(
                    trouble,
                    ImportFailure::LibraryAway | ImportFailure::NameTaken
                )
        }) {
            self.trouble.set(None);
        }
        self.still_refused.set(0);
    }

    /// A press on what stands where the rows of the songs come.
    pub(super) fn press_before_rows(mut self) {
        self.place.press();
        self.ticking.set(false);
    }

    /// Whether a press on a song's row was meant for it.
    pub(super) fn press_row(mut self) -> bool {
        if !*self.ticking.peek() {
            let counts = self.place.press();
            self.ticking.set(counts);
        }
        *self.ticking.peek()
    }

    pub(super) fn is_checking(&self) -> bool {
        *self.checking.read()
    }

    pub(super) fn library_notice(&self) -> Option<String> {
        self.service.read().library_notice()
    }

    pub(super) fn is_offline(&self) -> bool {
        self.service.read().offline()
    }

    pub(super) fn blocker(&self) -> Option<Blocker> {
        let preview = self.preview.read();
        let trouble = *self.trouble.read();
        if self.is_offline() {
            Some(Blocker::Offline)
        } else if preview.as_ref().is_some_and(|p| !p.library_checked)
            || trouble == Some(ImportFailure::LibraryAway)
        {
            Some(Blocker::LibraryUnchecked)
        } else if *self.folder.read() == Some(false) {
            Some(Blocker::Folder)
        } else if self.name.read().trim().is_empty() {
            Some(Blocker::Name)
        } else if trouble == Some(ImportFailure::NameTaken) {
            Some(Blocker::NameTaken)
        } else if self.chosen.read().is_empty() {
            Some(Blocker::NoSongs)
        } else {
            None
        }
    }

    pub(super) fn rename(mut self, name: String) {
        if self.locked() {
            return;
        }
        self.trouble_is_over();
        let is_other = name.trim() != self.name.peek().trim();
        if is_other && *self.trouble.peek() == Some(ImportFailure::NameTaken) {
            self.trouble.set(None);
        }
        self.name.set(name);
    }

    pub(super) fn toggle(mut self, index: usize) {
        if self.locked() {
            return;
        }
        self.trouble_is_over();
        let mut picks = match self.stage() {
            ReviewStage::Refused => self.again.write(),
            _ => self.chosen.write(),
        };
        if !picks.remove(&index) {
            picks.insert(index);
        }
    }

    /// Picks every song, or none when every song is picked.
    pub(super) fn toggle_all(mut self) {
        if self.locked() {
            return;
        }
        self.trouble_is_over();
        let (every, mut picks) = match self.stage() {
            ReviewStage::Refused => {
                let result = self.result.peek();
                let songs = result.iter().flat_map(|r| &r.refused_songs);
                let every: HashSet<usize> =
                    songs.filter(|s| s.can_retry).map(|s| s.position).collect();
                (every, self.again.write())
            }
            _ => {
                let preview = self.preview.peek();
                let tracks = preview.iter().flat_map(|p| &p.tracks);
                (tracks.map(|t| t.index).collect(), self.chosen.write())
            }
        };
        *picks = if picks.is_empty() {
            every
        } else {
            HashSet::new()
        };
    }

    pub(super) fn import(self) {
        self.act.call((self, Act::Import));
    }

    /// Looks at the library and the folder again and keeps the name and the picks.
    pub(super) fn check_again(self) {
        self.act.call((self, Act::Check));
    }

    pub(super) fn retry(self) {
        self.act.call((self, Act::Retry));
    }

    /// Shows the playlist this import was meant to make.
    pub(super) fn open_playlist(self) {
        let service = self.service.peek().clone();
        service.open_playlist(self.name.peek().trim().to_string());
    }

    pub(super) fn open_refused(mut self) {
        self.press_before_rows();
        let result = self.result.peek().clone();
        let songs = result.iter().flat_map(|r| &r.refused_songs);
        (self.again).set(songs.filter(|s| s.can_retry).map(|s| s.position).collect());
        self.trouble_is_over();
        self.stage.set(ReviewStage::Refused);
    }

    pub(super) fn back_to_result(mut self) {
        if *self.stage.peek() == ReviewStage::Refused {
            self.trouble_is_over();
            self.stage.set(ReviewStage::Result);
        }
    }

    fn set_folder(mut self, answer: Result<bool, ImportFailure>) {
        // Unknown does not stop an import: the server says so when there is none.
        if let Ok(has_folder) = answer {
            self.folder.set(Some(has_folder));
            if has_folder && *self.trouble.peek() == Some(ImportFailure::FolderRequired) {
                self.trouble.set(None);
            }
        }
    }

    fn run_import(mut self) {
        if *self.stage.peek() != ReviewStage::Choosing
            || *self.trouble.peek() == Some(ImportFailure::AlreadyThere)
            || self.blocker().is_some()
        {
            return;
        }
        let Some(preview) = self.preview.peek().clone() else {
            return;
        };
        let service = self.service.peek().clone();
        let name = self.name.peek().trim().to_string();
        let picked: Vec<_> = (preview.tracks.iter())
            .filter(|t| self.chosen.peek().contains(&t.index))
            .cloned()
            .collect();
        let lost = (self.lost.peek().clone()).filter(|lost| lost.name() == name);
        let after_lost = lost.is_some();
        let new = Sent {
            asked: self.asked.peek().clone(),
            request: request_of(&preview, &picked, &name),
            preview,
            picked,
            had_name: (lost.as_ref()).map_or_else(|| service.has_playlist(&name), |l| l.had_name),
        };
        let sent = lost
            .filter(|lost| lost.request.tracks == new.request.tracks)
            .unwrap_or(new);
        self.trouble.set(None);
        self.stage.set(ReviewStage::Importing);
        let shown = *self.shown.peek();
        let answer = service.commit(sent.request.clone());
        let asked = sent.clone();
        let (tell, told) = oneshot::channel();
        let app = service.clone();
        spawn_forever(async move {
            if let Err(end) = tell.send(sent.end(answer.await, after_lost)) {
                app.ended(ImportEnd {
                    unseen: true,
                    ..end
                });
            }
        });
        spawn(async move {
            let Ok(end) = told.await else { return };
            let unseen = *self.shown.peek() != shown;
            let answer = end.answer.clone();
            service.ended(ImportEnd { unseen, ..end });
            if unseen {
                return;
            }
            match &answer {
                Ok(_) | Err(ImportFailure::NameTaken) => self.lost.set(None),
                Err(ImportFailure::NoAnswer) => self.lost.set(Some(asked.clone())),
                Err(_) => {}
            }
            match answer {
                Ok(answer) => {
                    let result = ImportResult::new(answer, &asked.picked);
                    self.result.set(Some(result));
                    self.stage.set(ReviewStage::Result);
                }
                Err(failure) => {
                    if failure == ImportFailure::FolderRequired {
                        self.folder.set(Some(false));
                    }
                    self.trouble.set(Some(failure));
                    self.stage.set(ReviewStage::Choosing);
                }
            }
        });
    }

    fn run_check(mut self) {
        if *self.checking.peek() || self.locked() {
            return;
        }
        let Some(link) = (self.preview.peek().as_ref()).map(|p| p.source_url.clone()) else {
            return;
        };
        self.checking.set(true);
        let shown = *self.shown.peek();
        let service = self.service.peek().clone();
        let library = self.blocker() == Some(Blocker::LibraryUnchecked);
        spawn(async move {
            let folder = service.has_folder().await;
            let answer = match library {
                true => Some(service.preview(link).await),
                false => None,
            };
            if *self.shown.peek() != shown {
                return;
            }
            self.set_folder(folder);
            if let Some(Ok(preview)) = answer {
                let picks = {
                    let old = self.preview.peek();
                    let old = old.as_ref().map_or(&[][..], |p| &p.tracks);
                    carry_picks(old, &self.chosen.peek(), &preview.tracks)
                };
                self.chosen.set(picks);
                self.preview.set(Some(preview));
                self.trouble.set(None);
            }
            self.checking.set(false);
        });
    }

    fn run_retry(mut self) {
        if *self.stage.peek() != ReviewStage::Refused || self.is_offline() {
            return;
        }
        let result = self.result.peek().clone();
        let Some(request) = result.and_then(|r| r.retry(&self.again.peek())) else {
            return;
        };
        self.trouble_is_over();
        self.stage.set(ReviewStage::Retrying);
        let shown = *self.shown.peek();
        let service = self.service.peek().clone();
        let batch = request.batch_id.clone();
        let answer = service.retry(request);
        let (tell, told) = oneshot::channel();
        let kept = service.kept();
        spawn_forever(async move {
            let answer = answer.await;
            let seen = tell.send(answer.clone()).is_ok();
            kept.learn(&batch, &answer, !seen);
        });
        spawn(async move {
            let Ok(answer) = told.await else { return };
            if *self.shown.peek() != shown {
                return;
            }
            let mut stage = ReviewStage::Refused;
            if let Some(result) = self.result.write().as_mut() {
                result.learn(&answer);
                if result.refused == 0 {
                    stage = ReviewStage::Result;
                }
                let left = |at: &usize| result.refused_songs.iter().any(|s| s.position == *at);
                self.again.write().retain(left);
            }
            let refused = |o: &&ImportOutcome| o.status == ImportOutcomeStatus::Refused;
            (self.still_refused).set(answer.iter().flatten().filter(refused).count());
            self.trouble.set(answer.err());
            self.stage.set(stage);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{night_walk, one_refused, playlist, song, Page, Server};
    use super::*;

    fn titles(request: &CommitPlaylistImportRequest) -> Vec<&str> {
        request.tracks.iter().map(|t| t.title.as_str()).collect()
    }

    fn outcome(position: usize, status: ImportOutcomeStatus) -> ImportOutcome {
        ImportOutcome {
            position,
            status,
            reason: None,
            can_retry: false,
        }
    }

    #[test]
    fn the_totals_add_up_to_the_picked_songs() {
        let songs = night_walk().tracks;
        let mut chosen: HashSet<usize> = (0..9).collect();
        let totals = |in_library, to_download, to_check| Totals {
            in_library,
            to_download,
            to_check,
            unchecked: 0,
        };
        assert_eq!(totals_of(&songs, &chosen), totals(2, 6, 1));
        chosen.remove(&8);
        assert_eq!(totals_of(&songs, &chosen), totals(2, 5, 1));
        chosen.remove(&2);
        assert_eq!(totals_of(&songs, &chosen), totals(2, 5, 0));
    }

    #[test]
    fn leaving_song_nine_out_sends_the_other_eight_in_order() {
        let mut page = Page::with(Server::default(), night_walk());
        page.act(|review| review.toggle(8));
        page.act(|review| review.import());
        let commits = page.server.commits.borrow();
        assert_eq!(
            titles(&commits[0]),
            [
                "Moth Lantern",
                "Wisteria",
                "Quiet Antenna",
                "Paper Lanterns",
                "Kiln Weather",
                "Solstice Echoes",
                "Low Water",
                "Brass Orchard"
            ]
        );
    }

    #[test]
    fn repeated_songs_are_picked_one_by_one_and_keep_what_tells_them_apart() {
        let twice = |i| song(i, "Wisteria", ImportMatchStatus::Missing);
        let songs = vec![
            twice(0),
            song(1, "Low Water", ImportMatchStatus::Missing),
            twice(2),
        ];
        let mut page = Page::with(Server::default(), playlist(songs));
        page.act(|review| review.toggle(0));
        page.act(|review| review.import());
        let commits = page.server.commits.borrow();
        assert_eq!(titles(&commits[0]), ["Low Water", "Wisteria"]);
        let kept = &commits[0].tracks[1];
        assert_eq!(kept.duration_s, Some(202));
        assert_eq!(kept.recording_mbid.as_deref(), Some("mbid-2"));
    }

    #[test]
    fn pressing_import_twice_asks_once() {
        let mut page = Page::with(Server::default(), night_walk());
        page.act(|review| {
            review.import();
            review.import();
        });
        page.act(|review| review.import());
        assert_eq!(page.server.commits.borrow().len(), 1);
        assert!(page.act(|review| review.locked()));
        page.act(|review| review.toggle(0));
        assert_eq!(page.act(|review| review.chosen.peek().len()), 9);
    }

    #[test]
    fn an_answer_that_never_came_repeats_the_same_request() {
        let mut page = Page::with(Server::default(), night_walk());
        page.act(|review| review.import());
        page.answer(Err(ImportFailure::NoAnswer));
        assert!(page.act(|review| review.locked()), "nothing may change");
        page.act(|review| review.rename("Another".into()));
        page.act(|review| review.import());
        {
            let commits = page.server.commits.borrow();
            assert_eq!(commits.len(), 2);
            assert_eq!(commits[0], commits[1]);
            assert!(commits[0].request_id.is_some());
        }
        page.answer(Ok(one_refused(true)));
        assert_eq!(page.act(|review| review.stage()), ReviewStage::Result);
    }

    #[test]
    fn a_changed_import_is_another_request() {
        let mut page = Page::with(Server::default(), night_walk());
        page.act(|review| review.import());
        page.answer(Err(ImportFailure::NameTaken));
        assert_eq!(page.act(|r| r.blocker()), Some(Blocker::NameTaken));
        page.act(|review| review.import());
        assert_eq!(page.server.commits.borrow().len(), 1, "the name is taken");
        page.act(|review| review.rename("Night Walk 2".into()));
        page.act(|review| review.import());
        let commits = page.server.commits.borrow();
        assert_ne!(commits[0].request_id, commits[1].request_id);
        let PlaylistImportTarget::Create {
            name,
            allow_duplicate_name,
            ..
        } = &commits[1].target
        else {
            panic!("a new playlist");
        };
        assert_eq!(
            (name.as_str(), *allow_duplicate_name),
            ("Night Walk 2", false)
        );
    }

    #[test]
    fn a_blank_name_is_asked_for_instead_of_made_up() {
        let mut page = Page::with(Server::default(), night_walk());
        page.act(|review| review.rename("  ".into()));
        page.act(|review| review.import());
        assert!(page.server.commits.borrow().is_empty());
        assert_eq!(page.act(|review| review.blocker()), Some(Blocker::Name));
    }

    #[test]
    fn closing_the_window_during_an_import_leaves_the_app_to_tell_how_it_ended() {
        let mut page = Page::with(Server::default(), night_walk());
        page.act(|review| review.import());
        page.close();
        page.answer(Ok(one_refused(true)));
        let ends = page.server.ends.borrow();
        assert_eq!(ends.len(), 1);
        assert!(ends[0].unseen);
        assert_eq!(ends[0].answer, Ok(one_refused(true)));
    }

    #[test]
    fn another_link_does_not_show_the_result_of_the_last_one() {
        let mut page = Page::with(Server::default(), night_walk());
        page.act(|review| review.import());
        let other = playlist(vec![song(0, "Low Water", ImportMatchStatus::Missing)]);
        page.act(|review| review.show(other));
        page.answer(Ok(one_refused(true)));
        assert_eq!(page.act(|review| review.stage()), ReviewStage::Choosing);
        assert!(page.server.ends.borrow()[0].unseen);
    }

    #[test]
    fn an_import_ends_with_the_link_it_was_sent_for() {
        let mut page = Page::new(Server::default());
        page.act(|review| {
            review.read("https://example.com/night-walk?si=1");
            review.show(night_walk());
        });
        page.act(|review| review.import());
        page.act(|review| review.read("https://example.com/low-water"));
        page.answer(Ok(one_refused(true)));
        let ends = page.server.ends.borrow();
        assert_eq!(ends[0].asked, "https://example.com/night-walk?si=1");
    }

    #[test]
    fn a_playlist_that_changed_at_its_source_keeps_what_was_left_out() {
        let missing = ImportMatchStatus::Missing;
        let mut old = playlist(vec![
            song(0, "Wisteria", missing),
            song(1, "Low Water", missing),
            song(2, "Wisteria", missing),
        ]);
        old.library_checked = false;
        let server = Server::default();
        server.previews.borrow_mut().push_back(Ok(playlist(vec![
            song(0, "Cold Frame", missing),
            song(1, "Wisteria", missing),
            song(2, "Wisteria", missing),
        ])));
        let mut page = Page::with(server, old);
        assert_eq!(
            page.act(|review| review.blocker()),
            Some(Blocker::LibraryUnchecked)
        );
        page.act(|review| {
            review.toggle(2);
            review.rename("Mine".into());
        });
        page.act(|review| review.check_again());
        assert_eq!(page.act(|review| review.blocker()), None);
        page.act(|review| review.import());
        assert_eq!(page.act(|review| review.name.peek().clone()), "Mine");
        let commits = page.server.commits.borrow();
        assert_eq!(titles(&commits[0]), ["Cold Frame", "Wisteria"]);
        assert_eq!(commits[0].tracks[1].duration_s, Some(201));
    }

    #[test]
    fn a_press_on_a_song_right_after_preview_or_review_songs_does_not_count() {
        let mut page = Page::new(Server::default());
        let wait = || std::thread::sleep(std::time::Duration::from_millis(520));
        page.act(|review| review.read("https://open.spotify.com/playlist/1"));
        page.act(|review| review.show(night_walk()));
        assert!(!page.act(|review| review.press_row()));
        wait();
        assert!(page.act(|review| review.press_row()));
        assert!(page.act(|review| review.press_row()), "ticking goes fast");
        page.act(|review| review.import());
        page.answer(Ok(one_refused(true)));
        page.act(|review| review.open_refused());
        assert!(!page.act(|review| review.press_row()));
        wait();
        assert!(page.act(|review| review.press_row()));
        page.act(|review| review.press_before_rows());
        assert!(!page.act(|review| review.press_row()), "on a grey row");
    }

    #[test]
    fn a_missing_folder_can_be_checked_again() {
        let server = Server::default();
        *server.no_folder.borrow_mut() = true;
        let mut page = Page::with(server, night_walk());
        assert_eq!(page.act(|review| review.blocker()), Some(Blocker::Folder));
        *page.server.no_folder.borrow_mut() = false;
        page.act(|review| review.check_again());
        assert_eq!(page.act(|review| review.blocker()), None);
    }

    #[test]
    fn a_refused_song_is_tried_again_at_its_position() {
        let server = Server::default();
        let queued = outcome(4, ImportOutcomeStatus::Queued);
        server.outcomes.borrow_mut().push_back(Ok(vec![queued]));
        let mut page = Page::with(server, night_walk());
        page.act(|review| review.toggle(8));
        page.act(|review| review.import());
        page.answer(Ok(one_refused(true)));
        page.act(|review| review.open_refused());
        assert_eq!(page.act(|review| review.stage()), ReviewStage::Refused);
        page.act(|review| {
            review.retry();
            review.retry();
        });
        {
            let retries = page.server.retries.borrow();
            assert_eq!(retries.len(), 1);
            assert_eq!(retries[0].batch_id, "batch");
            assert_eq!(retries[0].tracks[0].position, 4);
            assert_eq!(retries[0].tracks[0].track.title, "Kiln Weather");
        }
        assert_eq!(page.act(|review| review.stage()), ReviewStage::Result);
        let result = page.act(|review| review.result.peek().clone()).unwrap();
        assert_eq!((result.started(), result.refused), (8, 0));
        assert_eq!(result.queued, 5);
    }

    #[test]
    fn only_songs_still_refused_stay_picked() {
        let server = Server::default();
        let refused = |position| ImportOutcome {
            can_retry: true,
            ..outcome(position, ImportOutcomeStatus::Refused)
        };
        let first = vec![outcome(4, ImportOutcomeStatus::InLibrary), refused(5)];
        server.outcomes.borrow_mut().push_back(Ok(first));
        let mut page = Page::with(server, night_walk());
        page.act(|review| review.import());
        let mut answer = one_refused(true);
        answer.outcomes[5] = refused(5);
        (answer.queued_for_download, answer.refused) = (3, 2);
        page.answer(Ok(answer));
        page.act(|review| review.open_refused());
        page.act(|review| review.retry());
        assert_eq!(page.act(|review| review.stage()), ReviewStage::Refused);
        assert_eq!(page.act(|r| r.again.peek().clone()), HashSet::from([5]));
        let result = page.act(|review| review.result.peek().clone()).unwrap();
        assert_eq!((result.owned, result.refused), (3, 1));
    }

    #[test]
    fn an_import_the_server_forgot_offers_no_retry() {
        let server = Server::default();
        (server.outcomes.borrow_mut()).push_back(Err(ImportFailure::Gone));
        let mut page = Page::with(server, night_walk());
        page.act(|review| review.import());
        page.answer(Ok(one_refused(true)));
        page.act(|review| review.open_refused());
        page.act(|review| review.retry());
        assert_eq!(page.act(|review| review.stage()), ReviewStage::Refused);
        let result = page.act(|review| review.result.peek().clone()).unwrap();
        assert!(!result.can_retry());
        assert_eq!(result.refused, 1);
    }

    #[test]
    fn all_songs_are_cleared_and_picked_with_one_button() {
        let mut page = Page::with(Server::default(), night_walk());
        page.act(|review| review.toggle_all());
        assert_eq!(page.act(|review| review.blocker()), Some(Blocker::NoSongs));
        page.act(|review| review.toggle(3));
        page.act(|review| review.toggle_all());
        assert_eq!(page.act(|review| review.chosen.peek().len()), 0);
        page.act(|review| review.toggle_all());
        assert_eq!(page.act(|review| review.chosen.peek().len()), 9);
    }
}
