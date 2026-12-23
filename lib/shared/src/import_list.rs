//! The library imports of one account as a client knows them: what the server listed, what its
//! events changed since, the open songs around the one on the screen, and which of them that is.
//! It asks the server for nothing itself. Whoever holds it sends `requests` and hands the answers
//! back.

use std::cmp::Ordering;
use std::collections::HashMap;

use crate::download::ImportChoice;
use crate::freshness::{Freshness, FreshnessWatch};
use crate::import_card::{
    control_of, open_songs, tell_apart, ImportCard, ImportControl, ImportReason, ImportRefusal,
    ImportSong, OpenKind, OpenSongs, Sent,
};
use crate::library_import::{
    LibraryImportBatch, LibraryImportBatchDetail, LibraryImportBatchStatus as Status,
    LibraryImportEvent, LibraryImportItem, LibraryImportItemStatus as ItemStatus,
    LibraryImportMode, LibraryImportResolveAction,
};
use crate::transfers::{TransferAction, TransferRefusal};

/// Open songs read at once.
const PAGE: usize = 50;
/// How near the last song that is kept the next page is asked for.
const READ_AHEAD: usize = 5;
/// Songs kept on each side of the one on the screen.
const KEPT: usize = 2 * PAGE;
/// Imports whose songs are read at the same time.
const READS_AT_ONCE: usize = 4;
/// A press this soon after a button changed was meant for what stood there before.
const SETTLES_MS: u64 = 500;
/// The pauses before a list that did not come is asked for again. The last one repeats.
const PAUSES_MS: [u64; 4] = [2_000, 5_000, 10_000, 30_000];
/// An old server does not greet a connection.
const GREETS_WITHIN_MS: u64 = 3_000;
/// How long numbers of the same second may contradict each other.
const DOUBT_MS: u64 = 1_000;

/// The most songs the server gives in one answer. It never works on that many.
pub const MOST_AT_ONCE: u32 = 200;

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
    /// The songs of one import that the server works on, `MOST_AT_ONCE` at the most.
    Working { batch: String },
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
    /// The answer to `Songs`, `Working` and `Resolve`.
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

/// A song its listener dealt with, once it needs nothing more.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Solved {
    /// Another number for each of them.
    pub nth: u32,
    pub batch: String,
    pub item: String,
    pub title: String,
    /// Otherwise it only left the list.
    pub is_imported: bool,
}

/// What a client shows.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ImportsView {
    pub load: ImportsLoad,
    /// Why the server did not list them again. What is shown was known before.
    pub refresh_refused: Option<ImportRefusal>,
    /// Its listener waits for a new list.
    pub is_refreshing: bool,
    /// What is shown is old, so nothing on it may be changed.
    pub is_held: bool,
    /// The connection is gone, so the server cannot be asked for anything.
    pub is_offline: bool,
    pub cards: Vec<ImportCard>,
    /// How many songs of all imports need their listener.
    pub open_songs: u64,
    /// The last one, also when the card of its import left with it.
    pub solved: Option<Solved>,
}

impl ImportsView {
    /// How many imports are not over.
    pub fn unfinished(&self) -> usize {
        let is_going = |card: &&ImportCard| !card.status.is_terminal();
        self.cards.iter().filter(is_going).count()
    }

    /// Whether one brings songs right now.
    pub fn is_running(&self) -> bool {
        (self.cards.iter()).any(|card| matches!(card.status, Status::Queued | Status::Running))
    }
}

#[derive(Debug, Clone, PartialEq)]
struct OpenSong {
    item: LibraryImportItem,
    seen_at: u64,
}

/// The song on the screen, and its place among all of its kind.
#[derive(Debug, Clone, PartialEq)]
struct At {
    id: String,
    seq: u64,
    place: usize,
}

/// Which page was asked for: the one around the song on the screen, or one that goes on from the
/// songs that are kept, at their end or in front of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Read {
    Around,
    On,
    Back,
}

/// The songs of one kind of one import, in the order of the server.
#[derive(Debug, Clone, Default, PartialEq)]
struct Side {
    /// The ones around the song on the screen, without a gap.
    songs: Vec<OpenSong>,
    /// The place of the first of them.
    start: usize,
    /// How many there are.
    total: u64,
    /// How many more its import counts. Another device can have some on their way.
    excess: i64,
    is_read: bool,
    /// They have to be read again.
    is_old: bool,
    /// Where the song on the screen has to be looked for.
    look_at: Option<usize>,
    /// What events said while a page was on its way.
    late: Vec<LibraryImportItem>,
    request: Option<(u64, Read)>,
    refused: Option<ImportRefusal>,
    /// The page that was refused is due once more.
    is_due: bool,
    /// Kept while no songs are.
    at: Option<At>,
    /// Its listener turned to the next song, or to the one before, which is not there yet.
    turning: Option<bool>,
}

impl Side {
    fn end(&self) -> usize {
        self.start + self.songs.len()
    }

    fn has_the_last(&self) -> bool {
        self.end() as u64 >= self.total
    }

    fn nth_of(&self, id: &str) -> Option<usize> {
        self.songs.iter().position(|song| song.item.id == id)
    }

    fn at_place(&self, place: usize) -> Option<&OpenSong> {
        self.songs.get(place.checked_sub(self.start)?)
    }

    fn shown(&self) -> Option<&OpenSong> {
        self.at_place(self.at.as_ref()?.place)
    }

    fn next_read(&self, count: u64) -> Option<Read> {
        if self.request.is_some() || self.refused.is_some() && !self.is_due {
            return None;
        }
        let place = self.at.as_ref().map_or(0, |at| at.place);
        if !self.is_read || self.is_old || self.songs.is_empty() && self.total > 0 {
            let is_any = count > 0 || self.total > 0;
            return is_any.then_some(Read::Around);
        }
        if !self.has_the_last() && place + READ_AHEAD >= self.end() {
            return Some(Read::On);
        }
        (place < self.start + READ_AHEAD && self.start > 0).then_some(Read::Back)
    }

    /// Where this page starts, and how long it is. It shares a song with those that are kept, to
    /// see that the list of the server did not move.
    fn page_of(&self, read: Read) -> (usize, usize) {
        match read {
            Read::Around => {
                let place = self.at.as_ref().map_or(0, |at| at.place);
                let offset = self.look_at.unwrap_or(place.saturating_sub(PAGE / 2));
                (offset, PAGE)
            }
            Read::On => (self.end().saturating_sub(1), PAGE),
            Read::Back => {
                let offset = (self.start + 1).saturating_sub(PAGE);
                (offset, self.start + 1 - offset)
            }
        }
    }

    /// They could not be read again.
    fn is_stale(&self) -> bool {
        self.is_old && self.refused.is_some()
    }

    /// How many there are, for the listener.
    fn shown_total(&self, count: u64) -> u64 {
        match self.is_read {
            true => self.total.max(self.end() as u64),
            false => count,
        }
    }

    /// Keeps the song on the screen, or takes the one that moved up to its place, and lets go of
    /// those far from it.
    fn settle(&mut self) {
        if !self.is_read {
            return;
        }
        let Some(last) = self.songs.len().checked_sub(1) else {
            self.at = self.at.take().filter(|_| self.total > 0);
            return;
        };
        let nth = self.at.as_ref().map_or(0, |at| {
            let is_before = |song: &OpenSong| song.item.seq < at.seq;
            let moved_up = || self.songs.partition_point(is_before).min(last);
            self.nth_of(&at.id).unwrap_or_else(moved_up)
        });
        let item = &self.songs[nth].item;
        self.at = Some(At {
            id: item.id.clone(),
            seq: item.seq,
            place: self.start + nth,
        });
        let far = nth.saturating_sub(KEPT);
        self.songs.truncate(nth + KEPT + 1);
        self.songs.drain(..far);
        self.start += far;
    }

    /// Keeps where its listener was, and no songs.
    fn forget(&mut self, count: u64) {
        *self = Self {
            at: self.at.take().filter(|_| count > 0),
            ..Self::default()
        };
    }

    /// Takes the page that was asked for. False where another has to come first.
    fn take_page(
        &mut self,
        read: Read,
        page: (usize, usize),
        items: Vec<LibraryImportItem>,
        total: u64,
        now: u64,
    ) -> bool {
        let new = |item| OpenSong { item, seen_at: now };
        let first = items.first().map(|item| &item.id);
        let last = items.last().map(|item| &item.id);
        let known = |song: Option<&OpenSong>| song.map(|song| song.item.id.clone());
        let is_next = match read {
            Read::Around => return self.take_around(page.0, items, total, now),
            // It was asked for before the songs changed, so it goes on from somewhere else.
            _ if self.is_old || self.page_of(read) != page => return false,
            Read::On => first == known(self.songs.last()).as_ref(),
            Read::Back => last == known(self.songs.first()).as_ref(),
        };
        if !is_next || items.is_empty() {
            self.is_old = true;
            return false;
        }
        if read == Read::On {
            self.songs.extend(items.into_iter().skip(1).map(new));
        } else {
            let before = items.len() - 1;
            (self.songs).splice(..0, items.into_iter().take(before).map(new));
            self.start -= before;
        }
        true
    }

    fn take_around(
        &mut self,
        offset: usize,
        items: Vec<LibraryImportItem>,
        total: u64,
        now: u64,
    ) -> bool {
        let end = offset + items.len();
        let look_at = match (items.first(), items.last(), &self.at) {
            // There are fewer than before.
            (None, ..) if offset > 0 && total > 0 => Some((total as usize).saturating_sub(PAGE)),
            (Some(first), Some(last), Some(at)) if items.iter().all(|item| item.id != at.id) => {
                let is_before = at.seq < first.seq && offset > 0;
                let is_behind = at.seq > last.seq && (end as u64) < total;
                match (is_before, is_behind) {
                    (true, _) => Some((offset + 1).saturating_sub(PAGE)),
                    (_, true) => Some((end - 1).max(offset + 1)),
                    _ => None,
                }
            }
            _ => None,
        };
        if look_at.is_some() {
            self.look_at = look_at;
            self.is_old = self.is_read;
            return false;
        }
        let before = std::mem::take(&mut self.songs);
        self.songs = (items.into_iter())
            .map(|item| {
                let seen = before.iter().find(|song| song.item == item);
                let seen_at = seen.map_or(now, |song| song.seen_at);
                OpenSong { item, seen_at }
            })
            .collect();
        self.start = offset;
        self.total = if self.songs.is_empty() { 0 } else { total };
        self.look_at = None;
        self.is_read = true;
        self.is_old = false;
        true
    }

