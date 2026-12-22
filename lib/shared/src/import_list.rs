//! The library imports of one account as a client knows them: what the server listed, what its
//! events changed since, the open songs read so far and which of them is on the screen. It asks
//! the server for nothing itself. Whoever holds it sends `requests` and hands the answers back.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use crate::download::ImportChoice;
use crate::freshness::{Freshness, FreshnessWatch};
use crate::import_card::{
    open_songs, ImportCard, ImportControl, ImportRefusal, ImportSong, OpenKind, OpenSongs, Sent,
};
use crate::library_import::{
    LibraryImportBatch, LibraryImportBatchDetail, LibraryImportBatchStatus as Status,
    LibraryImportEvent, LibraryImportItem, LibraryImportMode, LibraryImportResolveAction,
};
use crate::transfers::TransferRefusal;

/// Open songs read at once, and the most the server gives.
const PAGE: usize = 50;
const LARGEST_PAGE: usize = 200;
/// How near the last song that was read the next page is asked for.
const READ_AHEAD: usize = 5;
/// Imports whose songs are read at the same time.
const READS_AT_ONCE: usize = 4;
/// A press this soon after a song made room for another was meant for the one before.
const SETTLES_MS: u64 = 500;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportCall {
    /// The imports of the account.
    List,
    /// A page of the open songs of one import.
    Songs {
        batch: String,
        kind: OpenKind,
        offset: u32,
        limit: u32,
    },
    Control {
        batch: String,
        control: ImportControl,
    },
    Resolve {
        item: String,
        action: LibraryImportResolveAction,
    },
}

/// Something to ask the server. Its answer comes back under the same `id`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportRequest {
    pub id: u64,
    pub call: ImportCall,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportAnswer {
    List(Vec<LibraryImportBatch>),
    Batch(Box<LibraryImportBatch>),
    /// The answer to `Songs` and to `Resolve`.
    Detail(Box<LibraryImportBatchDetail>),
}

/// Whether the list came.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ImportsLoad {
    #[default]
    Loading,
    /// Nothing is known.
    Failed(ImportRefusal),
    Known,
}

/// What a client shows.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ImportsView {
    pub load: ImportsLoad,
    /// The server refused to list them again. What is shown was known before.
    pub refresh_failed: bool,
    pub is_refreshing: bool,
    /// What is shown is old, so nothing on it may be changed.
    pub is_held: bool,
    /// The connection is gone, so the server cannot be asked for anything.
    pub is_offline: bool,
    pub cards: Vec<ImportCard>,
    /// How many songs of all imports need their listener.
    pub open_songs: u64,
}

#[derive(Debug, Clone, PartialEq)]
struct OpenSong {
    item: LibraryImportItem,
    seen_at: u64,
}

/// The songs of one kind of one import, in the order of the server.
#[derive(Debug, Clone, Default, PartialEq)]
struct Side {
    /// The first ones, without a gap.
    songs: Vec<OpenSong>,
    /// How many the server has.
    total: u64,
    /// The number of its import when these songs were in line with it.
    counted: u64,
    is_read: bool,
    /// They have to be read again from the first one.
    is_old: bool,
    /// The pages read again so far.
    again: Vec<LibraryImportItem>,
    /// What events said while a page was on its way.
    late: Vec<LibraryImportItem>,
    request: Option<u64>,
    refused: Option<ImportRefusal>,
    /// The song on the screen, and its place.
    at: Option<(String, usize)>,
    /// The next song was asked for, and its page is not there.
    is_turning: bool,
}

impl Side {
    fn place_of(&self, id: &str) -> Option<usize> {
        self.songs.iter().position(|song| song.item.id == id)
    }

    fn needs_read(&self, count: u64) -> bool {
        if self.request.is_some() || self.refused.is_some() {
            return false;
        }
        if !self.is_read || self.is_old {
            return count > 0 || !self.songs.is_empty();
        }
        let place = self.at.as_ref().map_or(0, |(_, place)| *place);
        (self.songs.len() as u64) < self.total && place + READ_AHEAD >= self.songs.len()
    }

    /// How many there are, for the listener.
    fn shown_total(&self, count: u64) -> u64 {
        match self.is_read {
            true => self.total.max(self.songs.len() as u64),
            false => count,
        }
    }

    /// Keeps the song on the screen, or takes the one that moved up to its place.
    fn settle(&mut self) {
        let place = self.at.as_ref().map(|(id, place)| {
            let kept = self.place_of(id);
            kept.unwrap_or(*place)
                .min(self.songs.len().saturating_sub(1))
        });
        self.at = (self.songs.get(place.unwrap_or(0)))
            .map(|song| (song.item.id.clone(), place.unwrap_or(0)));
    }

    /// Where the next page starts: at the last song that was read, to see that no song in front of
    /// it left the list of the server meanwhile.
    fn next_offset(&self) -> usize {
        let read = match self.is_read && !self.is_old {
            true => self.songs.len(),
            false => self.again.len(),
        };
        read.saturating_sub(1)
    }

    /// Takes the page that was asked for. False where another has to come before it counts.
    fn take_page(
        &mut self,
        offset: usize,
        items: Vec<LibraryImportItem>,
        total: u64,
        now: u64,
    ) -> bool {
        let is_more = self.is_read && !self.is_old;
        let last = match is_more {
            true => self.songs.last().map(|song| &song.item),
            false => self.again.last(),
        };
        let is_next = offset == self.next_offset()
            && last.is_none_or(|last| items.first().is_some_and(|first| first.id == last.id));
        if !is_next {
            // The list moved. The same place once more would show the same.
            self.is_old |= offset == self.next_offset();
            self.again.clear();
            return false;
        }
        let new = items.into_iter().skip(usize::from(last.is_some()));
        if is_more {
            self.songs
                .extend(new.map(|item| OpenSong { item, seen_at: now }));
            self.total = total;
            return true;
        }
        let known = self.again.len();
        self.again.extend(new);
        let read = self.again.len();
        if (read as u64) < total && read < self.songs.len() && read > known {
            return false;
        }
        let before = std::mem::take(&mut self.songs);
        self.songs = (std::mem::take(&mut self.again).into_iter())
            .map(|item| {
                let seen = before.iter().find(|song| song.item == item);
                let seen_at = seen.map_or(now, |song| song.seen_at);
                OpenSong { item, seen_at }
            })
            .collect();
        self.total = total;
        self.is_read = true;
        self.is_old = false;
        true
    }

