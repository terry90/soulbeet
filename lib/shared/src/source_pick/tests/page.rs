//! A page and the record it reads, so that a test can say what a client does.

use std::cell::RefCell;
use std::ops::{Deref, DerefMut};
use std::rc::Rc;

use super::*;

#[derive(Default)]
pub(super) struct Page {
    pick: SourcePick,
    record: Rc<RefCell<SentRecord>>,
}

/// With a record of its own, to go two ways from one place.
impl Clone for Page {
    fn clone(&self) -> Self {
        Self {
            pick: self.pick.clone(),
            record: Rc::new(RefCell::new(self.record.borrow().clone())),
        }
    }
}

impl Deref for Page {
    type Target = SourcePick;
    fn deref(&self) -> &SourcePick {
        &self.pick
    }
}

impl DerefMut for Page {
    fn deref_mut(&mut self) -> &mut SourcePick {
        &mut self.pick
    }
}

impl Page {
    pub fn with_found(search_id: &str, groups: Vec<DownloadableGroup>) -> Self {
        Self {
            pick: SourcePick::with_found(search_id, groups),
            ..Self::default()
        }
    }

    /// `other`, in the session of this page.
    pub fn beside(&self, other: Page) -> Page {
        Page {
            pick: other.pick,
            record: self.record.clone(),
        }
    }

    pub fn search_found(
        &mut self,
        whose: SearchFor,
        backend: &str,
        search_id: &str,
        groups: Vec<DownloadableGroup>,
        done: bool,
    ) {
        let record = self.record.borrow();
        (self.pick).search_found(&record, whose, backend, search_id, groups, done);
    }

    pub fn other_source_query(&self, searched: &DownloadQuery) -> Option<DownloadQuery> {
        self.pick
            .other_source_query(&self.record.borrow(), searched)
    }

    pub fn toggle_card(&mut self, card: &str) {
        self.pick.toggle_card(&self.record.borrow(), card);
    }

    pub fn toggle_song(&mut self, song: &str) {
        self.pick.toggle_song(&self.record.borrow(), song);
    }

    pub fn toggle_all(&mut self, card: &str) {
        self.pick.toggle_all(&self.record.borrow(), card);
    }

    pub fn set_sort(&mut self, sort: SourceSort) {
        self.pick.set_sort(&self.record.borrow(), sort);
    }

    pub fn set_service(&mut self, service: Option<String>) {
        self.pick.set_service(&self.record.borrow(), service);
    }

    pub fn counts_down(&self, now_ms: i64) -> bool {
        self.pick.counts_down(&self.record.borrow(), now_ms)
    }

    pub fn send_ticked<'a>(
        &mut self,
        now_ms: i64,
        listed: impl IntoIterator<Item = &'a DownloadProgress>,
    ) -> Vec<SendRequest> {
        (self.pick).send_ticked(&mut self.record.borrow_mut(), now_ms, listed)
    }

    pub fn retry<'a>(
        &mut self,
        now_ms: i64,
        listed: impl IntoIterator<Item = &'a DownloadProgress>,
    ) -> Vec<SendRequest> {
        (self.pick).retry(&mut self.record.borrow_mut(), now_ms, listed)
    }

    pub fn take_all_queued(&mut self) -> Option<AllQueued> {
        self.pick.take_all_queued(&self.record.borrow())
    }

    pub fn choose_other_source(&mut self) -> bool {
        self.pick.choose_other_source(&self.record.borrow())
    }

    pub fn leave_other_source(&mut self) -> Option<String> {
        self.pick.leave_other_source(&self.record.borrow())
    }

    pub fn view(&self, now_ms: i64) -> PickView {
        self.pick.view(&self.record.borrow(), now_ms)
    }

    pub fn answered(
        &mut self,
        request: &SendRequest,
        answer: Result<Vec<QueuedDownload>, Option<Failure>>,
        now_ms: i64,
    ) {
        (self.record.borrow_mut()).answered(request, answer, now_ms);
    }

    pub fn compare_with_transfers<'a>(
        &mut self,
        rows: impl IntoIterator<Item = &'a DownloadProgress>,
        now_ms: i64,
    ) -> bool {
        (self.record.borrow_mut()).compare_with_transfers(rows, now_ms)
    }

    pub fn waits(&self, now_ms: i64) -> bool {
        self.record.borrow().waits(now_ms)
    }

    pub fn asks_at_ms(&self) -> Option<i64> {
        self.record.borrow().asks_at_ms()
    }

    /// The listener opens a page.
    pub fn check(&mut self, now_ms: i64) {
        self.record.borrow_mut().check(now_ms);
    }

    pub fn sees_others(&mut self, rows: &[DownloadProgress]) -> bool {
        self.record.borrow_mut().sees_others(rows)
    }

    pub fn transfers_changed(&mut self, now_ms: i64) {
        self.record.borrow_mut().transfers_changed(now_ms);
    }

    pub fn ask(&mut self, now_ms: i64) -> Vec<Unanswered> {
        self.record.borrow_mut().ask(now_ms)
    }

    pub fn told(&mut self, asked: &Unanswered, states: &[SentFileState], now_ms: i64) -> bool {
        self.record.borrow_mut().told(asked, states, now_ms)
    }

    /// The listener signs out, so every page goes with the record.
    pub fn signs_out(&mut self) {
        self.record.borrow_mut().forget();
        self.pick = SourcePick::default();
    }
}