    /// Takes what an event said of a song. `count` is how many its import has now, unless one that
    /// is on its way makes that unsure.
    fn put(&mut self, item: &LibraryImportItem, kind: OpenKind, count: Option<u64>, now: u64) {
        let is_open = OpenKind::of(item.status) == Some(kind);
        let new = || OpenSong {
            item: item.clone(),
            seen_at: now,
        };
        if let Some(nth) = self.nth_of(&item.id) {
            let known = &mut self.songs[nth];
            if known.item.updated_at > item.updated_at {
                return;
            }
            if !is_open {
                self.songs.remove(nth);
                self.total = self.total.saturating_sub(1);
            } else if known.item != *item {
                *known = new();
            }
            return;
        }
        if !self.is_read {
            return;
        }
        let nth = (self.songs).partition_point(|song| song.item.seq < item.seq);
        let is_in_front = nth == 0 && self.start > 0;
        if !is_open {
            // One of those that are not kept went, if its import counts one less.
            let is_whole = self.start == 0 && self.has_the_last();
            if self.excess == 0 && !is_whole && count.is_some_and(|count| count + 1 == self.total) {
                self.total -= 1;
                self.move_by(is_in_front, -1);
            }
            return;
        }
        let is_among = !is_in_front && (nth < self.songs.len() || self.has_the_last());
        // Counted already, so it is not one of the kept, unless those are out of date.
        if count == Some(self.total) {
            self.is_old |= is_among;
            return;
        }
        if is_in_front {
            self.move_by(true, 1);
        } else if is_among {
            self.songs.insert(nth, new());
        }
        self.total += 1;
    }

    /// There is one more, or one less, in front of those that are kept.
    fn move_by(&mut self, is_in_front: bool, songs: isize) {
        if is_in_front {
            self.start = self.start.saturating_add_signed(songs);
            if let Some(at) = &mut self.at {
                at.place = at.place.saturating_add_signed(songs);
            }
        }
    }

    /// Adds to a page what events said since it was asked for. `count` is how many its import has
    /// now.
    fn catch_up(&mut self, late: &[LibraryImportItem], kind: OpenKind, count: u64, now: u64) {
        for item in late {
            self.put(item, kind, None, now);
        }
        // Those that are not kept follow the ones that are.
        if self.start == 0 && !self.has_the_last() && count > self.end() as u64 {
            self.total = count;
        }
        self.is_old = self.total != count;
    }

    /// To the song after the one on the screen, or the one before it. Some where its page has to
    /// come first.
    fn go(&mut self, forward: bool) -> Option<bool> {
        let place = self.at.as_ref()?.place;
        let next = match forward {
            true => place + 1,
            false => place.checked_sub(1)?,
        };
        let Some(song) = self.at_place(next) else {
            return ((next as u64) < self.total).then_some(forward);
        };
        self.at = Some(At {
            id: song.item.id.clone(),
            seq: song.item.seq,
            place: next,
        });
        None
    }

    fn read_anew(&mut self) {
        self.is_old = self.is_read;
        self.refused = None;
    }

    /// Reads again what is not in line with `count`: there were changes that no event told of.
    fn compare(&mut self, count: u64) {
        let excess = count as i64 - self.total as i64;
        self.is_old |= self.is_read && excess != 0 && excess != self.excess;
        self.excess = excess;
    }
}

/// How far a song is that its listener dealt with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    /// The answer or an event says what became of it.
    Waits,
    /// Neither may come any more, so the server is asked whether it works on it.
    Unsure,
    Asks(u64),
    /// The server is done with it. What became of it is in the list of its kind.
    Done,
}

#[derive(Debug, Clone, PartialEq)]
struct Resolving {
    request: Option<u64>,
    item: LibraryImportItem,
    kind: OpenKind,
    sent: Sent,
    step: Step,
    /// Whether it was on the screen just before the list without it came.
    was_shown: bool,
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
    /// The songs whose files are not those of the scan any more, by what they were like then.
    lost: HashMap<String, (LibraryImportItem, ImportReason)>,
    turn: u32,
    /// When Pause made room for Resume, or the other way round.
    control_changed_at: Option<u64>,
    /// When the button of the song last did something else than before.
    song_changed_at: Option<u64>,
    /// The numbers are newer than the answer to any request up to this one.
    told_after: u64,
    /// Since when an event contradicts them.
    doubted_at: Option<u64>,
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

    fn put(&mut self, item: &LibraryImportItem, batch: &LibraryImportBatch, now: u64) {
        let was_shown = (self.kind).filter(|kind| {
            let at = self.side(*kind).at.as_ref();
            at.is_some_and(|at| at.id == item.id)
        });
        let is_sure = self.resolving.is_none();
        for kind in OpenKind::ALL {
            let side = self.side_mut(kind);
            if side.request.is_some() {
                side.late.push(item.clone());
            }
            side.put(item, kind, is_sure.then(|| kind.count(batch)), now);
        }
        // The song on the screen stays there when it goes from one kind to the other.
        if let (Some(was), Some(is)) = (was_shown, OpenKind::of(item.status)) {
            let side = self.side_mut(is);
            if let Some(nth) = side.nth_of(&item.id).filter(|_| was != is) {
                side.at = Some(At {
                    id: item.id.clone(),
                    seq: item.seq,
                    place: side.start + nth,
                });
                self.kind = Some(is);
            }
        }
    }