    fn put(&mut self, item: &LibraryImportItem, kind: OpenKind, now: u64) {
        let place = self.place_of(&item.id);
        if OpenKind::of(item.status) != Some(kind) {
            if let Some(place) = place {
                self.songs.remove(place);
                self.total = self.total.saturating_sub(1);
                self.counted = self.counted.saturating_sub(1);
            }
            return;
        }
        if let Some(place) = place {
            let known = &mut self.songs[place];
            if known.item.updated_at <= item.updated_at && known.item != *item {
                *known = OpenSong {
                    item: item.clone(),
                    seen_at: now,
                };
            }
            return;
        }
        if !self.is_read {
            return;
        }
        let place = (self.songs).partition_point(|song| song.item.seq < item.seq);
        // Behind the last one read there may be others that were not.
        if place < self.songs.len() || self.songs.len() as u64 == self.total {
            let song = OpenSong {
                item: item.clone(),
                seen_at: now,
            };
            self.songs.insert(place, song);
        }
        self.total += 1;
        self.counted += 1;
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Resolving {
    request: Option<u64>,
    item: String,
    kind: OpenKind,
    sent: Sent,
    /// What the server made of it, held back until its answer.
    result: Option<LibraryImportItem>,
}

/// What a client knows of one import beside its numbers.
#[derive(Debug, Clone, Default, PartialEq)]
struct CardState {
    needs_match: Side,
    failed: Side,
    kind: Option<OpenKind>,
    /// Whether the listener picked that kind.
    is_picked: bool,
    asked: Option<(u64, ImportControl)>,
    resolving: Option<Resolving>,
    turn: u32,
}

impl CardState {
    fn side(&self, kind: OpenKind) -> &Side {
        match kind {
            OpenKind::NeedsMatch => &self.needs_match,
            OpenKind::Failed => &self.failed,
        }
    }

    fn side_mut(&mut self, kind: OpenKind) -> &mut Side {
        match kind {
            OpenKind::NeedsMatch => &mut self.needs_match,
            OpenKind::Failed => &mut self.failed,
        }
    }

    fn put(&mut self, item: &LibraryImportItem, now: u64) {
        if let Some(resolving) = self.resolving.as_mut().filter(|r| r.item == item.id) {
            resolving.result = Some(item.clone());
            return;
        }
        let was_shown = (self.kind).filter(|kind| {
            let at = self.side(*kind).at.as_ref();
            at.is_some_and(|(id, _)| *id == item.id)
        });
        for kind in OpenKind::ALL {
            let side = self.side_mut(kind);
            if side.request.is_some() || !side.again.is_empty() {
                side.late.push(item.clone());
            }
            side.put(item, kind, now);
        }
        // The song on the screen stays there when it goes from one kind to the other.
        if let (Some(was), Some(is)) = (was_shown, OpenKind::of(item.status)) {
            let side = self.side_mut(is);
            if let Some(place) = side.place_of(&item.id).filter(|_| was != is) {
                side.at = Some((item.id.clone(), place));
                self.kind = Some(is);
            }
        }
    }

    /// Reads again what is not in line with the numbers of the import: there were changes that
    /// no event told of.
    fn compare(&mut self, batch: &LibraryImportBatch, item: Option<&LibraryImportItem>) {
        if self.resolving.is_some() {
            return;
        }
        for kind in OpenKind::ALL {
            let count = kind.count(batch);
            let side = self.side_mut(kind);
            if !side.is_read || side.counted == count {
                continue;
            }
            side.counted = count;
            // It was solved behind the last song that was read.
            let is_behind =
                (side.songs.last().zip(item)).is_some_and(|(last, item)| item.seq > last.item.seq);
            if is_behind && (side.songs.len() as u64) < side.total.min(count) {
                side.total = count;
            } else {
                side.is_old = true;
            }
        }
    }

    fn settle(&mut self, batch: &LibraryImportBatch) {
        for kind in OpenKind::ALL {
            let is_kept = self.resolving.as_ref().is_some_and(|r| r.kind == kind);
            let side = self.side_mut(kind);
            // Without any there is nothing to read.
            if kind.count(batch) == 0 && side.request.is_none() && !is_kept {
                *side = Side {
                    is_read: true,
                    ..Side::default()
                };
            }
            side.settle();
        }
        let has = |kind: OpenKind| self.side(kind).shown_total(kind.count(batch)) > 0;
        self.kind = (self.kind.into_iter())
            .chain(OpenKind::ALL)
            .find(|kind| has(*kind));
        self.is_picked &= self.kind.is_some();
    }

    /// The song on the screen.
    fn shown(&self) -> Option<String> {
        let at = self.side(self.kind?).at.as_ref();
        at.map(|(id, _)| id.clone())
    }

    /// Notes that what its listener did changed the song on the screen from `before`.
    fn count_turn(&mut self, before: Option<String>) {
        if before.is_some() && self.shown() != before {
            self.turn += 1;
        }
    }

    /// The songs of this kind were read, or could not be: nothing is waited for any more.
    fn release(&mut self, kind: OpenKind) -> bool {
        let is_awaited = |r: &mut Resolving| r.request.is_none() && r.kind == kind;
        self.resolving.take_if(is_awaited).is_some()
    }

    fn open(&self, batch: &LibraryImportBatch) -> Option<OpenSongs> {
        let total = |kind: OpenKind| self.side(kind).shown_total(kind.count(batch));
        let kind = (self.kind.into_iter())
            .chain(OpenKind::ALL)
            .find(|kind| total(*kind) > 0)?;
        let side = self.side(kind);
        let place = side.at.as_ref().map_or(0, |(_, place)| *place);
        let song = side.songs.get(place).map(|song| {
            let resolving = self.resolving.as_ref();
            let waits = (song.item.failure.as_ref()).and_then(|f| f.retry_after_seconds);
            ImportSong {
                ready_at: waits.map(|seconds| song.seen_at + u64::from(seconds) * 1000),
                sent: resolving.filter(|r| r.item == song.item.id).map(|r| r.sent),
                ..ImportSong::new(&song.item, batch.mode)
            }
        });
        Some(OpenSongs {
            kind,
            needs_match: total(OpenKind::NeedsMatch),
            failed: total(OpenKind::Failed),
            load_refused: side.refused.filter(|_| song.is_none()),
            song,
            place: place as u64 + 1,
            is_turning: side.is_turning,
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ImportList {
    watch: FreshnessWatch,
    is_connected: bool,
    /// The connection is open again, and what is on the screen did not come over it yet.
    is_catching_up: bool,
    has_list: bool,
    /// Newest first.
    batches: Vec<LibraryImportBatch>,
    cards: HashMap<String, CardState>,
    list_request: Option<u64>,
    list_refused: Option<ImportRefusal>,
    /// The imports events told of while the list was on its way.
    changed: HashSet<String>,
    /// Whether the cards are on a screen. Only then their songs are read.
    is_shown: bool,
    /// When a song on the screen last made room for another one.
    changed_at: Option<u64>,
    last_id: u64,
    requests: Vec<ImportRequest>,
}

impl ImportList {
    /// An account signed in, and nothing of it is known.
    pub fn start(&mut self, now: u64) {
        *self = Self {
            // Answers to the account before must not be taken for its own.
            last_id: self.last_id,
            is_shown: self.is_shown,
            ..Self::default()
        };
        self.watch.start(now);
    }

    /// Signed out, or Offline Only.
    pub fn stop(&mut self) {
        self.start(0);
        self.watch.stop();
    }

    /// The live connection opened. What happened before is only in a new list.
    pub fn connected(&mut self) {
        self.is_connected = true;
        self.is_catching_up = true;
        self.ask_list();
    }

    /// The live connection ended, or an attempt at one failed.
    pub fn disconnected(&mut self, now: u64) {
        self.is_connected = false;
        self.is_catching_up = false;
        self.watch.gone(now);
    }

    /// The listener asks for everything again.
    pub fn refresh(&mut self) {
        self.ask_list();
    }

    pub fn show(&mut self, is_shown: bool) {
        if self.is_shown == is_shown {
            return;
        }
        self.is_shown = is_shown;
        for state in self.cards.values_mut() {
            if !state.is_picked && state.resolving.is_none() {
                state.kind = None;
            }
        }
        self.settle_all();
        self.catch_up();
    }

    pub fn freshness(&self, now: u64) -> Freshness {
        self.watch.at(now)
    }

    /// In how many milliseconds `view` changes by itself, if it does.
    pub fn changes_in(&self, now: u64) -> Option<u64> {
        self.watch.changes_in(now)
    }

    /// What to ask the server now. Each comes once.
    pub fn requests(&mut self) -> Vec<ImportRequest> {
        self.read_songs();
        std::mem::take(&mut self.requests)
    }

    pub fn open_songs(&self) -> u64 {
        open_songs(&self.batches)
    }

    pub fn batches(&self) -> &[LibraryImportBatch] {
        &self.batches
    }

    pub fn view(&self, now: u64) -> ImportsView {
        let freshness = self.freshness(now);
        let load = match (self.has_list, self.list_refused) {
            (true, _) => ImportsLoad::Known,
            (false, Some(refusal)) if self.list_request.is_none() => ImportsLoad::Failed(refusal),
            (false, _) if freshness == Freshness::Unanswered => {
                ImportsLoad::Failed(ImportRefusal::NoAnswer)
            }
            (false, _) => ImportsLoad::Loading,
        };
        ImportsView {
            load,
            refresh_failed: self.has_list && self.list_refused.is_some(),
            is_refreshing: self.list_request.is_some(),
            is_held: !freshness.allows_changes(),
            is_offline: match freshness {
                Freshness::Asking | Freshness::Live => false,
                Freshness::Unanswered | Freshness::Stale => !self.is_connected,
                Freshness::Off => true,
            },
            cards: (self.batches.iter())
                .map(|batch| self.card(batch))
                .collect(),
            open_songs: self.open_songs(),
        }
    }

    fn card(&self, batch: &LibraryImportBatch) -> ImportCard {
        let state = self.cards.get(&batch.id);
        let unread = CardState::default();
        ImportCard {
            asked: state.and_then(|state| state.asked.map(|(_, control)| control)),
            open: state.unwrap_or(&unread).open(batch),
            turn: state.map_or(0, |state| state.turn),
            ..ImportCard::new(batch, &self.batches)
        }
    }

    /// Whether this event says that an import which was on its way is done.
    pub fn is_finished_by(&self, event: &LibraryImportEvent) -> bool {
        event.batch.status == Status::Completed
            && (self.batches.iter())
                .any(|known| known.id == event.batch.id && !known.status.is_terminal())
    }

    /// The import the server works on now.
    pub fn running(&self) -> Option<&LibraryImportBatch> {
        (self.batches.iter()).find(|batch| matches!(batch.status, Status::Queued | Status::Running))
    }

    /// An import this client started, before any event told of it.
    pub fn started(&mut self, batch: LibraryImportBatch, now: u64) {
        let event = LibraryImportEvent {
            batch,
            latest_item: None,
        };
        self.event(event, now);
    }

    /// A live event of the server.
    pub fn event(&mut self, event: LibraryImportEvent, now: u64) {
        let before = self.shown_songs();
        let LibraryImportEvent { batch, latest_item } = event;
        let id = batch.id.clone();
        if self.list_request.is_some() {
            self.changed.insert(id.clone());
        }
        self.put_batch(batch);
        if let (Some(state), Some(item)) = (self.cards.get_mut(&id), &latest_item) {
            state.put(item, now);
        }
        self.settle(&id, latest_item.as_ref());
        self.note_change(&before, now);
    }

    fn shown_songs(&self) -> Vec<(String, String)> {
        (self.cards.iter())
            .filter_map(|(id, state)| Some((id.clone(), state.shown()?)))
            .collect()
    }

    fn note_change(&mut self, before: &[(String, String)], now: u64) {
        let stays = |(id, song): &(String, String)| {
            (self.cards.get(id)).is_some_and(|state| state.shown().as_ref() == Some(song))
        };
        if !before.iter().all(stays) {
            self.changed_at = Some(now);
        }
    }

    /// Shows the open songs of this kind.
    pub fn show_kind(&mut self, batch: &str, kind: OpenKind) {
        if let Some(state) = self.state(batch) {
            state.kind = Some(kind);
            state.is_picked = true;
        }
        self.settle(batch, None);
    }

    /// Shows the song after the one on the screen, or the one before it.
    pub fn turn(&mut self, batch: &str, forward: bool) {
        let Some(state) = self.state(batch) else {
            return;
        };
        let Some(kind) = state.kind else {
            return;
        };
        let side = state.side_mut(kind);
        let Some((_, place)) = side.at else {
            return;
        };
        let next = match forward {
            true => place + 1,
            false => place.saturating_sub(1),
        };
        match side.songs.get(next) {
            Some(song) => side.at = Some((song.item.id.clone(), next)),
            None if (next as u64) < side.total => {
                side.is_turning = true;
                side.refused = None;
            }
            None => {}
        }
    }

    /// Reads the songs of an import once more after that failed.
    pub fn read_again(&mut self, batch: &str) {
        if let Some(state) = self.state(batch) {
            for kind in OpenKind::ALL {
                state.side_mut(kind).refused = None;
            }
        }
    }

    /// Pauses, resumes or cancels an import. None where it was asked for something already.
    pub fn control(
        &mut self,
        batch: &str,
        control: ImportControl,
        now: u64,
    ) -> Option<ImportRequest> {
        let known = self.batches.iter().find(|known| known.id == batch)?;
        let fits = match control {
            ImportControl::Pause => matches!(known.status, Status::Queued | Status::Running),
            ImportControl::Resume => known.status == Status::Paused,
            ImportControl::Cancel => !known.status.is_terminal(),
        };
        if !fits || !self.freshness(now).allows_changes() {
            return None;
        }
        let state = self.cards.entry(batch.to_string()).or_default();
        if state.asked.is_some() {
            return None;
        }
        self.last_id += 1;
        state.asked = Some((self.last_id, control));
        Some(ImportRequest {
            id: self.last_id,
            call: ImportCall::Control {
                batch: batch.to_string(),
                control,
            },
        })
    }

    /// Imports the song on the screen once more, the way `choice` says. None while another song
    /// of its import is on its way.
    pub fn import(
        &mut self,
        batch: &str,
        item: &str,
        choice: ImportChoice,
        now: u64,
    ) -> Option<ImportRequest> {
        let mode = self.batches.iter().find(|known| known.id == batch)?.mode;
        // An import that looks nothing up tries again with the tags the file has.
        let choice = match (mode, choice) {
            (LibraryImportMode::RegisterAsIs, ImportChoice::Auto) => ImportChoice::AsIs,
            (_, choice) => choice,
        };
        let action = LibraryImportResolveAction::Choose(choice);
        self.resolve(batch, item, action, Sent::Import, now)
    }

    /// Takes a song off the list. No file is touched.
    pub fn remove(&mut self, batch: &str, item: &str, now: u64) -> Option<ImportRequest> {
        let action = LibraryImportResolveAction::Dismiss;
        self.resolve(batch, item, action, Sent::Remove, now)
    }

    fn resolve(
        &mut self,
        batch: &str,
        item: &str,
        action: LibraryImportResolveAction,
        sent: Sent,
        now: u64,
    ) -> Option<ImportRequest> {
        let is_too_soon = |at: u64| now.saturating_sub(at) < SETTLES_MS;
        if !self.freshness(now).allows_changes() || self.changed_at.is_some_and(is_too_soon) {
            return None;
        }
        self.last_id += 1;
        let id = self.last_id;
        let state = self.cards.get_mut(batch)?;
        let kind = (OpenKind::ALL.into_iter())
            .find(|kind| state.side(*kind).place_of(item).is_some())
            .filter(|_| state.resolving.is_none())?;
        state.resolving = Some(Resolving {
            request: Some(id),
            item: item.to_string(),
            kind,
            sent,
            result: None,
        });
        Some(ImportRequest {
            id,
            call: ImportCall::Resolve {
                item: item.to_string(),
                action,
            },
        })
    }

    /// Takes the answer to a request. Says why it was refused, where its listener should know.
    /// An answer nobody waits for any more changes nothing.
    pub fn answer(
        &mut self,
        request: &ImportRequest,
        answer: Result<ImportAnswer, ImportRefusal>,
        now: u64,
    ) -> Result<(), ImportRefusal> {
        let before = self.shown_songs();
        let id = request.id;
        let heard = match &request.call {
            ImportCall::List => {
                self.answer_list(id, answer);
                Ok(())
            }
            ImportCall::Songs {
                batch,
                kind,
                offset,
                ..
            } => {
                self.answer_songs(id, batch, *kind, *offset as usize, answer, now);
                Ok(())
            }
            ImportCall::Control { batch, .. } => self.answer_control(id, batch, answer),
            ImportCall::Resolve { .. } => self.answer_resolve(id, answer, now),
        };
        self.catch_up();
        self.note_change(&before, now);
        heard
    }

    fn answer_list(&mut self, id: u64, answer: Result<ImportAnswer, ImportRefusal>) {
        if self.list_request != Some(id) {
            return;
        }
        self.list_request = None;
        let changed = std::mem::take(&mut self.changed);
        let listed = match answer {
            Ok(ImportAnswer::List(listed)) => listed,
            Ok(_) => return,
            Err(refusal) => {
                self.list_refused = Some(refusal);
                return;
            }
        };
        self.list_refused = None;
        self.has_list = true;
        let mut told = std::mem::replace(&mut self.batches, listed);
        told.retain(|batch| changed.contains(&batch.id));
        for batch in told {
            self.put_batch(batch);
        }
        let batches = &self.batches;
        (self.cards).retain(|id, _| batches.iter().any(|batch| batch.id == *id));
        for state in self.cards.values_mut() {
            for kind in OpenKind::ALL {
                let side = state.side_mut(kind);
                side.is_old = side.is_read;
                side.refused = None;
            }
        }
        self.settle_all();
    }

    fn answer_songs(
        &mut self,
        id: u64,
        batch: &str,
        kind: OpenKind,
        offset: usize,
        answer: Result<ImportAnswer, ImportRefusal>,
        now: u64,
    ) {
        let is_awaited = |state: &&mut CardState| state.side(kind).request == Some(id);
        let Some(state) = self.cards.get_mut(batch).filter(is_awaited) else {
            return;
        };
        let side = state.side_mut(kind);
        side.request = None;
        let detail = match answer {
            Ok(ImportAnswer::Detail(detail)) => detail,
            Ok(_) => return,
            Err(refusal) => {
                side.refused = Some(refusal);
                side.is_turning = false;
                side.again.clear();
                side.late.clear();
                state.release(kind);
                return;
            }
        };
        // The song that is on its way is on no list of the server.
        let is_sent = (state.resolving.as_ref()).is_some_and(|r| r.request.is_some());
        let side = state.side_mut(kind);
        if is_sent {
            side.is_old = side.is_read;
            side.again.clear();
            side.late.clear();
            return;
        }
        let is_whole = side.take_page(offset, detail.items, detail.total_matching_items, now);
        self.put_batch(detail.batch.clone());
        let Some(known) = self.batches.iter().find(|known| known.id == batch) else {
            return;
        };
        let Some(state) = self.cards.get_mut(batch).filter(|_| is_whole) else {
            return;
        };
        let count = kind.count(known);
        let side = state.side_mut(kind);
        let is_last = side.songs.len() as u64 >= side.total;
        let late = std::mem::take(&mut side.late);
        // Without newer numbers, no event told of anything the page does not have.
        let is_behind = *known != detail.batch;
        for item in late.iter().filter(|_| is_behind) {
            side.put(item, kind, now);
        }
        side.total = match is_last {
            true => side.songs.len() as u64,
            false => side.total.max(side.songs.len() as u64),
        };
        side.counted = count;
        side.is_old = is_behind && side.total != count;
        let next = side.at.as_ref().map_or(0, |(_, place)| place + 1);
        if std::mem::take(&mut side.is_turning) {
            if let Some(song) = side.songs.get(next) {
                side.at = Some((song.item.id.clone(), next));
            }
        }
        let shown = state.shown();
        let is_ours = state.release(kind);
        state.settle(known);
        if is_ours {
            state.count_turn(shown);
        }
    }

    fn answer_control(
        &mut self,
        id: u64,
        batch: &str,
        answer: Result<ImportAnswer, ImportRefusal>,
    ) -> Result<(), ImportRefusal> {
        let is_awaited = |state: &&mut CardState| state.asked.is_some_and(|(asked, _)| asked == id);
        let Some(state) = self.cards.get_mut(batch).filter(is_awaited) else {
            return Ok(());
        };
        state.asked = None;
        match answer {
            Ok(ImportAnswer::Batch(answered)) => {
                self.put_batch(*answered);
                self.settle(batch, None);
                Ok(())
            }
            Ok(_) => Ok(()),
            // It ended meanwhile, which the list says itself.
            Err(ImportRefusal::Said(TransferRefusal::MovedOn)) => {
                self.ask_list();
                Ok(())
            }
            Err(refusal) => Err(refusal),
        }
    }

    fn answer_resolve(
        &mut self,
        id: u64,
        answer: Result<ImportAnswer, ImportRefusal>,
        now: u64,
    ) -> Result<(), ImportRefusal> {
        let is_awaited = |state: &CardState| {
            (state.resolving.as_ref()).is_some_and(|resolving| resolving.request == Some(id))
        };
        let batch = (self.cards.iter())
            .find(|(_, state)| is_awaited(state))
            .map(|(batch, _)| batch.clone());
        let Some(batch) = batch else {
            return Ok(());
        };
        let (said, refusal) = match answer {
            Ok(ImportAnswer::Detail(detail)) => (Some(*detail), None),
            Ok(_) => (None, None),
            // Another device took care of it.
            Err(ImportRefusal::Said(TransferRefusal::MovedOn)) => (None, None),
            Err(refusal) => (None, Some(refusal)),
        };
        let items = said.map(|detail| {
            self.put_batch(detail.batch);
            detail.items
        });
        let Some(state) = self.cards.get_mut(&batch) else {
            return refusal.map_or(Ok(()), Err);
        };
        let shown = state.shown();
        if let Some(mut resolving) = state.resolving.take() {
            let told = (items.into_iter().flatten()).find(|item| item.id == resolving.item);
            match told.or_else(|| resolving.result.take()) {
                Some(item) => {
                    state.put(&item, now);
                }
                None => {
                    let side = state.side_mut(resolving.kind);
                    side.is_old = true;
                    side.refused = None;
                    // It is not sent again before it is known what became of it.
                    if refusal.is_none() {
                        resolving.request = None;
                        state.resolving = Some(resolving);
                    }
                }
            }
        }
        self.settle(&batch, None);
        if let Some(state) = self.cards.get_mut(&batch) {
            state.count_turn(shown);
        }
        refusal.map_or(Ok(()), Err)
    }

    fn state(&mut self, batch: &str) -> Option<&mut CardState> {
        self.cards.get_mut(batch)
    }

    fn ask(&mut self, call: ImportCall) -> u64 {
        self.last_id += 1;
        self.requests.push(ImportRequest {
            id: self.last_id,
            call,
        });
        self.last_id
    }

    /// An earlier request may have been answered before the connection opened.
    fn ask_list(&mut self) {
        self.changed.clear();
        (self.requests).retain(|request| request.call != ImportCall::List);
        self.list_request = Some(self.ask(ImportCall::List));
    }

    fn read_songs(&mut self) {
        let on_the_way = (self.cards.values())
            .flat_map(|state| OpenKind::ALL.map(|kind| state.side(kind).request.is_some()))
            .filter(|asked| *asked)
            .count();
        let mut wanted = vec![];
        for is_seen in [true, false] {
            for batch in &self.batches {
                let Some(state) = self.cards.get(&batch.id) else {
                    continue;
                };
                for kind in OpenKind::ALL {
                    let side = state.side(kind);
                    let is_awaited = (state.resolving.as_ref())
                        .is_some_and(|r| r.request.is_none() && r.kind == kind);
                    let is_wanted = is_awaited || self.is_shown && state.resolving.is_none();
                    if is_wanted
                        && (state.kind == Some(kind)) == is_seen
                        && side.needs_read(kind.count(batch))
                    {
                        wanted.push((batch.id.clone(), kind));
                    }
                }
            }
        }
        wanted.truncate(READS_AT_ONCE.saturating_sub(on_the_way));
        for (batch, kind) in wanted {
            let Some(side) = self.cards.get(&batch).map(|state| state.side(kind)) else {
                continue;
            };
            let offset = side.next_offset();
            // As many as there were, where they are read again.
            let left = side.songs.len().saturating_sub(offset);
            let id = self.ask(ImportCall::Songs {
                batch: batch.clone(),
                kind,
                offset: offset as u32,
                limit: left.clamp(PAGE, LARGEST_PAGE) as u32,
            });
            if let Some(state) = self.cards.get_mut(&batch) {
                state.side_mut(kind).request = Some(id);
            }
        }
    }

    fn put_batch(&mut self, batch: LibraryImportBatch) {
        self.cards.entry(batch.id.clone()).or_default();
        match self.batches.iter_mut().find(|known| known.id == batch.id) {
            Some(known) if is_newer(&batch, known) => *known = batch,
            Some(_) => {}
            None => {
                let place =
                    (self.batches).partition_point(|known| known.created_at > batch.created_at);
                self.batches.insert(place, batch);
            }
        }
    }

    fn settle(&mut self, batch: &str, item: Option<&LibraryImportItem>) {
        let known = self.batches.iter().find(|known| known.id == batch);
        if let (Some(known), Some(state)) = (known, self.cards.get_mut(batch)) {
            state.compare(known, item);
            state.settle(known);
        }
    }

    fn settle_all(&mut self) {
        for batch in &self.batches {
            self.cards
                .entry(batch.id.clone())
                .or_default()
                .settle(batch);
        }
    }

    /// Everything counts as fresh once the list and what is on the screen came over the
    /// connection that is open.
    fn catch_up(&mut self) {
        let is_old = |state: &CardState| {
            let side = state.kind.map(|kind| state.side(kind));
            side.is_some_and(|side| side.is_old && side.refused.is_none())
        };
        let is_waiting = self.list_request.is_some()
            || self.list_refused.is_some()
            || self.is_shown && self.cards.values().any(is_old);
        if self.is_connected && self.is_catching_up && !is_waiting {
            self.is_catching_up = false;
            self.watch.listed();
        }
    }
}

/// Whether `batch` was told after `known`. The server gives whole seconds, in which an import
/// goes on but never starts over.
fn is_newer(batch: &LibraryImportBatch, known: &LibraryImportBatch) -> bool {
    match batch.updated_at.cmp(&known.updated_at) {
        Ordering::Less => false,
        Ordering::Greater => true,
        Ordering::Equal => {
            batch.completed_units >= known.completed_units
                && (batch.status.is_terminal() || !known.status.is_terminal())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::failure::{Failure, FailureCode, RetryAdvice, Stage};
    use crate::import_card::ImportReason;
    use crate::library_import::{LibraryImportItemStatus as Item, LibraryImportOrigin};
    use OpenKind::{Failed, NeedsMatch};

    /// Stands in for the server: it answers from its own songs, and counts what it was asked.
    struct Server {
        batches: Vec<LibraryImportBatch>,
        items: Vec<LibraryImportItem>,
        second: u32,
        asked: Vec<ImportCall>,
    }

    fn batch(id: &str) -> LibraryImportBatch {
        LibraryImportBatch {
            id: id.into(),
            user_id: "u1".into(),
            target_folder_id: "f1".into(),
            target_path: "/music/library".into(),
            source_path: format!("/music/{id}"),
            mode: LibraryImportMode::TagAndOrganize,
            status: Status::Running,
            total_units: 0,
            total_files: 0,
            completed_units: 0,
            imported_units: 0,
            needs_decision_units: 0,
            skipped_units: 0,
            failed_units: 0,
            already_indexed_files: 0,
            origin: LibraryImportOrigin::Ui,
            error: None,
            created_at: "2026-12-22 10:00:00".into(),
            updated_at: "2026-12-22 10:00:00".into(),
            finished_at: None,
        }
    }

    impl Server {
        /// One import with a song in each of these states.
        fn new(songs: &[Item]) -> Self {
            let mut server = Self {
                batches: vec![],
                items: vec![],
                second: 0,
                asked: vec![],
            };
            server.add("one", songs);
            server
        }

        fn add(&mut self, id: &str, songs: &[Item]) {
            self.batches.insert(0, batch(id));
            for (seq, status) in songs.iter().enumerate() {
                self.items.push(LibraryImportItem {
                    id: format!("{id}-{seq}"),
                    batch_id: id.into(),
                    seq: seq as u64,
                    source_path: format!("/music/{id}/{seq}.flac"),
                    display_name: format!("{seq}.flac"),
                    is_album_dir: false,
                    file_count: 1,
                    status: *status,
                    skip_kind: None,
                    failure: None,
                    choices: None,
                    updated_at: String::new(),
                });
            }
            self.count(id);
        }

        fn count(&mut self, id: &str) {
            self.second += 1;
            let now = format!(
                "2026-12-22 10:{:02}:{:02}",
                self.second / 60,
                self.second % 60
            );
            let of = |status: &[Item]| {
                (self.items.iter())
                    .filter(|item| item.batch_id == id && status.contains(&item.status))
                    .count() as u64
            };
            let batch = self.batches.iter_mut().find(|batch| batch.id == id);
            let batch = batch.expect("a known import");
            batch.total_units = (self.items.iter()).filter(|i| i.batch_id == id).count() as u64;
            batch.needs_decision_units = of(&[Item::NeedsDecision]);
            batch.failed_units = of(&[Item::Failed]);
            batch.imported_units = of(&[Item::Imported]);
            batch.skipped_units = of(&[Item::Dismissed]);
            batch.completed_units = batch.total_units - of(&[Item::Pending, Item::Importing]);
            batch.updated_at = now;
        }

        fn batch(&mut self, id: &str) -> &mut LibraryImportBatch {
            (self.batches.iter_mut().find(|batch| batch.id == id)).expect("a known import")
        }

        fn item(&mut self, id: &str) -> &mut LibraryImportItem {
            (self.items.iter_mut().find(|item| item.id == id)).expect("a known song")
        }

        /// The song ends in this state. The event tells of it.
        fn ends(&mut self, id: &str, status: Item) -> LibraryImportEvent {
            let now = format!(
                "2026-12-22 11:{:02}:{:02}",
                self.second / 60,
                self.second % 60
            );
            let item = self.item(id);
            item.status = status;
            item.updated_at = now;
            let (item, batch) = (item.clone(), item.batch_id.clone());
            self.count(&batch);
            LibraryImportEvent {
                batch: self.batch(&batch).clone(),
                latest_item: Some(item),
            }
        }

        fn detail(&mut self, id: &str, status: Option<Item>, page: (u32, u32)) -> ImportAnswer {
            let matching: Vec<_> = (self.items.iter())
                .filter(|item| item.batch_id == id && status.is_none_or(|s| s == item.status))
                .cloned()
                .collect();
            let (offset, limit) = page;
            ImportAnswer::Detail(Box::new(LibraryImportBatchDetail {
                batch: self.batch(id).clone(),
                total_matching_items: matching.len() as u64,
                items: (matching.into_iter())
                    .skip(offset as usize)
                    .take(limit.min(200) as usize)
                    .collect(),
            }))
        }

        fn answer(&mut self, call: &ImportCall) -> ImportAnswer {
            self.asked.push(call.clone());
            match call {
                ImportCall::List => ImportAnswer::List(self.batches.clone()),
                ImportCall::Songs {
                    batch,
                    kind,
                    offset,
                    limit,
                } => self.detail(batch, Some(kind.status()), (*offset, *limit)),
                ImportCall::Control { batch, control } => {
                    let batch = batch.clone();
                    self.batch(&batch).status = match control {
                        ImportControl::Pause => Status::Paused,
                        ImportControl::Resume => Status::Running,
                        ImportControl::Cancel => Status::Cancelled,
                    };
                    self.count(&batch);
                    ImportAnswer::Batch(Box::new(self.batch(&batch).clone()))
                }
                ImportCall::Resolve { item, action } => {
                    let status = match action {
                        LibraryImportResolveAction::Dismiss => Item::Dismissed,
                        _ => Item::Imported,
                    };
                    self.ends(item, status);
                    let batch = self.item(item).batch_id.clone();
                    self.detail(&batch, None, (0, 50))
                }
            }
        }

        /// Answers everything `list` asks until it asks for nothing more.
        fn serve(&mut self, list: &mut ImportList) {
            for _ in 0..100 {
                let requests = list.requests();
                if requests.is_empty() {
                    return;
                }
                for request in requests {
                    let answer = self.answer(&request.call);
                    list.answer(&request, Ok(answer), 0).expect("no refusal");
                }
            }
            panic!("it never stops asking: {:?}", list.requests());
        }

        fn asked(&mut self) -> Vec<ImportCall> {
            std::mem::take(&mut self.asked)
        }
    }

    /// The list of a page that is open, with everything it reads at first.
    fn open_page(server: &mut Server) -> ImportList {
        let mut list = ImportList::default();
        list.start(0);
        list.connected();
        list.show(true);
        server.serve(&mut list);
        list
    }

    fn songs(needs_match: usize, failed: usize) -> Vec<Item> {
        let mut songs = vec![Item::NeedsDecision; needs_match];
        songs.resize(needs_match + failed, Item::Failed);
        songs
    }

    fn open(list: &ImportList) -> Option<OpenSongs> {
        list.view(0)
            .cards
            .into_iter()
            .next()
            .and_then(|card| card.open)
    }

    /// What the card shows: the kind, the song and its place among how many.
    fn shown(list: &ImportList) -> Option<(OpenKind, String, u64, u64)> {
        let open = open(list)?;
        let id = open
            .song
            .as_ref()
            .map_or("none".into(), |song| song.id.clone());
        Some((open.kind, id, open.place, open.total()))
    }

    fn is(
        kind: OpenKind,
        id: &str,
        place: u64,
        total: u64,
    ) -> Option<(OpenKind, String, u64, u64)> {
        Some((kind, id.into(), place, total))
    }

    fn page(kind: OpenKind, offset: u32, limit: u32) -> ImportCall {
        ImportCall::Songs {
            batch: "one".into(),
            kind,
            offset,
            limit,
        }
    }

    /// Long enough after everything that comes at 0.
    fn try_again(list: &mut ImportList, item: &str) -> Option<ImportRequest> {
        list.import("one", item, ImportChoice::Auto, SETTLES_MS)
    }

    fn moved_on() -> ImportRefusal {
        ImportRefusal::Said(TransferRefusal::MovedOn)
    }

    #[test]
    fn songs_are_counted_from_the_list_alone_and_read_once_they_are_on_a_screen() {
        let mut server = Server::new(&songs(2, 1));
        server.add("two", &songs(0, 3));
        server.add("three", &[Item::Imported]);
        let mut list = ImportList::default();
        list.start(0);
        assert_eq!(
            list.requests(),
            [],
            "nothing is asked before there is a connection"
        );
        assert_eq!(list.view(0).load, ImportsLoad::Loading);
        list.connected();
        server.serve(&mut list);
        assert_eq!(server.asked(), [ImportCall::List]);
        assert_eq!(list.open_songs(), 6);
        assert!(!list.view(0).is_held);
        assert_eq!(shown(&list).map(|s| s.1), None, "the newest needs nothing");

        list.show(true);
        server.serve(&mut list);
        assert_eq!(
            server.asked().len(),
            3,
            "one for each kind of the two imports"
        );
        let cards = list.view(0).cards;
        let ids: Vec<&str> = cards.iter().map(|card| card.id.as_str()).collect();
        assert_eq!(ids, ["three", "two", "one"], "newest first");
        list.show(false);
        list.show(true);
        assert_eq!(list.requests(), []);
    }

    #[test]
    fn a_song_that_was_solved_makes_room_for_the_next_then_the_other_kind_then_nothing() {
        let mut server = Server::new(&songs(2, 1));
        let mut list = open_page(&mut server);
        assert_eq!(shown(&list), is(NeedsMatch, "one-0", 1, 2));
        for (solved, next) in [
            ("one-0", is(NeedsMatch, "one-1", 1, 1)),
            ("one-1", is(Failed, "one-2", 1, 1)),
            ("one-2", None),
        ] {
            let turn = list.view(0).cards[0].turn;
            let before = shown(&list);
            let request = try_again(&mut list, solved).expect("a request");
            assert_eq!(open(&list).unwrap().song.unwrap().sent, Some(Sent::Import));
            assert_eq!(try_again(&mut list, solved), None, "never sent twice");
            assert_eq!(list.remove("one", solved, SETTLES_MS), None);

            // The event is there before the answer. The song and its number stay until then.
            let answer = server.answer(&request.call);
            let event = LibraryImportEvent {
                batch: server.batch("one").clone(),
                latest_item: Some(server.item(solved).clone()),
            };
            list.event(event, 0);
            server.serve(&mut list);
            assert_eq!(shown(&list), before);
            assert_eq!(list.view(0).cards[0].turn, turn);

            assert_eq!(list.answer(&request, Ok(answer), 0), Ok(()));
            assert_eq!(shown(&list), next);
            assert_eq!(list.view(0).cards[0].turn, turn + 1);
        }
        assert_eq!(list.open_songs(), 0);
        assert_eq!(list.view(0).cards[0].imported, 3);
    }

    #[test]
    fn a_song_taken_off_the_list_is_marked_and_never_imported() {
        let mut server = Server::new(&songs(0, 1));
        let mut list = open_page(&mut server);
        let request = (list.remove("one", "one-0", SETTLES_MS)).expect("a request");
        let item = "one-0".to_string();
        let action = LibraryImportResolveAction::Dismiss;
        assert_eq!(request.call, ImportCall::Resolve { item, action });
        let answer = server.answer(&request.call);
        assert_eq!(list.answer(&request, Ok(answer), SETTLES_MS), Ok(()));
        let card = &list.view(SETTLES_MS).cards[0];
        assert_eq!((card.imported, card.skipped), (0, 1));
        assert_eq!(list.open_songs(), 0);
    }

    #[test]
    fn a_press_right_after_another_song_took_the_place_does_not_count() {
        let mut server = Server::new(&songs(0, 3));
        let mut list = open_page(&mut server);
        let request = try_again(&mut list, "one-0").expect("a request");
        let answer = server.answer(&request.call);
        list.answer(&request, Ok(answer), 5_000).unwrap();
        assert_eq!(shown(&list), is(Failed, "one-1", 1, 2));
        assert_eq!(list.remove("one", "one-1", 5_499), None);
        assert_eq!(list.import("one", "one-1", ImportChoice::Auto, 5_499), None);

        // The same when another device dealt with it.
        let event = server.ends("one-1", Item::Imported);
        list.event(event, 6_000);
        assert_eq!(shown(&list), is(Failed, "one-2", 1, 1));
        assert_eq!(list.remove("one", "one-2", 6_499), None);
        assert!(list.remove("one", "one-2", 6_500).is_some());
    }

    #[test]
    fn a_song_behind_the_first_answers_is_read_again_before_it_can_be_sent_again() {
        let mut songs = vec![Item::Imported; 60];
        songs.extend([Item::Failed, Item::Failed]);
        let mut server = Server::new(&songs);
        let mut list = open_page(&mut server);
        assert_eq!(shown(&list), is(Failed, "one-60", 1, 2));
        server.asked();

        let request = try_again(&mut list, "one-60").expect("a request");
        let answer = server.answer(&request.call);
        // It failed once more, which the first fifty songs of the answer do not say.
        server.ends("one-60", Item::Failed);
        assert_eq!(list.answer(&request, Ok(answer), 0), Ok(()));
        assert_eq!(try_again(&mut list, "one-60"), None);
        assert_eq!(open(&list).unwrap().song.unwrap().sent, Some(Sent::Import));
        server.asked();
        server.serve(&mut list);
        assert_eq!(server.asked(), [page(Failed, 0, 50)]);
        assert_eq!(shown(&list), is(Failed, "one-60", 1, 2));
        assert!(try_again(&mut list, "one-60").is_some());
    }

    #[test]
    fn a_song_another_device_solved_goes_without_a_word_and_other_refusals_are_told() {
        let mut server = Server::new(&songs(2, 0));
        let mut list = open_page(&mut server);
        let request = try_again(&mut list, "one-0").expect("a request");
        server.ends("one-0", Item::Imported);
        assert_eq!(list.answer(&request, Err(moved_on()), 0), Ok(()));
        server.serve(&mut list);
        assert_eq!(shown(&list), is(NeedsMatch, "one-1", 1, 1));
        assert_eq!(list.view(0).cards[0].turn, 1);

        let request = try_again(&mut list, "one-1").expect("a request");
        let refusal = ImportRefusal::Said(TransferRefusal::LinkUnusable);
        assert_eq!(list.answer(&request, Err(refusal), 0), Err(refusal));
        server.serve(&mut list);
        assert_eq!(shown(&list), is(NeedsMatch, "one-1", 1, 1));

        // Without an answer nobody knows what became of it, so it is read again.
        let request = try_again(&mut list, "one-1").expect("a request");
        server.ends("one-1", Item::Imported);
        let none = ImportRefusal::NoAnswer;
        assert_eq!(list.answer(&request, Err(none), 0), Err(none));
        server.serve(&mut list);
        assert_eq!(shown(&list), None);
    }

    #[test]
    fn new_results_do_not_change_the_song_on_the_screen() {
        let mut all = vec![Item::Pending; 6];
        all[2] = Item::Failed;
        let mut server = Server::new(&all);
        let mut list = open_page(&mut server);
        assert_eq!(shown(&list), is(Failed, "one-2", 1, 1));

        list.event(server.ends("one-0", Item::Failed), 0);
        assert_eq!(shown(&list), is(Failed, "one-2", 2, 2));
        list.event(server.ends("one-1", Item::NeedsDecision), 0);
        assert_eq!(shown(&list), is(Failed, "one-2", 2, 2));
        assert_eq!(open(&list).unwrap().needs_match, 1);
        list.event(server.ends("one-3", Item::Imported), 0);
        assert_eq!(server.asked().len(), 2, "events bring their songs along");
        assert_eq!(list.requests(), []);

        // Another device solves the one on the screen.
        list.event(server.ends("one-2", Item::Imported), 0);
        assert_eq!(shown(&list), is(Failed, "one-0", 1, 1));
        assert_eq!(list.view(0).cards[0].turn, 0, "the listener did nothing");
        list.event(server.ends("one-0", Item::Imported), 0);
        assert_eq!(shown(&list), is(NeedsMatch, "one-1", 1, 1));
    }

    #[test]
    fn a_failed_song_that_now_needs_a_match_stays_on_the_screen() {
        let mut server = Server::new(&songs(0, 2));
        let mut list = open_page(&mut server);
        let request = try_again(&mut list, "one-0").expect("a request");
        let mut answer = server.answer(&request.call);
        server.ends("one-0", Item::NeedsDecision);
        if let ImportAnswer::Detail(detail) = &mut answer {
            detail.batch = server.batch("one").clone();
            detail.items = server.items.clone();
        }
        assert_eq!(list.answer(&request, Ok(answer), 0), Ok(()));
        assert_eq!(shown(&list), is(NeedsMatch, "one-0", 1, 1));
        assert_eq!(open(&list).unwrap().failed, 1);
        assert_eq!(list.view(0).cards[0].turn, 0);
    }

    #[test]
    fn the_kind_a_listener_picked_stays_and_a_page_opens_on_what_needs_a_match() {
        let mut server = Server::new(&songs(1, 1));
        let mut list = open_page(&mut server);
        list.show_kind("one", Failed);
        list.show(false);
        list.show(true);
        assert_eq!(shown(&list), is(Failed, "one-1", 1, 1));

        let mut server = Server::new(&[Item::Pending, Item::Failed]);
        let mut list = open_page(&mut server);
        list.event(server.ends("one-0", Item::NeedsDecision), 0);
        assert_eq!(shown(&list), is(Failed, "one-1", 1, 1));
        list.show(false);
        list.show(true);
        assert_eq!(shown(&list), is(NeedsMatch, "one-0", 1, 1));
    }

    #[test]
    fn thousands_of_songs_are_read_page_by_page_as_the_listener_gets_there() {
        let mut server = Server::new(&songs(130, 4_000));
        let mut list = open_page(&mut server);
        assert_eq!(server.asked().len(), 3, "the list and a page of each kind");
        assert_eq!(shown(&list), is(NeedsMatch, "one-0", 1, 130));
        list.turn("one", false);
        assert_eq!(shown(&list), is(NeedsMatch, "one-0", 1, 130));
        for place in 1..130 {
            list.turn("one", true);
            server.serve(&mut list);
            let id = format!("one-{place}");
            assert_eq!(shown(&list), is(NeedsMatch, &id, place + 1, 130));
        }
        let pages = [page(NeedsMatch, 49, 50), page(NeedsMatch, 98, 50)];
        assert_eq!(server.asked(), pages);
        list.turn("one", true);
        assert_eq!(shown(&list), is(NeedsMatch, "one-129", 130, 130));
    }

    #[test]
    fn an_arrow_waits_for_a_page_that_is_late() {
        let mut server = Server::new(&songs(60, 0));
        let mut list = open_page(&mut server);
        for _ in 0..49 {
            list.turn("one", true);
        }
        let request = list.requests().remove(0);
        list.turn("one", true);
        assert_eq!(shown(&list), is(NeedsMatch, "one-49", 50, 60));
        assert!(open(&list).unwrap().is_turning);
        // Meanwhile the import goes on, behind what is read and before it.
        list.event(server.ends("one-55", Item::Imported), 0);
        list.event(server.ends("one-3", Item::Imported), 0);
        let answer = server.answer(&request.call);
        list.answer(&request, Ok(answer), 0).unwrap();
        server.serve(&mut list);
        assert_eq!(
            shown(&list).map(|s| (s.1, s.3)),
            Some(("one-50".into(), 58))
        );
        assert!(!open(&list).unwrap().is_turning);
    }

    #[test]
    fn an_import_of_thousands_of_files_asks_for_nothing_while_it_goes_well() {
        let mut server = Server::new(&vec![Item::Pending; 3_000]);
        let mut list = open_page(&mut server);
        assert_eq!(server.asked(), [ImportCall::List]);
        for nth in 0..3_000 {
            let status = match nth % 100 {
                7 => Item::Failed,
                9 => Item::NeedsDecision,
                _ => Item::Imported,
            };
            list.event(server.ends(&format!("one-{nth}"), status), 0);
            server.serve(&mut list);
        }
        assert_eq!(server.asked(), []);
        let card = &list.view(0).cards[0];
        assert_eq!((card.imported, list.open_songs()), (2_940, 60));
        assert_eq!(shown(&list), is(Failed, "one-7", 1, 30));
    }

    #[test]
    fn what_happened_without_a_connection_is_read_again_before_anything_can_be_changed() {
        let mut server = Server::new(&songs(3, 0));
        let mut list = open_page(&mut server);
        server.asked();
        list.disconnected(1_000);
        assert!(!list.view(1_500).is_held, "a short gap is not told");
        assert_eq!(list.changes_in(1_500), Some(500));
        assert!(list.view(2_000).is_held && list.view(2_000).is_offline);
        assert_eq!(
            shown(&list),
            is(NeedsMatch, "one-0", 1, 3),
            "what was there stays"
        );
        assert_eq!(list.import("one", "one-0", ImportChoice::Auto, 2_000), None);
        assert_eq!(list.control("one", ImportControl::Pause, 2_000), None);

        // The server started over, and another device solved a song.
        server.ends("one-0", Item::Imported);
        server.batch("one").status = Status::Paused;
        list.connected();
        let listing = list.requests();
        assert_eq!(listing.len(), 1);
        let answer = server.answer(&listing[0].call);
        list.answer(&listing[0], Ok(answer), 3_000).unwrap();
        assert!(list.view(3_000).is_held, "its songs are still the old ones");
        assert!(!list.view(3_000).is_offline);
        server.serve(&mut list);
        assert!(!list.view(3_000).is_held);
        assert_eq!(list.view(3_000).cards[0].status, Status::Paused);
        assert_eq!(shown(&list), is(NeedsMatch, "one-1", 1, 2));
        assert_eq!(server.asked(), [ImportCall::List, page(NeedsMatch, 0, 50)]);
    }

    #[test]
    fn old_news_never_undo_newer_ones() {
        let mut server = Server::new(&songs(1, 0));
        let mut list = open_page(&mut server);
        let old = server.batch("one").clone();
        server.batch("one").status = Status::Completed;
        let done = server.batch("one").clone();
        let event = |batch: &LibraryImportBatch| LibraryImportEvent {
            batch: batch.clone(),
            latest_item: None,
        };
        // Within the same second an import can end, but not start over.
        list.event(event(&done), 0);
        list.event(event(&old), 0);
        assert_eq!(list.view(0).cards[0].status, Status::Completed);

        // An event that comes while the list is on its way is newer than the list.
        list.refresh();
        let request = list.requests().remove(0);
        let listed = server.answer(&request.call);
        let solved = server.ends("one-0", Item::Imported);
        server.add("two", &songs(0, 1));
        let started = event(server.batch("two"));
        list.event(solved, 0);
        list.event(started, 0);
        list.answer(&request, Ok(listed), 0).unwrap();
        server.serve(&mut list);
        assert_eq!(list.view(0).cards.len(), 2);
        assert_eq!(list.open_songs(), 1);
        assert_eq!(list.view(0).cards[1].open, None);
    }

    #[test]
    fn an_import_started_here_shows_at_once_and_its_end_is_told_once() {
        let mut server = Server::new(&songs(0, 0));
        server.batch("one").status = Status::Completed;
        let mut list = open_page(&mut server);
        assert_eq!(list.running(), None);

        server.add("two", &[Item::Pending]);
        list.started(server.batch("two").clone(), 0);
        assert_eq!(list.view(0).cards.len(), 2);
        assert_eq!(list.running().map(|batch| batch.id.as_str()), Some("two"));

        let mut ends = |id: &str, status| {
            server.batch(id).status = status;
            LibraryImportEvent {
                batch: server.batch(id).clone(),
                latest_item: None,
            }
        };
        assert!(!list.is_finished_by(&ends("two", Status::Cancelled)));
        // It ended before this page opened.
        assert!(!list.is_finished_by(&ends("one", Status::Completed)));
        let done = ends("two", Status::Completed);
        assert!(list.is_finished_by(&done));
        list.event(done.clone(), 0);
        assert!(!list.is_finished_by(&done));
        assert_eq!(list.running(), None);
    }

    #[test]
    fn answers_for_an_account_that_signed_out_are_dropped() {
        let mut server = Server::new(&songs(1, 0));
        let mut list = ImportList::default();
        list.start(0);
        list.connected();
        list.show(true);
        let old = list.requests().remove(0);
        list.stop();
        assert_eq!(list.freshness(0), Freshness::Off);
        list.start(0);
        list.connected();
        let answer = server.answer(&old.call);
        list.answer(&old, Ok(answer), 0).unwrap();
        assert_eq!(list.view(0).cards, []);
        assert_eq!(
            list.requests().len(),
            1,
            "the new account still waits for its own"
        );
    }

    #[test]
    fn a_list_that_did_not_come_says_so_and_one_that_did_stays() {
        let mut server = Server::new(&songs(1, 0));
        let refusal = ImportRefusal::Said(TransferRefusal::Other);
        let refuse = |list: &mut ImportList, refusal| {
            let request = list.requests().remove(0);
            list.answer(&request, Err(refusal), 0).unwrap();
        };
        let mut list = ImportList::default();
        list.start(0);
        list.connected();
        refuse(&mut list, refusal);
        assert_eq!(list.view(0).load, ImportsLoad::Failed(refusal));
        list.refresh();
        assert_eq!(list.view(0).load, ImportsLoad::Loading);
        server.serve(&mut list);
        list.refresh();
        refuse(&mut list, refusal);
        let view = list.view(0);
        assert_eq!((view.load, view.refresh_failed), (ImportsLoad::Known, true));
        assert_eq!(view.cards.len(), 1);
        list.refresh();
        server.serve(&mut list);
        assert!(!list.view(0).refresh_failed);
    }

    #[test]
    fn songs_that_could_not_be_read_are_asked_for_again_only_when_the_listener_says_so() {
        let mut server = Server::new(&songs(1, 0));
        let mut list = ImportList::default();
        list.start(0);
        list.connected();
        server.serve(&mut list);
        list.show(true);
        let request = list.requests().remove(0);
        list.answer(&request, Err(ImportRefusal::NoAnswer), 0)
            .unwrap();
        assert_eq!(list.requests(), []);
        let unread = open(&list).unwrap();
        assert_eq!(unread.load_refused, Some(ImportRefusal::NoAnswer));
        assert_eq!((unread.total(), unread.song), (1, None));
        list.read_again("one");
        server.serve(&mut list);
        assert_eq!(shown(&list), is(NeedsMatch, "one-0", 1, 1));
    }

    #[test]
    fn an_import_is_asked_for_one_thing_at_a_time_and_says_why_not() {
        let mut server = Server::new(&songs(1, 0));
        let mut list = open_page(&mut server);
        assert_eq!(list.control("one", ImportControl::Resume, 0), None);
        let request = list
            .control("one", ImportControl::Pause, 0)
            .expect("a request");
        assert_eq!(list.control("one", ImportControl::Pause, 0), None);
        assert_eq!(list.control("one", ImportControl::Cancel, 0), None);
        assert_eq!(list.view(0).cards[0].asked, Some(ImportControl::Pause));
        let answer = server.answer(&request.call);
        assert_eq!(list.answer(&request, Ok(answer), 0), Ok(()));
        let card = &list.view(0).cards[0];
        assert_eq!((card.status, card.asked), (Status::Paused, None));

        let request = list
            .control("one", ImportControl::Resume, 0)
            .expect("a request");
        let details = Failure::new(
            FailureCode::AlreadyRunning,
            Stage::Import,
            RetryAdvice::SameSourceLater,
            "A library import is already running for this user",
        );
        let refusal = ImportRefusal::of(&serde_json::to_value(details).unwrap());
        assert_eq!(refusal, ImportRefusal::AnotherRunning);
        assert_eq!(list.answer(&request, Err(refusal), 0), Err(refusal));
        assert_eq!(list.view(0).cards[0].asked, None);

        // It ended on another device: the list says so, not the button.
        let request = list
            .control("one", ImportControl::Cancel, 0)
            .expect("a request");
        server.batch("one").status = Status::Cancelled;
        server.count("one");
        assert_eq!(list.answer(&request, Err(moved_on()), 0), Ok(()));
        server.serve(&mut list);
        assert_eq!(list.view(0).cards[0].status, Status::Cancelled);
        assert_eq!(list.control("one", ImportControl::Cancel, 0), None);
    }

    #[test]
    fn an_import_without_a_lookup_tries_again_with_the_tags_the_file_has() {
        let mut server = Server::new(&songs(0, 1));
        server.batch("one").mode = LibraryImportMode::RegisterAsIs;
        let mut list = open_page(&mut server);
        let request = try_again(&mut list, "one-0").expect("a request");
        let action = LibraryImportResolveAction::Choose(ImportChoice::AsIs);
        let item = "one-0".to_string();
        assert_eq!(request.call, ImportCall::Resolve { item, action });
    }

    #[test]
    fn a_wait_counts_from_when_the_song_was_first_seen() {
        let mut server = Server::new(&songs(0, 1));
        let failure = Failure::new(
            FailureCode::ImportLookupFailed,
            Stage::Import,
            RetryAdvice::SameSourceLater,
            "MusicBrainz answered 503",
        );
        server.item("one-0").failure = Some(failure.with_retry_after(40));
        let mut list = open_page(&mut server);
        let song = |list: &ImportList| open(list).unwrap().song.unwrap();
        assert_eq!(song(&list).ready_at, Some(40_000));
        assert_eq!(song(&list).reason, ImportReason::LookupDown);
        list.connected();
        let request = list.requests().remove(0);
        let answer = server.answer(&request.call);
        list.answer(&request, Ok(answer), 9_000).unwrap();
        let request = list.requests().remove(0);
        let answer = server.answer(&request.call);
        list.answer(&request, Ok(answer), 9_000).unwrap();
        assert_eq!(
            song(&list).ready_at,
            Some(40_000),
            "reading it again starts nothing over"
        );
    }

    /// Whatever two devices do, however late the answers are and wherever the connection breaks:
    /// once it is quiet, the page shows what the server has.
    #[test]
    fn a_page_ends_with_the_truth_of_the_server_whatever_happened_on_the_way() {
        for seed in 1..400_u64 {
            let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
            let mut roll = move |sides: u64| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                state % sides
            };
            let of = |roll: u64| match roll {
                0..=3 => Item::NeedsDecision,
                4..=6 => Item::Failed,
                7 => Item::Pending,
                _ => Item::Imported,
            };
            let all: Vec<Item> = (0..40 + roll(160)).map(|_| of(roll(9))).collect();
            let mut server = Server::new(&all);
            let mut list = ImportList::default();
            list.start(0);
            list.connected();
            list.show(true);
            let mut is_connected = true;
            let mut events = vec![];
            let mut requests: Vec<ImportRequest> = vec![];
            let mut answers = vec![];
            for _ in 0..300 {
                requests.extend(list.requests());
                match roll(8) {
                    0 | 1 => {
                        let id = format!("one-{}", roll(all.len() as u64));
                        let event = server.ends(&id, of(roll(9)));
                        if is_connected {
                            events.push(event);
                        }
                    }
                    2 if !events.is_empty() => list.event(events.remove(0), 0),
                    3 if !requests.is_empty() => {
                        let request = requests.remove(roll(requests.len() as u64) as usize);
                        let answer = match roll(6) {
                            0 => Err(ImportRefusal::NoAnswer),
                            _ => Ok(server.answer(&request.call)),
                        };
                        answers.push((request, answer));
                    }
                    4 if !answers.is_empty() => {
                        let nth = roll(answers.len() as u64) as usize;
                        let (request, answer) = answers.remove(nth);
                        list.answer(&request, answer, 0).ok();
                    }
                    5 => {
                        list.turn("one", roll(4) > 0);
                        if roll(5) == 0 {
                            list.show_kind("one", OpenKind::ALL[roll(2) as usize]);
                        }
                    }
                    6 => {
                        if let Some(song) = open(&list).and_then(|open| open.song) {
                            requests.extend(try_again(&mut list, &song.id));
                            assert_eq!(try_again(&mut list, &song.id), None, "seed {seed}");
                        }
                    }
                    7 if roll(6) == 0 => {
                        is_connected = !is_connected;
                        events.clear();
                        match is_connected {
                            true => list.connected(),
                            false => list.disconnected(0),
                        }
                    }
                    _ => {}
                }
            }
            if !is_connected {
                list.connected();
            }
            for event in events {
                list.event(event, 0);
            }
            for (request, answer) in answers {
                list.answer(&request, answer, 0).ok();
            }
            for request in requests {
                let answer = server.answer(&request.call);
                list.answer(&request, Ok(answer), 0).ok();
            }
            // Its listener asks again for what could not be had.
            list.refresh();
            list.read_again("one");
            server.serve(&mut list);

            assert!(!list.view(0).is_held, "seed {seed}");
            let known = server.batch("one").clone();
            assert_eq!(list.batches(), std::slice::from_ref(&known), "seed {seed}");
            for kind in OpenKind::ALL {
                list.show_kind("one", kind);
                server.serve(&mut list);
                let place = open(&list).filter(|open| open.kind == kind);
                for _ in 1..place.map_or(1, |open| open.place) {
                    list.turn("one", false);
                }
                let mut seen = vec![];
                while let Some(open) = open(&list).filter(|open| open.kind == kind) {
                    assert_eq!(open.total(), kind.count(&known), "seed {seed}");
                    seen.push(open.song.clone().expect("a song").id);
                    if open.place == open.total() {
                        break;
                    }
                    list.turn("one", true);
                    server.serve(&mut list);
                }
                let truth: Vec<String> = (server.items.iter())
                    .filter(|item| item.status == kind.status())
                    .map(|item| item.id.clone())
                    .collect();
                assert_eq!(seen, truth, "seed {seed} {kind:?}");
            }
        }
    }
}