    fn settle(&mut self, batch: &LibraryImportBatch, is_shown: bool) {
        for kind in OpenKind::ALL {
            let count = kind.count(batch);
            let is_sure = self.resolving.is_none();
            let is_kept = self.resolving.as_ref().is_some_and(|r| r.kind == kind);
            let side = self.side_mut(kind);
            if is_sure {
                side.compare(count);
            }
            if !is_shown && !is_kept {
                side.forget(count);
            } else if count == 0 && side.request.is_none() && !is_kept {
                // There is nothing to read.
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

    /// The song on the screen, and what its button does.
    fn shown(&self, mode: LibraryImportMode) -> Option<(String, Option<TransferAction>)> {
        let song = self.song(&self.side(self.kind?).shown()?.item, mode);
        Some((song.id, song.offer.main))
    }

    fn shows(&self, item: &str) -> bool {
        let shown = self.kind.and_then(|kind| self.side(kind).shown());
        shown.is_some_and(|song| song.item.id == item)
    }

    fn song(&self, item: &LibraryImportItem, mode: LibraryImportMode) -> ImportSong {
        let song = ImportSong::new(item, mode);
        match self.lost.get(&item.id) {
            Some((known, reason)) if known == item => song.without_its_files(*reason),
            _ => song,
        }
    }

    fn note_what_is_shown(&mut self) {
        let sent = self.resolving.as_ref().map(|resolving| &resolving.item.id);
        let is_shown = sent.is_some_and(|sent| self.shows(sent));
        if let Some(resolving) = &mut self.resolving {
            resolving.was_shown |= is_shown;
        }
    }

    fn is_unsure(&self) -> bool {
        (self.resolving.as_ref()).is_some_and(|resolving| resolving.step == Step::Unsure)
    }

    /// Whether an answer it needs did not come.
    fn misses_something(&self) -> bool {
        let is_refused = |kind: OpenKind| self.side(kind).refused.is_some();
        self.is_unsure() || OpenKind::ALL.into_iter().any(is_refused)
    }

    /// Whether the song can still be open, as far as the songs that were read say it.
    fn may_have(&self, item: &str, batch: &LibraryImportBatch) -> bool {
        OpenKind::ALL.into_iter().any(|kind| {
            let side = self.side(kind);
            let is_unread = !side.is_read || side.is_old;
            side.nth_of(item).is_some() || is_unread && kind.count(batch) > 0
        })
    }

    fn open(&self, batch: &LibraryImportBatch) -> Option<OpenSongs> {
        let total = |kind: OpenKind| self.side(kind).shown_total(kind.count(batch));
        let kind = (self.kind.into_iter())
            .chain(OpenKind::ALL)
            .find(|kind| total(*kind) > 0)?;
        let side = self.side(kind);
        let resolving = self.resolving.as_ref();
        let song = side.shown().map(|song| {
            let waits = (song.item.failure.as_ref()).and_then(|f| f.retry_after_seconds);
            ImportSong {
                ready_at: waits.map(|seconds| song.seen_at + u64::from(seconds) * 1000),
                sent: resolving
                    .filter(|r| r.item.id == song.item.id)
                    .map(|r| r.sent),
                ..self.song(&song.item, batch.mode)
            }
        });
        let is_ours = song.as_ref().is_some_and(|song| song.sent.is_some());
        Some(OpenSongs {
            kind,
            needs_match: total(OpenKind::NeedsMatch),
            failed: total(OpenKind::Failed),
            song,
            place: side.at.as_ref().map_or(0, |at| at.place) as u64 + 1,
            turning: side.turning,
            load_refused: side.refused,
            is_stale: side.is_stale(),
            waits_for_another: resolving.is_some() && !is_ours,
        })
    }
}

/// Where the news of an import come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Told {
    /// Events come in the order of what happened.
    Event,
    /// The answer to this request, which can be older than an event that overtook it.
    Answer(u64),
}

/// Where the buttons of the cards are.
#[derive(Debug, Clone, PartialEq)]
struct Layout {
    /// Whether it says above the cards that they are old.
    has_note: bool,
    cards: Vec<Buttons>,
}

/// The buttons of one card that take turns in one place.
#[derive(Debug, Clone, PartialEq)]
struct Buttons {
    batch: String,
    control: Option<ImportControl>,
    has_songs: bool,
    song: Option<(String, Option<TransferAction>)>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ImportList {
    watch: FreshnessWatch,
    is_connected: bool,
    /// The connection is open again, and what is on the screen did not come over it yet.
    is_catching_up: bool,
    has_list: bool,
    /// Whether it came over the connection that is open.
    is_listed: bool,
    /// Newest first.
    batches: Vec<LibraryImportBatch>,
    cards: HashMap<String, CardState>,
    list_request: Option<u64>,
    list_refused: Option<ImportRefusal>,
    /// The list was asked for again without a word from its listener.
    is_quiet: bool,
    /// When to ask for the list again, and after how many failures.
    list_again_at: Option<u64>,
    failures: usize,
    /// Whether the cards are on a screen. Only then songs are read and kept.
    is_shown: bool,
    /// When the cards last moved, so that the button of one came where that of another was.
    moved_at: Option<u64>,
    solved: Option<Solved>,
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

    /// The live connection opened. The server greets it, which `connected` tells.
    pub fn opened(&mut self, now: u64) {
        self.is_connected = true;
        self.is_catching_up = true;
        self.is_listed = false;
        // An earlier request may have been answered before the connection opened.
        self.list_request = None;
        self.list_again_at = Some(now + GREETS_WITHIN_MS);
    }

    /// The server greeted the live connection, or said that events went missing. What happened
    /// before is only in a new list.
    pub fn connected(&mut self) {
        self.is_connected = true;
        self.is_catching_up = true;
        self.is_listed = false;
        self.failures = 0;
        self.ask_list();
    }

    /// The live connection ended, or an attempt at one failed.
    pub fn disconnected(&mut self, now: u64) {
        self.is_connected = false;
        self.is_catching_up = false;
        self.list_again_at = None;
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

    /// When the list is asked for again by itself.
    fn asks_again_at(&self) -> Option<u64> {
        let doubts = (self.cards.values()).filter_map(|state| Some(state.doubted_at? + DOUBT_MS));
        (self.list_again_at.or(doubts.min()))
            .filter(|_| self.is_connected && self.list_request.is_none())
    }

    /// In how many milliseconds `requests` or `view` change by themselves, if they do.
    pub fn changes_in(&self, now: u64) -> Option<u64> {
        let again = self.asks_again_at().map(|at| at.saturating_sub(now));
        (self.watch.changes_in(now).into_iter()).chain(again).min()
    }

    /// What to ask the server now. Each comes once.
    pub fn requests(&mut self, now: u64) -> Vec<ImportRequest> {
        if self.asks_again_at().is_some_and(|at| at <= now) {
            self.ask_list();
            self.is_quiet = true;
        }
        self.ask_for_the_unsure();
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
        let is_awaited = self.list_request.is_some() && !self.is_quiet;
        let load = match (self.has_list, self.list_refused) {
            (true, _) => ImportsLoad::Known,
            (false, Some(refusal)) if !is_awaited => ImportsLoad::Failed(refusal),
            (false, _) if freshness == Freshness::Unanswered => {
                ImportsLoad::Failed(ImportRefusal::NoAnswer)
            }
            (false, _) => ImportsLoad::Loading,
        };
        let mut cards: Vec<_> = self.batches.iter().map(|batch| self.card(batch)).collect();
        tell_apart(&mut cards);
        ImportsView {
            load,
            refresh_refused: self.list_refused.filter(|_| self.has_list),
            is_refreshing: is_awaited,
            is_held: !freshness.allows_changes(),
            is_offline: match freshness {
                Freshness::Asking | Freshness::Live => false,
                Freshness::Unanswered | Freshness::Stale => !self.is_connected,
                Freshness::Off => true,
            },
            cards,
            open_songs: self.open_songs(),
            solved: self.solved.clone(),
        }
    }

    fn card(&self, batch: &LibraryImportBatch) -> ImportCard {
        let state = self.cards.get(&batch.id);
        let unread = CardState::default();
        ImportCard {
            asked: state.and_then(|state| state.asked.map(|(_, control)| control)),
            open: state.unwrap_or(&unread).open(batch),
            turn: state.map_or(0, |state| state.turn),
            ..ImportCard::new(batch)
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
        let before = self.layout();
        let LibraryImportEvent { batch, latest_item } = event;
        let id = batch.id.clone();
        self.put_batch(batch, Told::Event, now);
        if let Some(item) = latest_item {
            self.tell(&id, &item, now);
        }
        self.settle(&id);
        self.note_change(&before, now);
    }

    fn tell(&mut self, batch: &str, item: &LibraryImportItem, now: u64) {
        let known = self.batches.iter().find(|known| known.id == batch);
        let (Some(known), Some(state)) = (known, self.cards.get_mut(batch)) else {
            return;
        };
        match state.resolving.as_ref().filter(|r| r.item.id == item.id) {
            None => state.put(item, known, now),
            Some(resolving) if is_over(item) && resolving.item != *item => {
                self.end_resolving(batch, Some(item), now);
            }
            // The server works on it, or this is what was known before.
            Some(_) => {}
        }
    }

    fn layout(&self) -> Layout {
        let cards = (self.batches.iter())
            .map(|batch| Buttons {
                batch: batch.id.clone(),
                control: control_of(batch.status),
                has_songs: OpenKind::ALL.iter().any(|kind| kind.count(batch) > 0),
                song: (self.cards.get(&batch.id)).and_then(|state| state.shown(batch.mode)),
            })
            .collect();
        Layout {
            has_note: self.list_refused.is_some(),
            cards,
        }
    }

    fn note_change(&mut self, before: &Layout, now: u64) {
        let after = self.layout();
        let places = |layout: &Layout| -> (bool, Vec<(String, bool)>) {
            let cards = (layout.cards.iter()).map(|card| (card.batch.clone(), card.has_songs));
            (layout.has_note, cards.collect())
        };
        if !before.cards.is_empty() && places(before) != places(&after) {
            self.moved_at = Some(now);
        }
        for is in &after.cards {
            let was = before.cards.iter().find(|was| was.batch == is.batch);
            let Some((was, state)) = was.zip(self.cards.get_mut(&is.batch)) else {
                continue;
            };
            if was.control != is.control {
                state.control_changed_at = Some(now);
            }
            if was.song != is.song {
                state.song_changed_at = Some(now);
            }
        }
    }

    /// Shows the open songs of this kind.
    pub fn show_kind(&mut self, batch: &str, kind: OpenKind) {
        if let Some(state) = self.cards.get_mut(batch) {
            state.kind = Some(kind);
            state.is_picked = true;
        }
        self.settle(batch);
    }

    /// Shows the song after the one on the screen, or the one before it.
    pub fn turn(&mut self, batch: &str, forward: bool) {
        let Some(state) = self.cards.get_mut(batch) else {
            return;
        };
        let Some(kind) = state.kind else {
            return;
        };
        let side = state.side_mut(kind);
        side.turning = side.go(forward);
        if side.turning.is_some() {
            side.refused = None;
        }
    }

    /// Reads the songs of an import once more after that failed.
    pub fn read_again(&mut self, batch: &str) {
        if let Some(state) = self.cards.get_mut(batch) {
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
        press: impl Into<Press>,
    ) -> Option<ImportRequest> {
        let press = press.into();
        let known = self.batches.iter().find(|known| known.id == batch)?;
        let fits = match control {
            ImportControl::Cancel => !known.status.is_terminal(),
            control => control_of(known.status) == Some(control),
        };
        if !fits || !self.freshness(press.ends).allows_changes() {
            return None;
        }
        let state = self.cards.entry(batch.to_string()).or_default();
        // Its question holds a press on Cancel.
        let is_held = control != ImportControl::Cancel
            && is_too_soon([&mut state.control_changed_at, &mut self.moved_at], press);
        if state.asked.is_some() || is_held {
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
        press: impl Into<Press>,
    ) -> Option<ImportRequest> {
        let mode = self.batches.iter().find(|known| known.id == batch)?.mode;
        // An import that looks nothing up tries again with the tags the file has.
        let choice = match (mode, choice) {
            (LibraryImportMode::RegisterAsIs, ImportChoice::Auto) => ImportChoice::AsIs,
            (_, choice) => choice,
        };
        let action = LibraryImportResolveAction::Choose(choice);
        self.resolve(batch, item, action, Sent::Import, press.into())
    }

    /// Takes a song off the list. No file is touched.
    pub fn remove(
        &mut self,
        batch: &str,
        item: &str,
        press: impl Into<Press>,
    ) -> Option<ImportRequest> {
        let action = LibraryImportResolveAction::Dismiss;
        self.resolve(batch, item, action, Sent::Remove, press.into())
    }

    fn resolve(
        &mut self,
        batch: &str,
        item: &str,
        action: LibraryImportResolveAction,
        sent: Sent,
        press: Press,
    ) -> Option<ImportRequest> {
        if !self.freshness(press.ends).allows_changes() {
            return None;
        }
        let state = self.cards.get_mut(batch)?;
        if is_too_soon([&mut state.song_changed_at, &mut self.moved_at], press) {
            return None;
        }
        let (kind, song) = (OpenKind::ALL.into_iter()).find_map(|kind| {
            let side = state.side(kind);
            Some((kind, side.songs.get(side.nth_of(item)?)?))
        })?;
        if state.resolving.is_some() || state.side(kind).is_stale() {
            return None;
        }
        self.last_id += 1;
        let id = self.last_id;
        state.resolving = Some(Resolving {
            request: Some(id),
            item: song.item.clone(),
            kind,
            sent,
            step: Step::Waits,
            was_shown: false,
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
        let before = self.layout();
        let id = request.id;
        let heard = match &request.call {
            ImportCall::List => {
                self.answer_list(id, answer, now);
                Ok(())
            }
            ImportCall::Songs {
                batch,
                kind,
                offset,
                limit,
            } => {
                let page = (*offset as usize, *limit as usize);
                self.answer_songs(id, batch, *kind, page, answer, now);
                Ok(())
            }
            ImportCall::Working { batch } => {
                self.answer_working(id, batch, answer, now);
                Ok(())
            }
            ImportCall::Control { batch, .. } => self.answer_control(id, batch, answer, now),
            ImportCall::Resolve { .. } => self.answer_resolve(id, answer, now),
        };
        let is_missing = self.cards.values().any(CardState::misses_something);
        if self.failures > 0 && self.is_listed && self.list_refused.is_none() && !is_missing {
            self.failures = 0;
            self.list_again_at = None;
        }
        self.catch_up();
        self.note_change(&before, now);
        heard
    }

    /// Asks for the list again, and for what is missing after it, later each time that fails.
    fn ask_later(&mut self, now: u64) {
        let pause = PAUSES_MS[self.failures.min(PAUSES_MS.len() - 1)];
        self.failures += 1;
        self.list_again_at = Some(now + pause);
    }

    fn answer_list(&mut self, id: u64, answer: Result<ImportAnswer, ImportRefusal>, now: u64) {
        if self.list_request != Some(id) {
            return;
        }
        self.list_request = None;
        let is_quiet = std::mem::take(&mut self.is_quiet);
        let listed = match answer {
            Ok(ImportAnswer::List(listed)) => listed,
            Ok(_) => return,
            Err(refusal) => {
                self.list_refused = Some(refusal);
                self.ask_later(now);
                return;
            }
        };
        self.list_refused = None;
        self.has_list = true;
        self.is_listed = true;
        // What was told meanwhile can be newer than the list.
        let mut told = std::mem::replace(&mut self.batches, listed);
        told.retain(|batch| {
            (self.cards.get(&batch.id)).is_some_and(|state| state.told_after >= id)
        });
        for batch in &self.batches {
            let state = self.cards.entry(batch.id.clone()).or_default();
            state.told_after = id;
            state.doubted_at = None;
        }
        for batch in told {
            self.put_batch(batch, Told::Event, now);
        }
        let batches = &self.batches;
        (self.cards).retain(|id, _| batches.iter().any(|batch| batch.id == *id));
        for state in self.cards.values_mut() {
            for kind in OpenKind::ALL {
                let side = state.side_mut(kind);
                side.is_old = side.is_read;
                // An answer from before the connection opened can miss what happened since.
                side.request = side.request.filter(|(asked, _)| *asked > id);
                side.is_due = is_quiet;
                side.refused = side.refused.filter(|_| is_quiet);
            }
            // What became of it may have been told while the connection was gone.
            if let Some(resolving) = state.resolving.as_mut().filter(|_| self.is_catching_up) {
                if resolving.step != Step::Done {
                    resolving.step = Step::Unsure;
                }
            }
        }
        self.settle_all();
    }

    fn answer_songs(
        &mut self,
        id: u64,
        batch: &str,
        kind: OpenKind,
        page: (usize, usize),
        answer: Result<ImportAnswer, ImportRefusal>,
        now: u64,
    ) {
        let Some(state) = self.cards.get_mut(batch) else {
            return;
        };
        let is_ours =
            (state.resolving.as_ref()).is_some_and(|r| r.step == Step::Done && r.kind == kind);
        let is_sent = state.resolving.is_some() && !is_ours;
        let is_overtaken = state.told_after >= id;
        let side = state.side_mut(kind);
        let Some((_, read)) = side.request.take_if(|(asked, _)| *asked == id) else {
            return;
        };
        let late = std::mem::take(&mut side.late);
        let detail = match answer {
            Ok(ImportAnswer::Detail(detail)) => detail,
            Ok(_) => return,
            Err(refusal) => {
                side.refused = Some(refusal);
                side.turning = None;
                if is_ours {
                    state.resolving = None;
                }
                self.settle(batch);
                self.ask_later(now);
                return;
            }
        };
        side.refused = None;
        // The song that is on its way is on no list of the server.
        if is_sent {
            return;
        }
        if is_ours {
            state.note_what_is_shown();
        }
        let side = state.side_mut(kind);
        let total = detail.total_matching_items;
        let is_whole = side.take_page(read, page, detail.items, total, now);
        self.put_batch(detail.batch, Told::Answer(id), now);
        let known = self.batches.iter().find(|known| known.id == batch);
        let (Some(known), Some(state)) = (known, self.cards.get_mut(batch)) else {
            return;
        };
        if !is_whole {
            state.settle(known, self.is_shown);
            return;
        }
        let count = kind.count(known);
        let side = state.side_mut(kind);
        match is_overtaken {
            true => side.catch_up(&late, kind, count, now),
            false if !side.songs.is_empty() => side.total = total,
            false => {}
        }
        side.excess = count as i64 - side.total as i64;
        let shown = |side: &Side| side.at.as_ref().map(|at| at.id.clone());
        let before = shown(side);
        side.settle();
        let forward = side.turning.take().filter(|_| shown(side) == before);
        side.turning = forward.and_then(|forward| side.go(forward));
        match is_ours {
            true => self.end_resolving(batch, None, now),
            false => self.settle(batch),
        }
    }

    fn answer_working(
        &mut self,
        id: u64,
        batch: &str,
        answer: Result<ImportAnswer, ImportRefusal>,
        now: u64,
    ) {
        let is_awaited = |r: &&mut Resolving| r.step == Step::Asks(id);
        let state = self.cards.get_mut(batch);
        let Some(resolving) = state.and_then(|state| state.resolving.as_mut()) else {
            return;
        };
        let Some(resolving) = Some(resolving).filter(is_awaited) else {
            return;
        };
        let Ok(ImportAnswer::Detail(detail)) = answer else {
            resolving.step = Step::Unsure;
            self.ask_later(now);
            return;
        };
        if detail.items.iter().any(|item| item.id == resolving.item.id) {
            resolving.step = Step::Waits;
        } else {
            self.read_what_became(batch);
        }
        self.put_batch(detail.batch, Told::Answer(id), now);
    }

    fn answer_control(
        &mut self,
        id: u64,
        batch: &str,
        answer: Result<ImportAnswer, ImportRefusal>,
        now: u64,
    ) -> Result<(), ImportRefusal> {
        let is_awaited = |state: &&mut CardState| state.asked.is_some_and(|(asked, _)| asked == id);
        let Some(state) = self.cards.get_mut(batch).filter(is_awaited) else {
            return Ok(());
        };
        state.asked = None;
        match answer {
            Ok(ImportAnswer::Batch(answered)) => {
                self.put_batch(*answered, Told::Answer(id), now);
                self.settle(batch);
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
        let sent = (self.cards.iter_mut()).find_map(|(batch, state)| {
            let resolving = state.resolving.as_mut()?;
            (resolving.request == Some(id)).then(|| (batch.clone(), resolving))
        });
        let Some((batch, resolving)) = sent else {
            return Ok(());
        };
        resolving.request = None;
        let item = resolving.item.clone();
        let refusal = match answer {
            Ok(ImportAnswer::Detail(detail)) => {
                self.put_batch(detail.batch, Told::Answer(id), now);
                let told = |told: &&LibraryImportItem| told.id == item.id && is_over(told);
                match detail.items.iter().find(told) {
                    Some(told) => self.end_resolving(&batch, Some(told), now),
                    None => self.read_what_became(&batch),
                }
                return Ok(());
            }
            // The server can still be at it.
            Err(ImportRefusal::NoAnswer) => {
                if resolving.step == Step::Waits {
                    resolving.step = Step::Unsure;
                }
                return Ok(());
            }
            // Another device took care of it.
            Ok(_) | Err(ImportRefusal::Said(TransferRefusal::MovedOn)) => {
                self.read_what_became(&batch);
                return Ok(());
            }
            Err(refusal) => refusal,
        };
        if let Some(state) = self.cards.get_mut(&batch) {
            let kind = state.resolving.take().map(|resolving| resolving.kind);
            let lost = ImportReason::of_refusal(refusal);
            if let Some(reason) = lost {
                state.lost.insert(item.id.clone(), (item, reason));
            } else if let Some(kind) = kind {
                state.side_mut(kind).read_anew();
            }
            self.settle(&batch);
            // Its row says so itself.
            if lost.is_some() {
                return Ok(());
            }
        }
        Err(refusal)
    }

    /// The server is done with the song that was on its way, or never had it. The list of its kind
    /// says what became of it.
    fn read_what_became(&mut self, batch: &str) {
        let Some(state) = self.cards.get_mut(batch) else {
            return;
        };
        if let Some(resolving) = &mut state.resolving {
            resolving.step = Step::Done;
            let kind = resolving.kind;
            state.side_mut(kind).read_anew();
        }
    }

    /// The song that was on its way ended as `item`, or as the list of its kind says.
    fn end_resolving(&mut self, batch: &str, item: Option<&LibraryImportItem>, now: u64) {
        let known = self.batches.iter().find(|known| known.id == batch);
        let (Some(known), Some(state)) = (known, self.cards.get_mut(batch)) else {
            return;
        };
        state.note_what_is_shown();
        let Some(resolving) = state.resolving.take() else {
            return;
        };
        if let Some(item) = item {
            state.put(item, known, now);
        }
        state.settle(known, self.is_shown);
        let song = &resolving.item;
        if resolving.was_shown && !state.shows(&song.id) {
            state.turn += 1;
        }
        let is_open = match item {
            Some(item) => OpenKind::of(item.status).is_some(),
            None => state.may_have(&song.id, known),
        };
        if !is_open {
            self.solved = Some(Solved {
                nth: self.solved.as_ref().map_or(0, |last| last.nth) + 1,
                batch: batch.to_string(),
                item: song.id.clone(),
                title: ImportSong::new(song, known.mode).title,
                is_imported: item.is_some_and(|item| item.status == ItemStatus::Imported),
            });
        }
    }

    fn ask(&mut self, call: ImportCall) -> u64 {
        self.last_id += 1;
        self.requests.push(ImportRequest {
            id: self.last_id,
            call,
        });
        self.last_id
    }

    fn ask_list(&mut self) {
        (self.requests).retain(|request| request.call != ImportCall::List);
        self.list_again_at = None;
        self.is_quiet = false;
        self.list_request = Some(self.ask(ImportCall::List));
    }

    /// Asks whether the server still works on what no answer came to.
    fn ask_for_the_unsure(&mut self) {
        if !self.is_connected || self.list_request.is_some() || self.list_again_at.is_some() {
            return;
        }
        let unsure: Vec<String> = (self.cards.iter())
            .filter(|(_, state)| state.is_unsure())
            .map(|(batch, _)| batch.clone())
            .collect();
        for batch in unsure {
            let id = self.ask(ImportCall::Working {
                batch: batch.clone(),
            });
            let state = self.cards.get_mut(&batch);
            if let Some(resolving) = state.and_then(|state| state.resolving.as_mut()) {
                resolving.step = Step::Asks(id);
            }
        }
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
                    let is_wanted = match &state.resolving {
                        Some(resolving) => resolving.step == Step::Done && resolving.kind == kind,
                        None => self.is_shown,
                    };
                    if !is_wanted || (state.kind == Some(kind)) != is_seen {
                        continue;
                    }
                    let read = state.side(kind).next_read(kind.count(batch));
                    wanted.extend(read.map(|read| (batch.id.clone(), kind, read)));
                }
            }
        }
        wanted.truncate(READS_AT_ONCE.saturating_sub(on_the_way));
        for (batch, kind, read) in wanted {
            let Some(side) = self.cards.get(&batch).map(|state| state.side(kind)) else {
                continue;
            };
            let (offset, limit) = side.page_of(read);
            let id = self.ask(ImportCall::Songs {
                batch: batch.clone(),
                kind,
                offset: offset as u32,
                limit: limit as u32,
            });
            if let Some(state) = self.cards.get_mut(&batch) {
                let side = state.side_mut(kind);
                side.request = Some((id, read));
                side.late.clear();
                side.is_due = false;
            }
        }
    }

    fn put_batch(&mut self, batch: LibraryImportBatch, told: Told, now: u64) {
        let last_id = self.last_id;
        let state = self.cards.entry(batch.id.clone()).or_default();
        let told_after = match told {
            Told::Event => last_id,
            Told::Answer(id) => id,
        };
        let Some(known) = self.batches.iter_mut().find(|known| known.id == batch.id) else {
            state.told_after = told_after;
            let place = (self.batches).partition_point(|known| known.created_at > batch.created_at);
            self.batches.insert(place, batch);
            return;
        };
        // An import that is over never starts over.
        if known.status.is_terminal() && !batch.status.is_terminal() || *known == batch {
            return;
        }
        // The server gives whole seconds, in which more and more songs are done.
        let time = batch.updated_at.cmp(&known.updated_at);
        let songs = batch.completed_units.cmp(&known.completed_units);
        let (is_newer, is_doubtful) = match (told, time) {
            _ if batch.status.is_terminal() && !known.status.is_terminal() => (true, false),
            // Nothing was told since this was asked for.
            (Told::Answer(id), _) if id > state.told_after => (true, false),
            (Told::Answer(_), _) => (time.is_gt(), false),
            // The next event says which of the two is right, or else a new list does.
            (Told::Event, Ordering::Equal) => (songs.is_ge(), songs.is_le()),
            (Told::Event, _) => (time.is_gt(), false),
        };
        if is_newer {
            *known = batch;
            state.told_after = told_after;
            state.doubted_at = None;
        }
        if is_doubtful {
            state.doubted_at.get_or_insert(now);
        }
    }

    fn settle(&mut self, batch: &str) {
        let known = self.batches.iter().find(|known| known.id == batch);
        if let (Some(known), Some(state)) = (known, self.cards.get_mut(batch)) {
            state.settle(known, self.is_shown);
        }
    }

    fn settle_all(&mut self) {
        for batch in &self.batches {
            self.cards
                .entry(batch.id.clone())
                .or_default()
                .settle(batch, self.is_shown);
        }
    }

    /// Everything counts as fresh once the list and what is on the screen came over the
    /// connection that is open. A song that is on its way can take long, and is locked by itself.
    fn catch_up(&mut self) {
        let is_old = |state: &CardState| {
            let side = state.kind.map(|kind| state.side(kind));
            state.resolving.is_none()
                && side.is_some_and(|side| side.is_old && side.refused.is_none())
        };
        let is_waiting = !self.is_listed || self.is_shown && self.cards.values().any(is_old);
        if self.is_connected && self.is_catching_up && !is_waiting {
            self.is_catching_up = false;
            self.watch.listed();
        }
    }
}

/// A press on a button, on the clock of its list.
#[derive(Debug, Clone, Copy)]
pub struct Press {
    began: u64,
    ends: u64,
}

impl Press {
    /// Its finger or key went down `held_ms` before `now`.
    pub fn new(now: u64, held_ms: u64) -> Self {
        Self {
            began: now.saturating_sub(held_ms),
            ends: now,
        }
    }
}

/// A press without either, as a screen reader sends it.
impl From<u64> for Press {
    fn from(now: u64) -> Self {
        Self::new(now, 0)
    }
}

/// Whether a press was meant for what stood there before one of these changes, however long it is
/// held. If so, their time starts over: a press like that is one of a series.
fn is_too_soon(changes: [&mut Option<u64>; 2], press: Press) -> bool {
    let is_recent =
        |at: &Option<u64>| at.is_some_and(|at| press.began.saturating_sub(at) < SETTLES_MS);
    let is_too_soon = changes.iter().any(|at| is_recent(at));
    if is_too_soon {
        for at in changes {
            *at = Some(press.ends);
        }
    }
    is_too_soon
}

/// Whether the server is done with a song for now.
fn is_over(item: &LibraryImportItem) -> bool {
    !matches!(item.status, ItemStatus::Pending | ItemStatus::Importing)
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
        /// Whether its clock stands still, so that one second holds several changes.
        stands_still: bool,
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
                stands_still: false,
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

        fn time(&mut self) -> String {
            self.second += u32::from(!self.stands_still);
            let (minutes, seconds) = (self.second / 60, self.second % 60);
            format!(
                "2026-12-22 {:02}:{:02}:{seconds:02}",
                10 + minutes / 60,
                minutes % 60
            )
        }

        fn count(&mut self, id: &str) {
            let now = self.time();
            self.count_at(id, now);
        }

        fn count_at(&mut self, id: &str, now: String) {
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
            batch.skipped_units = of(&[Item::SkippedDuplicate]);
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
            let now = self.time();
            let item = self.item(id);
            item.status = status;
            item.updated_at.clone_from(&now);
            let (item, batch) = (item.clone(), item.batch_id.clone());
            self.count_at(&batch, now);
            LibraryImportEvent {
                batch: self.batch(&batch).clone(),
                latest_item: Some(item),
            }
        }

        /// It starts to work on a song, which no event tells and no number shows.
        fn claims(&mut self, id: &str) -> bool {
            let is_open = OpenKind::of(self.item(id).status).is_some();
            if is_open {
                let now = self.time();
                let item = self.item(id);
                (item.status, item.updated_at) = (Item::Importing, now);
            }
            is_open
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
                ImportCall::Working { batch } => {
                    self.detail(batch, Some(Item::Importing), (0, 200))
                }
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
            self.serve_at(list, 0);
        }

        fn serve_at(&mut self, list: &mut ImportList, now: u64) {
            for _ in 0..100 {
                let requests = list.requests(now);
                if requests.is_empty() {
                    return;
                }
                for request in requests {
                    let answer = self.answer(&request.call);
                    list.answer(&request, Ok(answer), now).expect("no refusal");
                }
            }
            panic!("it never stops asking: {:?}", list.requests(now));
        }

        /// Lets the time pass until nothing changes any more, and nobody presses anything.
        fn rest(&mut self, list: &mut ImportList, mut now: u64) -> u64 {
            for _ in 0..100 {
                self.serve_at(list, now);
                match list.changes_in(now) {
                    Some(left) => now += left,
                    None => return now,
                }
            }
            panic!("it never comes to rest");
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
            list.requests(0),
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

            // The song and its number stay while the server works on it.
            assert!(server.claims(solved));
            server.serve(&mut list);
            assert_eq!(shown(&list), before);
            assert_eq!(list.view(0).cards[0].turn, turn);

            // The event is there before the answer, which has nothing to add.
            let answer = server.answer(&request.call);
            let event = LibraryImportEvent {
                batch: server.batch("one").clone(),
                latest_item: Some(server.item(solved).clone()),
            };
            list.event(event, 0);
            for _ in 0..2 {
                assert_eq!(shown(&list), next);
                assert_eq!(list.view(0).cards[0].turn, turn + 1);
                assert_eq!(list.answer(&request, Ok(answer.clone()), 0), Ok(()));
            }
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
        assert_eq!(
            (card.imported, card.skipped, card.progress),
            (0, 0, Some((1, 1)))
        );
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
        // The time starts again with every press.
        assert_eq!(list.remove("one", "one-2", 6_998), None);
        assert!(list.remove("one", "one-2", 7_498).is_some());
    }

    #[test]
    fn a_press_counts_from_the_moment_the_finger_goes_down() {
        for (now, held_ms, counts) in [
            (5_550, 450, false),
            (5_650, 50, true),
            // It was already down when the song came.
            (5_700, 750, false),
            (5_600, 0, true),
        ] {
            let mut server = Server::new(&songs(0, 2));
            let mut list = open_page(&mut server);
            list.event(server.ends("one-0", Item::Imported), 5_000);
            let press = Press::new(now, held_ms);
            let mut again = list.clone();
            assert_eq!(list.remove("one", "one-1", press).is_some(), counts, "{now}");
            let request = again.import("one", "one-1", ImportChoice::Auto, press);
            assert_eq!(request.is_some(), counts, "{now}");

            let mut server = Server::new(&songs(1, 0));
            let mut list = open_page(&mut server);
            let request = (list.control("one", ImportControl::Pause, 5_000)).expect("a request");
            let answer = server.answer(&request.call);
            list.answer(&request, Ok(answer), 5_000).unwrap();
            let request = list.control("one", ImportControl::Resume, press);
            assert_eq!(request.is_some(), counts, "{now}");
        }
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
        assert_eq!(list.requests(0), []);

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
        server.serve(&mut list);
        assert_eq!(shown(&list), is(Failed, "one-1", 1, 1));

        let mut server = Server::new(&[Item::Pending, Item::Failed]);
        let mut list = open_page(&mut server);
        list.event(server.ends("one-0", Item::NeedsDecision), 0);
        assert_eq!(shown(&list), is(Failed, "one-1", 1, 1));
        list.show(false);
        list.show(true);
        server.serve(&mut list);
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
        let request = list.requests(0).remove(0);
        list.turn("one", true);
        assert_eq!(shown(&list), is(NeedsMatch, "one-49", 50, 60));
        assert!(open(&list).unwrap().turning.is_some());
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
        assert!(open(&list).unwrap().turning.is_none());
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
        let listing = list.requests(0);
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
        let request = list.requests(0).remove(0);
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
        let old = list.requests(0).remove(0);
        list.stop();
        assert_eq!(list.freshness(0), Freshness::Off);
        list.start(0);
        list.connected();
        let answer = server.answer(&old.call);
        list.answer(&old, Ok(answer), 0).unwrap();
        assert_eq!(list.view(0).cards, []);
        assert_eq!(
            list.requests(0).len(),
            1,
            "the new account still waits for its own"
        );
    }

    #[test]
    fn a_list_that_did_not_come_says_so_and_one_that_did_stays() {
        let mut server = Server::new(&songs(1, 0));
        let refusal = ImportRefusal::Said(TransferRefusal::Other);
        let refuse = |list: &mut ImportList, refusal| {
            let request = list.requests(0).remove(0);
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
        assert_eq!(
            (view.load, view.refresh_refused),
            (ImportsLoad::Known, Some(refusal))
        );
        assert_eq!(view.cards.len(), 1);
        list.refresh();
        server.serve(&mut list);
        assert_eq!(list.view(0).refresh_refused, None);
    }

    #[test]
    fn songs_that_could_not_be_read_come_when_the_listener_asks_again_or_by_themselves() {
        let mut server = Server::new(&songs(1, 0));
        let mut list = ImportList::default();
        list.start(0);
        list.connected();
        server.serve(&mut list);
        list.show(true);
        let request = list.requests(0).remove(0);
        list.answer(&request, Err(ImportRefusal::NoAnswer), 0)
            .unwrap();
        assert_eq!(list.requests(0), []);
        let unread = open(&list).unwrap();
        assert_eq!(unread.load_refused, Some(ImportRefusal::NoAnswer));
        assert_eq!((unread.total(), unread.song), (1, None));
        let mut by_itself = list.clone();
        list.read_again("one");
        assert_eq!(open(&list).unwrap().load_refused, None);
        server.serve(&mut list);
        assert_eq!(shown(&list), is(NeedsMatch, "one-0", 1, 1));

        assert_eq!(by_itself.changes_in(0), Some(2_000));
        server.rest(&mut by_itself, 0);
        assert_eq!(shown(&by_itself), is(NeedsMatch, "one-0", 1, 1));
        assert_eq!(open(&by_itself).unwrap().load_refused, None);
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
            .control("one", ImportControl::Resume, SETTLES_MS)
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
        let request = list.requests(0).remove(0);
        let answer = server.answer(&request.call);
        list.answer(&request, Ok(answer), 9_000).unwrap();
        let request = list.requests(0).remove(0);
        let answer = server.answer(&request.call);
        list.answer(&request, Ok(answer), 9_000).unwrap();
        assert_eq!(
            song(&list).ready_at,
            Some(40_000),
            "reading it again starts nothing over"
        );
    }

    #[test]
    fn a_song_that_takes_long_stays_on_its_way_until_an_event_says_what_became_of_it() {
        let mut server = Server::new(&songs(0, 2));
        let mut list = open_page(&mut server);
        let request = try_again(&mut list, "one-0").expect("a request");
        server.claims("one-0");
        server.asked();

        // The app, or a proxy, gives up. The server goes on.
        let none = Err(ImportRefusal::NoAnswer);
        assert_eq!(list.answer(&request, none, 30_000), Ok(()));
        server.serve_at(&mut list, 30_000);
        let working = ImportCall::Working {
            batch: "one".into(),
        };
        assert_eq!(server.asked(), [working]);
        assert_eq!(shown(&list), is(Failed, "one-0", 1, 2));
        assert_eq!(open(&list).unwrap().song.unwrap().sent, Some(Sent::Import));
        assert_eq!(list.view(30_000).solved, None);
        assert_eq!(list.changes_in(30_000), None, "it waits for the event");

        list.event(server.ends("one-0", Item::Imported), 40_000);
        assert_eq!(shown(&list), is(Failed, "one-1", 1, 1));
        assert_eq!(list.view(40_000).cards[0].turn, 1);
        assert_eq!(list.view(40_000).solved, solved(1, "0", true));
    }

    #[test]
    fn a_song_whose_answer_and_event_never_come_is_looked_for_once_there_is_a_connection() {
        let mut server = Server::new(&songs(0, 2));
        let mut list = open_page(&mut server);
        let request = try_again(&mut list, "one-0").expect("a request");
        server.claims("one-0");
        list.disconnected(1_000);
        let none = Err(ImportRefusal::NoAnswer);
        assert_eq!(list.answer(&request, none, 1_000), Ok(()));
        assert_eq!(list.requests(60_000), [], "nobody could answer");
        assert_eq!(open(&list).unwrap().song.unwrap().sent, Some(Sent::Import));

        // The server is still at it, and done with it in the next gap.
        list.connected();
        server.serve_at(&mut list, 60_000);
        assert_eq!(open(&list).unwrap().song.unwrap().sent, Some(Sent::Import));
        list.disconnected(70_000);
        server.ends("one-0", Item::Imported);
        list.connected();
        server.rest(&mut list, 80_000);
        assert_eq!(shown(&list), is(Failed, "one-1", 1, 1));
        assert_eq!(list.view(80_000).solved, solved(1, "0", false));
    }

    #[test]
    fn a_song_the_server_never_heard_of_can_be_sent_again() {
        let mut server = Server::new(&songs(1, 0));
        let mut list = open_page(&mut server);
        let request = try_again(&mut list, "one-0").expect("a request");
        let none = Err(ImportRefusal::NoAnswer);
        assert_eq!(list.answer(&request, none, 1_000), Ok(()));
        server.serve_at(&mut list, 1_000);
        assert_eq!(shown(&list), is(NeedsMatch, "one-0", 1, 1));
        assert_eq!(open(&list).unwrap().song.unwrap().sent, None);
        assert_eq!(list.view(1_000).solved, None);
        assert!(list
            .import("one", "one-0", ImportChoice::Auto, 2_000)
            .is_some());
    }

    #[test]
    fn a_list_that_fails_after_a_reconnect_is_asked_for_again_later_each_time() {
        let mut server = Server::new(&songs(1, 0));
        let mut list = open_page(&mut server);
        list.disconnected(0);
        list.connected();
        let refusal = ImportRefusal::Said(TransferRefusal::Other);
        let mut now = 10_000;
        for pause in [2_000, 5_000, 10_000, 30_000, 30_000] {
            let request = list.requests(now).remove(0);
            assert_eq!(request.call, ImportCall::List);
            let waits = list.view(now);
            list.answer(&request, Err(refusal), now).unwrap();
            let view = list.view(now);
            assert_eq!(view.refresh_refused, Some(refusal));
            assert!(view.is_held && !view.is_offline && !view.is_refreshing);
            assert!(
                !waits.is_refreshing || now == 10_000,
                "it asks without a word"
            );
            assert_eq!(list.changes_in(now), Some(pause));
            assert_eq!(list.requests(now + pause - 1), []);
            now += pause;
        }
        // Its listener does not have to wait.
        let mut asked = list.clone();
        list.refresh();
        assert!(list.view(now).is_refreshing);
        for list in [&mut list, &mut asked] {
            server.rest(list, now);
            let view = list.view(now);
            assert_eq!((view.is_held, view.refresh_refused), (false, None));
            // The cards moved up when what was said above them went.
            assert_eq!(list.control("one", ImportControl::Pause, now), None);
            assert!(list
                .control("one", ImportControl::Pause, now + 500)
                .is_some());
        }
        // The next failure is a first one again.
        list.refresh();
        let request = list.requests(now).remove(0);
        list.answer(&request, Err(refusal), now).unwrap();
        assert_eq!(list.changes_in(now), Some(2_000));
        assert!(
            !list.view(now).is_held,
            "its connection still tells every change"
        );
    }

    #[test]
    fn a_first_list_that_failed_keeps_its_button_while_it_is_asked_for_again() {
        let mut server = Server::new(&songs(1, 0));
        let mut list = ImportList::default();
        list.start(0);
        list.connected();
        let request = list.requests(0).remove(0);
        let none = ImportRefusal::NoAnswer;
        list.answer(&request, Err(none), 0).unwrap();
        assert_eq!(list.requests(2_000).len(), 1);
        assert_eq!(list.view(2_000).load, ImportsLoad::Failed(none));
        list.refresh();
        assert_eq!(list.view(2_000).load, ImportsLoad::Loading);
        server.serve_at(&mut list, 2_000);
        assert_eq!(list.view(2_000).load, ImportsLoad::Known);
    }

    #[test]
    fn a_connection_asks_for_the_list_once() {
        let mut list = ImportList::default();
        list.start(0);
        list.opened(0);
        assert_eq!(list.requests(0), []);
        assert_eq!(list.view(0).load, ImportsLoad::Loading);
        list.connected();
        let request = list.requests(100).remove(0);
        let mut server = Server::new(&songs(1, 0));
        let answer = server.answer(&request.call);
        list.answer(&request, Ok(answer), 100).unwrap();
        assert_eq!(list.requests(10_000), []);
        assert!(!list.view(10_000).is_held);

        // An old server never greets.
        list.disconnected(20_000);
        list.opened(30_000);
        assert!(list.view(30_000).is_held);
        assert_eq!(list.changes_in(30_000), Some(3_000));
        server.rest(&mut list, 33_000);
        assert_eq!(server.asked().len(), 2);
        assert!(!list.view(33_000).is_held);
    }

    #[test]
    fn a_reconnect_does_not_wait_for_a_song_that_is_on_its_way() {
        let mut server = Server::new(&songs(0, 3));
        server.add("two", &songs(0, 1));
        let mut list = open_page(&mut server);
        assert!(try_again(&mut list, "one-0").is_some());
        server.claims("one-0");
        list.disconnected(1_000);
        list.connected();
        server.serve_at(&mut list, 2_000);
        let view = list.view(170_000);
        assert!(!view.is_held);
        assert!(list.control("one", ImportControl::Pause, 170_000).is_some());
        assert!(list.remove("two", "two-0", 170_000).is_some());

        // Only the songs of its own import wait for it.
        let open = |list: &ImportList| list.view(0).cards[1].open.clone().unwrap();
        assert!(!open(&list).waits_for_another);
        assert_eq!(list.remove("one", "one-0", 170_000), None);
        list.turn("one", true);
        assert_eq!(open(&list).song.unwrap().id, "one-1");
        assert!(open(&list).waits_for_another);
        assert_eq!(list.remove("one", "one-1", 170_000), None);

        list.event(server.ends("one-0", Item::Imported), 171_000);
        assert_eq!(
            open(&list).song.unwrap().id,
            "one-1",
            "it stays on the screen"
        );
        assert_eq!(list.view(171_000).cards[1].turn, 0);
        assert_eq!(list.view(171_000).solved, solved(1, "0", true));
        assert!(!open(&list).waits_for_another);
        server.rest(&mut list, 171_000);
        assert!(list.remove("one", "one-1", 171_000).is_some());
    }

    #[test]
    fn a_paused_import_brings_no_songs() {
        let mut server = Server::new(&songs(1, 0));
        let mut view = open_page(&mut server).view(5_000);
        for (status, brings) in [
            (Status::Queued, true),
            (Status::Running, true),
            (Status::Paused, false),
            (Status::Completed, false),
        ] {
            view.cards[0].status = status;
            assert_eq!(view.is_running(), brings, "{status:?}");
        }
    }

    #[test]
    fn pause_and_resume_do_not_take_the_second_press_that_was_meant_for_the_other() {
        let (pause, resume) = (ImportControl::Pause, ImportControl::Resume);
        let mut server = Server::new(&songs(1, 0));
        let mut list = open_page(&mut server);
        for (start, first, second) in [(5_000, pause, resume), (15_000, resume, pause)] {
            let mut press = |list: &mut ImportList, control, after: u64| {
                let now = start + after;
                let request = list.control("one", control, now)?;
                let answer = server.answer(&request.call);
                list.answer(&request, Ok(answer), now + 20).unwrap();
                Some(())
            };
            assert!(press(&mut list, first, 0).is_some());
            assert_eq!(press(&mut list, second, 150), None);
            // Who goes on pressing means the first one.
            assert_eq!(press(&mut list, second, 600), None);
            assert_eq!(press(&mut list, second, 1_099), None);
            assert!(press(&mut list, second, 1_599).is_some());
            assert_eq!(press(&mut list, first, 1_700), None);
            assert!(press(&mut list, first, 2_200).is_some());
            // What its question asked for is not in this place.
            let cancels = (list.clone()).control("one", ImportControl::Cancel, start + 2_230);
            assert!(cancels.is_some());
        }
    }

    #[test]
    fn a_button_that_now_takes_the_song_off_the_list_does_not_take_the_press_for_the_one_before() {
        let no_music = Failure::new(
            FailureCode::ImportNothingToImport,
            Stage::Import,
            RetryAdvice::NotRetryable,
            "Nothing to import",
        );
        let mut server = Server::new(&songs(0, 1));
        let mut list = open_page(&mut server);
        let main = |list: &ImportList| open(list).unwrap().song.unwrap().offer.main;
        assert!(try_again(&mut list, "one-0").is_some());
        server.item("one-0").failure = Some(no_music);
        assert_eq!(main(&list), Some(TransferAction::TryAgain));
        list.event(server.ends("one-0", Item::Failed), 5_000);
        assert_eq!(main(&list), Some(TransferAction::RemoveFromList));
        assert_eq!(list.remove("one", "one-0", 5_001), None);
        assert_eq!(list.remove("one", "one-0", 5_500), None);
        assert!(list.remove("one", "one-0", 6_000).is_some());
    }

    #[test]
    fn a_song_whose_files_are_not_those_of_the_scan_can_only_leave_the_list() {
        for (code, reason) in [
            (FailureCode::ImportFilesGone, ImportReason::FilesGone),
            (FailureCode::SourceFileChanged, ImportReason::FilesChanged),
        ] {
            let mut server = Server::new(&songs(1, 1));
            let mut list = open_page(&mut server);
            let request = try_again(&mut list, "one-0").expect("a request");
            let failure = Failure::new(code, Stage::Import, RetryAdvice::NotRetryable, "as it is");
            let refusal = ImportRefusal::of(&serde_json::to_value(failure).unwrap());
            // Its row says it, and goes on saying it.
            assert_eq!(list.answer(&request, Err(refusal), 5_000), Ok(()));
            list.refresh();
            server.serve_at(&mut list, 5_000);
            let song = open(&list).unwrap().song.unwrap();
            assert_eq!(
                (song.id.as_str(), song.reason, song.sent),
                ("one-0", reason, None)
            );
            assert_eq!(song.offer.main, Some(TransferAction::RemoveFromList));
            assert_eq!(song.offer.menu, [TransferAction::Details]);
            assert_eq!(list.open_songs(), 2);
            assert_eq!(list.remove("one", "one-0", 5_100), None);
            assert!(list.remove("one", "one-0", 6_000).is_some());
            // A song that was tried on another device is not that song any more.
            list.event(server.ends("one-0", Item::NeedsDecision), 7_000);
            list.event(server.ends("one-0", Item::NeedsDecision), 7_000);
            assert_eq!(
                open(&list).unwrap().song.unwrap().reason,
                ImportReason::NoMatch
            );
        }
    }

    fn kept(list: &ImportList) -> usize {
        (list.cards.values())
            .flat_map(|state| OpenKind::ALL.map(|kind| state.side(kind)))
            .map(|side| side.songs.len() + side.late.len())
            .sum()
    }

    #[test]
    fn only_the_songs_around_the_one_on_the_screen_are_kept_and_none_without_a_screen() {
        let mut server = Server::new(&vec![Item::Pending; 2_000]);
        let mut list = open_page(&mut server);
        list.show(false);
        for nth in 0..1_000 {
            list.event(server.ends(&format!("one-{nth}"), Item::NeedsDecision), 0);
            server.serve(&mut list);
        }
        assert_eq!((kept(&list), list.open_songs()), (0, 1_000));
        server.asked();
        list.show(true);
        server.serve(&mut list);
        assert_eq!(server.asked(), [page(NeedsMatch, 0, 50)]);

        // Whoever goes through them all finds each once, there and back.
        for place in 1..1_000 {
            list.turn("one", true);
            server.serve(&mut list);
            let id = format!("one-{place}");
            assert_eq!(shown(&list), is(NeedsMatch, &id, place + 1, 1_000));
            assert!(kept(&list) <= 2 * KEPT + PAGE, "{} at {place}", kept(&list));
        }
        for nth in 1_000..2_000 {
            list.event(server.ends(&format!("one-{nth}"), Item::NeedsDecision), 0);
            server.serve(&mut list);
        }
        assert_eq!(shown(&list), is(NeedsMatch, "one-999", 1_000, 2_000));
        assert!(kept(&list) <= 2 * KEPT + PAGE);
        for place in (400..999).rev() {
            list.turn("one", false);
            server.serve(&mut list);
            let id = format!("one-{place}");
            assert_eq!(shown(&list), is(NeedsMatch, &id, place + 1, 2_000));
        }

        // The same one is there again, wherever it is by then.
        list.show(false);
        assert_eq!(kept(&list), 0);
        assert_eq!(shown(&list), is(NeedsMatch, "none", 401, 2_000));
        for nth in 0..390 {
            list.event(server.ends(&format!("one-{nth}"), Item::Imported), 0);
        }
        list.show(true);
        server.serve(&mut list);
        assert_eq!(shown(&list), is(NeedsMatch, "one-400", 11, 1_610));
    }

    #[test]
    fn a_reconnect_reads_the_page_of_the_song_on_the_screen() {
        let mut server = Server::new(&songs(1_000, 0));
        let mut list = open_page(&mut server);
        for _ in 0..120 {
            list.turn("one", true);
            server.serve(&mut list);
        }
        server.asked();
        list.disconnected(0);
        server.ends("one-3", Item::Imported);
        list.connected();
        server.serve(&mut list);
        assert_eq!(server.asked(), [ImportCall::List, page(NeedsMatch, 95, 50)]);
        assert_eq!(shown(&list), is(NeedsMatch, "one-120", 120, 999));

        // The song on the screen went, with most of the others.
        list.disconnected(0);
        for nth in (0..1_000).filter(|nth| nth % 100 != 0) {
            server.ends(&format!("one-{nth}"), Item::Imported);
        }
        list.connected();
        server.serve(&mut list);
        assert_eq!(shown(&list), is(NeedsMatch, "one-200", 3, 10));
    }

    #[test]
    fn a_song_that_is_on_its_way_stays_in_sight_after_leaving_the_page() {
        let mut server = Server::new(&songs(0, 3));
        let mut list = open_page(&mut server);
        assert!(try_again(&mut list, "one-0").is_some());
        server.claims("one-0");
        list.show(false);
        list.show(true);
        assert_eq!(shown(&list), is(Failed, "one-0", 1, 3));
        assert_eq!(open(&list).unwrap().song.unwrap().sent, Some(Sent::Import));
        list.show(false);
        list.event(server.ends("one-0", Item::Imported), 0);
        assert_eq!(kept(&list), 0);
        list.show(true);
        server.serve(&mut list);
        assert_eq!(shown(&list), is(Failed, "one-1", 1, 2));
    }

    #[test]
    fn a_page_that_an_event_of_the_same_second_overtook_brings_nothing_back() {
        let mut server = Server::new(&songs(3, 0));
        server.batch("one").status = Status::Completed;
        let mut list = open_page(&mut server);
        list.refresh();
        let request = list.requests(0).remove(0);
        let listed = server.answer(&request.call);
        list.answer(&request, Ok(listed), 0).unwrap();
        let request = list.requests(0).remove(0);
        let old = server.answer(&request.call);
        server.stands_still = true;
        let mut event = server.ends("one-1", Item::Dismissed);
        let ImportAnswer::Detail(page) = &old else {
            panic!("a page");
        };
        event.batch.updated_at.clone_from(&page.batch.updated_at);
        list.event(event, 0);
        assert_eq!(shown(&list), is(NeedsMatch, "one-0", 1, 2));
        list.answer(&request, Ok(old), 0).unwrap();
        assert_eq!(list.open_songs(), 2);
        assert_eq!(shown(&list), is(NeedsMatch, "one-0", 1, 2));
        list.turn("one", true);
        assert_eq!(shown(&list), is(NeedsMatch, "one-2", 2, 2));
    }

    #[test]
    fn numbers_that_contradict_each_other_within_a_second_are_asked_for_again() {
        let mut server = Server::new(&[Item::Pending; 3]);
        let mut list = open_page(&mut server);
        server.stands_still = true;
        // Two that end at once can be told in the wrong order.
        let first = server.ends("one-0", Item::Failed);
        let second = server.ends("one-1", Item::Imported);
        list.event(second, 1_000);
        list.event(first, 1_000);
        assert_eq!(list.view(1_000).cards[0].progress, Some((2, 3)));
        assert_eq!(list.changes_in(1_000), Some(1_000));
        // The next one settles it.
        let mut goes_on = list.clone();
        goes_on.event(server.ends("one-2", Item::Imported), 1_200);
        assert_eq!(goes_on.changes_in(1_200), None);
        server.rest(&mut list, 1_000);
        assert_eq!(list.batches(), &server.batches[..]);
        assert_eq!(shown(&list), is(Failed, "one-0", 1, 1));
    }

    #[test]
    fn an_import_counts_as_unfinished_until_it_is_over() {
        let mut server = Server::new(&songs(1, 0));
        for (id, status) in [("two", Status::Paused), ("three", Status::Completed)] {
            server.add(id, &songs(0, 1));
            server.batch(id).status = status;
        }
        let list = open_page(&mut server);
        assert_eq!((list.view(0).unfinished(), list.open_songs()), (2, 3));
    }

    fn solved(nth: u32, song: &str, is_imported: bool) -> Option<Solved> {
        Some(Solved {
            nth,
            batch: "one".into(),
            item: format!("one-{song}"),
            title: song.into(),
            is_imported,
        })
    }

    #[test]
    fn a_song_is_told_as_solved_once_and_files_that_arrive_by_themselves_never() {
        let mut server = Server::new(&[Item::Failed, Item::Failed, Item::Pending]);
        let mut list = open_page(&mut server);
        list.event(server.ends("one-2", Item::Imported), 0);
        list.event(server.ends("one-1", Item::Imported), 0);
        assert_eq!(list.view(0).solved, None, "another device did that");

        // It failed once more, so nothing is solved.
        let request = try_again(&mut list, "one-0").expect("a request");
        list.event(server.ends("one-0", Item::Failed), 1_000);
        assert_eq!(
            list.answer(&request, Err(ImportRefusal::NoAnswer), 1_000),
            Ok(())
        );
        assert_eq!(list.view(1_000).solved, None);

        // The last one is told also where its import needs nothing more.
        let request = list.remove("one", "one-0", 2_000).expect("a request");
        server.batch("one").status = Status::Completed;
        let answer = server.answer(&request.call);
        list.answer(&request, Ok(answer), 2_000).unwrap();
        assert!(list.view(2_000).cards[0].is_settled());
        assert_eq!(list.view(2_000).solved, solved(1, "0", false));
    }

    #[test]
    fn a_page_that_did_not_come_is_told_beside_the_song_and_an_old_song_cannot_be_sent() {
        let mut server = Server::new(&songs(60, 0));
        let mut list = open_page(&mut server);
        for _ in 0..49 {
            list.turn("one", true);
        }
        let none = ImportRefusal::NoAnswer;
        let refuse = |list: &mut ImportList| {
            let request = list.requests(0).remove(0);
            list.answer(&request, Err(none), 0).unwrap();
        };
        refuse(&mut list);
        let there = open(&list).unwrap();
        assert_eq!((there.load_refused, there.is_stale), (Some(none), false));
        assert!(try_again(&mut list.clone(), "one-49").is_some());
        // The arrow asks at once.
        list.turn("one", true);
        assert_eq!(open(&list).unwrap().load_refused, None);
        server.serve(&mut list);
        assert_eq!(shown(&list), is(NeedsMatch, "one-50", 51, 60));

        list.refresh();
        let request = list.requests(0).remove(0);
        let answer = server.answer(&request.call);
        list.answer(&request, Ok(answer), 0).unwrap();
        refuse(&mut list);
        let there = open(&list).unwrap();
        assert_eq!((there.load_refused, there.is_stale), (Some(none), true));
        assert_eq!(try_again(&mut list, "one-50"), None);
        list.read_again("one");
        server.serve(&mut list);
        assert!(try_again(&mut list, "one-50").is_some());
    }

    #[test]
    fn a_song_another_device_works_on_leaves_its_numbers_behind_for_a_while() {
        let mut server = Server::new(&[Item::Failed, Item::Failed, Item::Failed, Item::Pending]);
        let mut list = open_page(&mut server);
        server.claims("one-0");
        list.refresh();
        server.serve(&mut list);
        assert_eq!(shown(&list).map(|s| (s.1, s.3)), Some(("one-1".into(), 2)));
        server.asked();
        list.event(server.ends("one-3", Item::Imported), 0);
        server.serve(&mut list);
        assert_eq!(list.open_songs(), 2);
        // It failed there too.
        list.event(server.ends("one-0", Item::Failed), 0);
        server.serve(&mut list);
        assert_eq!(server.asked(), []);
        assert_eq!(shown(&list), is(Failed, "one-1", 2, 3));
    }

    /// Whatever two devices do, however late the answers are, wherever the connection breaks and
    /// whatever fails after it: once it is quiet, the page shows what the server has, and nobody
    /// had to ask for it.
    #[test]
    fn a_page_ends_with_the_truth_of_the_server_whatever_happened_on_the_way() {
        for seed in 1..600_u64 {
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
            let all: Vec<Item> = (0..40 + roll(260)).map(|_| of(roll(9))).collect();
            let mut server = Server::new(&all);
            let mut list = ImportList::default();
            let mut now = 0;
            list.start(now);
            list.connected();
            list.show(true);
            let mut is_connected = true;
            let mut events = vec![];
            let mut requests: Vec<ImportRequest> = vec![];
            let mut answers = vec![];
            // What the server works on for this device, and for the other one.
            let mut works: Vec<(Option<ImportRequest>, String)> = vec![];
            for _ in 0..400 {
                now += roll(3) * roll(400);
                requests.extend(list.requests(now));
                server.stands_still = roll(3) > 0;
                match roll(10) {
                    0 | 1 => {
                        let id = format!("one-{}", roll(all.len() as u64));
                        if server.item(&id).status != Item::Importing {
                            let event = server.ends(&id, of(roll(9)));
                            events.extend(is_connected.then_some(event));
                        }
                    }
                    2 if !events.is_empty() => list.event(events.remove(0), now),
                    3 if !requests.is_empty() => {
                        let request = requests.remove(roll(requests.len() as u64) as usize);
                        let answer = match (&request.call, roll(6)) {
                            (_, 0) => Err(ImportRefusal::NoAnswer),
                            (ImportCall::Resolve { item, .. }, _) if server.claims(item) => {
                                works.push((Some(request.clone()), item.clone()));
                                continue;
                            }
                            (ImportCall::Resolve { .. }, _) => Err(moved_on()),
                            _ => Ok(server.answer(&request.call)),
                        };
                        answers.push((request, answer));
                    }
                    4 if !answers.is_empty() => {
                        let nth = roll(answers.len() as u64) as usize;
                        let (request, answer) = answers.remove(nth);
                        list.answer(&request, answer, now).ok();
                    }
                    5 => {
                        list.turn("one", roll(4) > 0);
                        if roll(5) == 0 {
                            list.show_kind("one", OpenKind::ALL[roll(2) as usize]);
                        }
                        if roll(20) == 0 {
                            list.show(false);
                        }
                        list.show(list.is_shown || roll(3) == 0);
                    }
                    6 => {
                        if let Some(song) = open(&list).and_then(|open| open.song) {
                            let sent = list.import("one", &song.id, ImportChoice::Auto, now);
                            requests.extend(sent);
                            let again = list.import("one", &song.id, ImportChoice::Auto, now);
                            assert_eq!(again, None, "seed {seed}");
                        }
                    }
                    7 if !works.is_empty() => {
                        let (request, id) = works.remove(roll(works.len() as u64) as usize);
                        let event = server.ends(&id, of(roll(9)));
                        events.extend(is_connected.then_some(event));
                        // The answer can be lost while the server was at it.
                        if let Some(request) = request {
                            let answer = match roll(3) {
                                0 => Err(ImportRefusal::NoAnswer),
                                _ => Ok(server.detail("one", None, (0, 50))),
                            };
                            answers.push((request, answer));
                        }
                    }
                    8 if roll(6) == 0 => {
                        is_connected = !is_connected;
                        events.clear();
                        match is_connected {
                            true if roll(2) == 0 => {
                                list.opened(now);
                                list.connected();
                            }
                            true => list.connected(),
                            false => list.disconnected(now),
                        }
                    }
                    9 if roll(4) == 0 => {
                        let id = format!("one-{}", roll(all.len() as u64));
                        if server.claims(&id) {
                            works.push((None, id));
                        }
                    }
                    _ => {}
                }
            }
            if !is_connected {
                list.connected();
            }
            server.stands_still = false;
            for (request, id) in works {
                events.push(server.ends(&id, of(roll(9))));
                answers.extend(request.map(|request| (request, Err(ImportRefusal::NoAnswer))));
            }
            for event in events {
                list.event(event, now);
            }
            for (request, answer) in answers {
                list.answer(&request, answer, now).ok();
            }
            for request in requests {
                let answer = match (&request.call, roll(2)) {
                    (ImportCall::Resolve { .. }, _) | (_, 0) => Err(ImportRefusal::NoAnswer),
                    _ => Ok(server.answer(&request.call)),
                };
                list.answer(&request, answer, now).ok();
            }
            list.show(true);
            server.rest(&mut list, now);

            let known = server.batch("one").clone();
            assert!(!list.view(now + 60_000).is_held, "seed {seed}");
            assert_eq!(list.batches(), std::slice::from_ref(&known), "seed {seed}");
            for kind in OpenKind::ALL {
                list.show_kind("one", kind);
                server.serve(&mut list);
                let place = open(&list).filter(|open| open.kind == kind);
                for _ in 1..place.map_or(1, |open| open.place) {
                    list.turn("one", false);
                    server.serve(&mut list);
                }
                let mut seen = vec![];
                while let Some(open) = open(&list).filter(|open| open.kind == kind) {
                    assert_eq!(open.total(), kind.count(&known), "seed {seed}");
                    let song = open.song.clone().expect("a song");
                    assert_eq!((song.sent, open.waits_for_another), (None, false));
                    seen.push(song.id);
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
