//! What one client knows about the messages of its listener. A message counts as read only once the
//! server has confirmed it, and an answer that is older than what is known already takes nothing back.

use crate::notifications::{NotificationListPage, UserNotificationDto};

/// Asked for with every list. The clients show no more than this.
pub const INBOX_PAGE: usize = 50;

#[derive(Debug, Clone, PartialEq)]
pub struct InboxRow {
    pub message: UserNotificationDto,
    pub unread: bool,
    /// When this client first knew it.
    known: u64,
    /// When it arrived live, 0 when it came with a list.
    live: u64,
    /// When the server confirmed here that it is read.
    read: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InboxAct {
    /// Everything up to the newest message known at the press.
    ReadAll {
        up_to: Option<String>,
    },
    Read(Vec<String>),
    Dismiss(Vec<String>),
}

/// A press on its way to the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InboxWrite {
    account: u64,
    number: u64,
    pressed: u64,
    pub act: InboxAct,
    /// It was sent before and no answer came, so the server may have done it.
    pub unclear: bool,
}

/// A request for the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InboxLook {
    account: u64,
    number: u64,
    moment: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InboxTrouble {
    ReadAll,
    Read,
    Dismiss,
    List,
}

/// What stands between the title and Close.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InboxHeader {
    Quiet,
    Unread,
    Marking,
    Failed(InboxTrouble),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InboxList {
    Loading,
    Failed,
    Empty,
    Rows,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Inbox {
    account: u64,
    /// Counts presses, arrivals and confirmations.
    moment: u64,
    looks: u64,
    shown: u64,
    writes_begun: u64,
    loaded: bool,
    list_failed: bool,
    rows: Vec<InboxRow>,
    unread: u64,
    newest: Option<String>,
    writes: Vec<InboxWrite>,
    trouble: Option<InboxWrite>,
    dismissed: Vec<(String, u64)>,
    all_read: u64,
    confirmed: u64,
}

impl Inbox {
    /// Another account or another server: nothing known counts any more, and no answer under way.
    pub fn reset(&mut self) {
        *self = Self {
            account: self.account + 1,
            ..Self::default()
        };
    }

    pub fn unread(&self) -> u64 {
        self.unread
    }

    /// Without the rows whose dismissal is under way.
    pub fn rows(&self) -> impl Iterator<Item = &InboxRow> {
        self.rows.iter().filter(|row| {
            !self.writes.iter().any(|write| match &write.act {
                InboxAct::Dismiss(ids) => ids.contains(&row.message.id),
                _ => false,
            })
        })
    }

    /// The message that told of this shared music.
    pub fn message_of_batch(&self, batch_id: &str) -> Option<&UserNotificationDto> {
        self.rows.iter().map(|row| &row.message).find(|message| {
            message
                .share_payload()
                .is_some_and(|share| share.batch_id == batch_id)
        })
    }

    pub fn header(&self) -> InboxHeader {
        if self.marking().is_some() {
            InboxHeader::Marking
        } else if let Some(write) = &self.trouble {
            InboxHeader::Failed(match write.act {
                InboxAct::ReadAll { .. } => InboxTrouble::ReadAll,
                InboxAct::Read(_) => InboxTrouble::Read,
                InboxAct::Dismiss(_) => InboxTrouble::Dismiss,
            })
        } else if self.loaded && self.list_failed {
            InboxHeader::Failed(InboxTrouble::List)
        } else if self.loaded && self.unread > 0 {
            InboxHeader::Unread
        } else {
            InboxHeader::Quiet
        }
    }

    pub fn list(&self) -> InboxList {
        if self.rows().next().is_some() {
            InboxList::Rows
        } else if self.loaded {
            InboxList::Empty
        } else if self.list_failed {
            InboxList::Failed
        } else {
            InboxList::Loading
        }
    }

    pub fn look(&mut self) -> InboxLook {
        self.looks += 1;
        self.list_failed = false;
        InboxLook {
            account: self.account,
            number: self.looks,
            moment: self.moment,
        }
    }

    /// Whether the list has to be asked for once more, because it was on its way while something
    /// arrived or was confirmed here.
    pub fn listed(&mut self, look: InboxLook, page: NotificationListPage) -> bool {
        if look.account != self.account || look.number <= self.shown {
            return false;
        }
        self.shown = look.number;
        self.loaded = true;
        self.list_failed = false;
        self.dismissed.retain(|(_, at)| *at > look.moment);

        let mut unread = page.unread_count;
        let mut rows: Vec<InboxRow> = Vec::with_capacity(page.items.len());
        for message in page.items {
            let listed_unread = message.is_unread();
            if self.dismissed.iter().any(|(id, _)| *id == message.id) {
                unread = unread.saturating_sub(listed_unread.into());
                continue;
            }
            let known = self.row(&message.id);
            let read_since = known.is_some_and(|row| !row.unread && row.read > look.moment);
            if listed_unread && read_since {
                unread = unread.saturating_sub(1);
            }
            rows.push(InboxRow {
                unread: listed_unread && !read_since,
                known: known.map_or(self.moment, |row| row.known),
                live: known.map_or(0, |row| row.live),
                read: known.map_or(0, |row| row.read),
                message,
            });
        }

        let mut arrived: Vec<InboxRow> = self
            .rows
            .iter()
            .filter(|row| row.live > look.moment)
            .filter(|row| {
                rows.iter()
                    .all(|listed| listed.message.id != row.message.id)
            })
            .cloned()
            .collect();
        unread += arrived.iter().filter(|row| row.unread).count() as u64;
        let again = !arrived.is_empty() || self.confirmed > look.moment;
        if arrived.is_empty() {
            self.newest = page.newest_id;
        }
        arrived.append(&mut rows);
        self.rows = arrived;
        self.unread = if self.all_read > look.moment {
            self.unread_rows()
        } else {
            unread
        };
        if !again
            && self
                .trouble
                .as_ref()
                .is_some_and(|write| self.is_done(write))
        {
            self.trouble = None;
        }
        again
    }

    pub fn not_listed(&mut self, look: InboxLook) {
        if look.account == self.account && look.number == self.looks {
            self.list_failed = true;
        }
    }

    /// A message over the live connection. Whether it is new here.
    pub fn arrived(&mut self, message: UserNotificationDto) -> bool {
        if self.dismissed.iter().any(|(id, _)| *id == message.id) {
            return false;
        }
        if let Some(row) = self
            .rows
            .iter_mut()
            .find(|row| row.message.id == message.id)
        {
            if row.unread && !message.is_unread() {
                row.unread = false;
                self.unread = self.unread.saturating_sub(1);
            }
            row.message = message;
            return false;
        }
        self.moment += 1;
        self.newest = Some(message.id.clone());
        let unread = message.is_unread();
        self.unread += u64::from(unread);
        let row = InboxRow {
            message,
            unread,
            known: self.moment,
            live: self.moment,
            read: 0,
        };
        self.rows.insert(0, row);
        true
    }

    pub fn read_all(&mut self) -> Option<InboxWrite> {
        if !self.loaded || self.unread == 0 || self.marking().is_some() {
            return None;
        }
        if !matches!(&self.trouble, Some(write) if matches!(write.act, InboxAct::Dismiss(_))) {
            self.trouble = None;
        }
        let up_to = self.newest.clone();
        Some(self.begin(InboxAct::ReadAll { up_to }))
    }

    /// The message was opened. It need not be in the list: a link can lead to an older one.
    pub fn read(&mut self, id: &str) -> Option<InboxWrite> {
        let known = self.row(id);
        if known.is_some_and(|row| !row.unread) {
            return None;
        }
        let under_way = self.writes.iter().any(|write| match &write.act {
            InboxAct::ReadAll { .. } => known.is_some_and(|row| row.known <= write.pressed),
            InboxAct::Read(ids) | InboxAct::Dismiss(ids) => ids.iter().any(|other| other == id),
        });
        if under_way {
            return None;
        }
        self.forget_trouble(&[id.to_string()], false);
        Some(self.begin(InboxAct::Read(vec![id.to_string()])))
    }

    pub fn dismiss(&mut self, id: &str) -> Option<InboxWrite> {
        if !self.rows().any(|row| row.message.id == id) {
            return None;
        }
        self.forget_trouble(&[id.to_string()], true);
        Some(self.begin(InboxAct::Dismiss(vec![id.to_string()])))
    }

    /// The same press once more, with the same newest message as then.
    pub fn retry(&mut self) -> Option<InboxWrite> {
        let mut write = self.trouble.take()?;
        self.writes_begun += 1;
        write.number = self.writes_begun;
        self.writes.push(write.clone());
        Some(write)
    }

    /// Whether the list as it is now shows that the server has done it.
    pub fn is_done(&self, write: &InboxWrite) -> bool {
        match &write.act {
            InboxAct::ReadAll { .. } => {
                let later = self
                    .rows
                    .iter()
                    .filter(|row| row.unread && row.known > write.pressed);
                self.unread <= later.count() as u64
            }
            InboxAct::Read(ids) => {
                self.unread == 0
                    || ids
                        .iter()
                        .all(|id| self.row(id).is_some_and(|row| !row.unread))
            }
            InboxAct::Dismiss(ids) => ids.iter().all(|id| self.row(id).is_none()),
        }
    }

    /// The server has done it and says how many are unread. Whether the list has to be asked for
    /// again, because that is not the number known here.
    pub fn confirm(&mut self, write: &InboxWrite, unread: Option<u64>) -> bool {
        if !self.ended(write) {
            return false;
        }
        self.moment += 1;
        self.confirmed = self.moment;
        match &write.act {
            InboxAct::ReadAll { .. } => {
                for row in &mut self.rows {
                    if row.known <= write.pressed {
                        row.unread = false;
                        row.read = self.moment;
                    }
                }
                self.all_read = self.moment;
                self.unread = self.unread_rows();
                if matches!(&self.trouble, Some(old) if !matches!(old.act, InboxAct::Dismiss(_))) {
                    self.trouble = None;
                }
            }
            InboxAct::Read(ids) => {
                for row in &mut self.rows {
                    if row.unread && ids.contains(&row.message.id) {
                        row.unread = false;
                        row.read = self.moment;
                        self.unread = self.unread.saturating_sub(1);
                    }
                }
                self.forget_trouble(ids, false);
            }
            InboxAct::Dismiss(ids) => {
                for id in ids {
                    if self.row(id).is_some_and(|row| row.unread) {
                        self.unread = self.unread.saturating_sub(1);
                    }
                    self.dismissed.push((id.clone(), self.moment));
                }
                self.rows.retain(|row| !ids.contains(&row.message.id));
                self.forget_trouble(ids, true);
                self.forget_trouble(ids, false);
            }
        }
        unread.is_some_and(|unread| unread != self.unread)
    }

    /// The server refused it, or nobody knows. Nothing shown was taken back.
    pub fn refuse(&mut self, mut write: InboxWrite) {
        if !self.ended(&write) {
            return;
        }
        if let Some(old) = self.trouble.take() {
            match (old.act, &mut write.act) {
                (act @ InboxAct::ReadAll { .. }, InboxAct::Read(_)) => {
                    write = InboxWrite { act, ..old };
                }
                (InboxAct::Read(mut ids), InboxAct::Read(more))
                | (InboxAct::Dismiss(mut ids), InboxAct::Dismiss(more)) => {
                    ids.retain(|id| !more.contains(id));
                    more.extend(ids);
                    write.unclear |= old.unclear;
                }
                _ => {}
            }
        }
        self.trouble = Some(write);
    }

    fn row(&self, id: &str) -> Option<&InboxRow> {
        self.rows.iter().find(|row| row.message.id == id)
    }

    fn unread_rows(&self) -> u64 {
        self.rows.iter().filter(|row| row.unread).count() as u64
    }

    fn marking(&self) -> Option<&InboxWrite> {
        self.writes
            .iter()
            .find(|write| matches!(write.act, InboxAct::ReadAll { .. }))
    }

    fn begin(&mut self, act: InboxAct) -> InboxWrite {
        self.writes_begun += 1;
        let write = InboxWrite {
            account: self.account,
            number: self.writes_begun,
            pressed: self.moment,
            act,
            unclear: false,
        };
        // What becomes known from here on was not there at the press.
        self.moment += 1;
        self.writes.push(write.clone());
        write
    }

    fn ended(&mut self, write: &InboxWrite) -> bool {
        let before = self.writes.len();
        self.writes
            .retain(|other| write.account != self.account || other.number != write.number);
        self.writes.len() < before
    }

    fn forget_trouble(&mut self, done: &[String], dismissed: bool) {
        let Some(write) = &mut self.trouble else {
            return;
        };
        let ids = match &mut write.act {
            InboxAct::Read(ids) if !dismissed => ids,
            InboxAct::Dismiss(ids) if dismissed => ids,
            _ => return,
        };
        ids.retain(|id| !done.contains(id));
        if ids.is_empty() {
            self.trouble = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notifications::NotificationKind;

    fn message(n: usize, unread: bool) -> UserNotificationDto {
        UserNotificationDto {
            id: format!("n-{n}"),
            kind: NotificationKind::ShareReceived,
            title: String::new(),
            body: String::new(),
            payload: serde_json::Value::Null,
            created_at: "2026-12-12T12:00:00Z".into(),
            read_at: (!unread).then(|| "2026-12-12T13:00:00Z".into()),
        }
    }

    /// The newest messages first: `unread` of them, then two that are read.
    fn page(newest: usize, unread: usize) -> NotificationListPage {
        let items = (0..unread + 2)
            .map(|i| message(newest - i, i < unread))
            .take(INBOX_PAGE)
            .collect();
        NotificationListPage {
            items,
            unread_count: unread as u64,
            next_cursor: None,
            newest_id: Some(format!("n-{newest}")),
        }
    }

    fn opened(unread: usize) -> Inbox {
        let mut inbox = Inbox::default();
        let look = inbox.look();
        assert!(!inbox.listed(look, page(1_000, unread)));
        inbox
    }

    fn ids(inbox: &Inbox) -> Vec<&str> {
        inbox.rows().map(|row| row.message.id.as_str()).collect()
    }

    fn dots(inbox: &Inbox) -> Vec<&str> {
        let unread = inbox.rows().filter(|row| row.unread);
        unread.map(|row| row.message.id.as_str()).collect()
    }

    #[test]
    fn dots_stay_through_a_refusal_and_go_with_the_confirmed_retry() {
        let mut inbox = opened(2);
        assert_eq!(inbox.header(), InboxHeader::Unread);
        let write = inbox.read_all().unwrap();
        assert_eq!(
            write.act,
            InboxAct::ReadAll {
                up_to: Some("n-1000".into())
            }
        );
        assert_eq!(inbox.header(), InboxHeader::Marking);
        assert_eq!(inbox.read_all(), None, "one press, one request");
        assert_eq!((inbox.unread(), dots(&inbox).len()), (2, 2));

        inbox.refuse(write.clone());
        assert_eq!(inbox.header(), InboxHeader::Failed(InboxTrouble::ReadAll));
        assert_eq!((inbox.unread(), dots(&inbox).len()), (2, 2));

        let again = inbox.retry().unwrap();
        assert_eq!(again.act, write.act);
        assert_eq!(inbox.header(), InboxHeader::Marking);
        assert!(!inbox.confirm(&again, Some(0)));
        assert_eq!(inbox.header(), InboxHeader::Quiet);
        assert_eq!((inbox.unread(), dots(&inbox).len()), (0, 0));
        assert_eq!(ids(&inbox).len(), 4, "the rows stay");
    }

    #[test]
    fn marking_covers_more_than_the_rows_shown_and_nothing_that_arrives_later() {
        let mut inbox = opened(230);
        assert_eq!((inbox.unread(), ids(&inbox).len()), (230, INBOX_PAGE));
        let write = inbox.read_all().unwrap();
        assert!(inbox.arrived(message(1_001, true)));
        assert_eq!(inbox.unread(), 231);

        assert!(!inbox.confirm(&write, Some(1)));
        assert_eq!(dots(&inbox), ["n-1001"]);
        assert_eq!((inbox.unread(), inbox.header()), (1, InboxHeader::Unread));
        assert_eq!(
            inbox.read_all().unwrap().act,
            InboxAct::ReadAll {
                up_to: Some("n-1001".into())
            }
        );
    }

    #[test]
    fn a_share_that_came_with_a_list_after_the_press_keeps_its_dot() {
        let mut inbox = opened(2);
        let write = inbox.read_all().unwrap();
        let look = inbox.look();
        inbox.listed(look, page(1_001, 3));
        assert!(!inbox.confirm(&write, Some(1)));
        assert_eq!(dots(&inbox), ["n-1001"]);
    }

    #[test]
    fn a_retry_does_not_cover_what_arrived_after_the_first_press() {
        let mut inbox = opened(1);
        let write = inbox.read_all().unwrap();
        inbox.refuse(write.clone());
        inbox.arrived(message(1_001, true));
        let again = inbox.retry().unwrap();
        assert_eq!(again.act, write.act);
        inbox.confirm(&again, Some(1));
        assert_eq!(dots(&inbox), ["n-1001"]);
    }

    #[test]
    fn a_live_message_wins_over_a_list_that_was_already_on_its_way() {
        let mut inbox = opened(1);
        let late = inbox.look();
        assert!(inbox.arrived(message(1_001, true)));
        assert!(inbox.listed(late, page(1_000, 1)), "asks once more");
        assert_eq!((inbox.unread(), ids(&inbox)[0]), (2, "n-1001"));

        // A list that has the message already counts it once.
        let look = inbox.look();
        inbox.arrived(message(1_002, true));
        assert!(!inbox.listed(look, page(1_002, 3)));
        assert_eq!((inbox.unread(), ids(&inbox).len()), (3, 5));
        assert!(
            !inbox.arrived(message(1_002, true)),
            "the same message again is not new"
        );
        assert_eq!(inbox.unread(), 3);
    }

    #[test]
    fn an_older_list_changes_nothing() {
        let mut inbox = Inbox::default();
        let (first, second) = (inbox.look(), inbox.look());
        inbox.listed(second, page(1_000, 1));
        let shown = inbox.clone();
        assert!(!inbox.listed(first, page(900, 9)));
        inbox.not_listed(first);
        assert_eq!(inbox, shown);
    }

    #[test]
    fn a_list_from_before_the_confirmation_brings_no_dot_back() {
        let mut inbox = opened(230);
        let late = inbox.look();
        let write = inbox.read_all().unwrap();
        inbox.confirm(&write, Some(0));
        assert!(inbox.listed(late, page(1_000, 230)));
        assert_eq!((inbox.unread(), dots(&inbox).len()), (0, 0));

        let mut inbox = opened(2);
        let late = inbox.look();
        let (read, gone) = (
            inbox.read("n-1000").unwrap(),
            inbox.dismiss("n-999").unwrap(),
        );
        inbox.confirm(&read, Some(1));
        inbox.confirm(&gone, Some(0));
        assert!(inbox.listed(late, page(1_000, 2)));
        assert_eq!(
            (inbox.unread(), ids(&inbox)),
            (0, vec!["n-1000", "n-998", "n-997"])
        );
    }

    #[test]
    fn answers_for_another_account_change_nothing() {
        let mut inbox = opened(2);
        let (look, write) = (inbox.look(), inbox.read_all().unwrap());
        inbox.reset();
        assert_eq!((inbox.list(), inbox.unread()), (InboxList::Loading, 0));
        let own = inbox.look();
        inbox.listed(own, page(50, 1));
        // The numbers of the new account start again, so the old press could look like this one.
        let mine = inbox.read_all().unwrap();
        let shown = inbox.clone();
        inbox.listed(look, page(1_000, 2));
        inbox.confirm(&write, Some(0));
        inbox.refuse(write);
        assert_eq!(inbox, shown);
        inbox.confirm(&mine, Some(0));
        assert_eq!(inbox.unread(), 0);
    }

    #[test]
    fn a_dismissed_row_comes_back_in_its_place_only_when_refused() {
        let mut inbox = opened(2);
        let write = inbox.dismiss("n-999").unwrap();
        assert_eq!(ids(&inbox), ["n-1000", "n-998", "n-997"]);
        assert_eq!(inbox.unread(), 2, "the number waits for the server");
        assert_eq!(inbox.dismiss("n-999"), None);
        inbox.refuse(write);
        assert_eq!(ids(&inbox), ["n-1000", "n-999", "n-998", "n-997"]);
        assert_eq!(inbox.header(), InboxHeader::Failed(InboxTrouble::Dismiss));

        let other = inbox.dismiss("n-998").unwrap();
        inbox.refuse(other);
        let both = inbox.retry().unwrap();
        assert_eq!(
            both.act,
            InboxAct::Dismiss(vec!["n-998".into(), "n-999".into()])
        );
        assert_eq!(ids(&inbox), ["n-1000", "n-997"]);
        assert!(!inbox.confirm(&both, Some(1)));
        assert_eq!((inbox.unread(), inbox.header()), (1, InboxHeader::Unread));
    }

    #[test]
    fn opening_a_message_marks_it_once_and_a_refusal_keeps_the_dot() {
        let mut inbox = opened(2);
        let write = inbox.read("n-1000").unwrap();
        assert_eq!(inbox.read("n-1000"), None);
        assert_eq!(inbox.read("n-998"), None, "read already");
        assert_eq!(dots(&inbox).len(), 2);
        inbox.refuse(write);
        assert_eq!(inbox.header(), InboxHeader::Failed(InboxTrouble::Read));
        assert_eq!(dots(&inbox).len(), 2);

        // Opened again: the old failure is over, whatever this one brings.
        let write = inbox.read("n-1000").unwrap();
        assert_eq!(inbox.header(), InboxHeader::Unread);
        inbox.confirm(&write, Some(1));
        assert_eq!((dots(&inbox), inbox.unread()), (vec!["n-999"], 1));

        let marking = inbox.read_all().unwrap();
        assert_eq!(inbox.read("n-999"), None, "it is being marked");
        inbox.confirm(&marking, Some(0));
        assert!(inbox.read("n-3").is_some(), "a link can lead past the list");
    }

    #[test]
    fn a_failed_load_is_not_an_empty_inbox() {
        let mut inbox = Inbox::default();
        let look = inbox.look();
        assert_eq!(inbox.list(), InboxList::Loading);
        inbox.not_listed(look);
        assert_eq!(
            (inbox.list(), inbox.header()),
            (InboxList::Failed, InboxHeader::Quiet)
        );
        let look = inbox.look();
        assert_eq!(inbox.list(), InboxList::Loading);
        inbox.listed(look, NotificationListPage::default());
        assert_eq!(
            (inbox.list(), inbox.header()),
            (InboxList::Empty, InboxHeader::Quiet)
        );

        let mut inbox = opened(1);
        let look = inbox.look();
        inbox.not_listed(look);
        assert_eq!(inbox.list(), InboxList::Rows, "the known rows stay");
        assert_eq!(inbox.header(), InboxHeader::Failed(InboxTrouble::List));
    }

    #[test]
    fn a_write_without_an_answer_is_judged_by_the_list() {
        let mut inbox = opened(2);
        let write = inbox.read_all().unwrap();
        inbox.arrived(message(1_001, true));
        let look = inbox.look();
        inbox.listed(look, page(1_001, 3));
        assert!(!inbox.is_done(&write));
        let look = inbox.look();
        inbox.listed(look, page(1_001, 1));
        assert!(inbox.is_done(&write));

        let read = InboxWrite {
            act: InboxAct::Read(vec!["n-3".into()]),
            ..write.clone()
        };
        assert!(!inbox.is_done(&read), "nobody can tell from this list");
        let gone = InboxWrite {
            act: InboxAct::Dismiss(vec!["n-1000".into()]),
            ..write
        };
        assert!(!inbox.is_done(&gone));
    }

    #[test]
    fn a_failure_ends_when_another_device_has_done_it() {
        let mut inbox = opened(2);
        let write = inbox.read_all().unwrap();
        inbox.refuse(write);
        let look = inbox.look();
        inbox.listed(look, page(1_000, 2));
        assert_eq!(inbox.header(), InboxHeader::Failed(InboxTrouble::ReadAll));
        let look = inbox.look();
        inbox.listed(look, page(1_000, 0));
        assert_eq!((inbox.header(), inbox.retry()), (InboxHeader::Quiet, None));
    }

    #[test]
    fn a_number_that_does_not_fit_asks_for_the_list() {
        let mut inbox = opened(2);
        let write = inbox.read_all().unwrap();
        assert!(
            inbox.confirm(&write, Some(1)),
            "a share this client has not heard of"
        );
        assert_eq!(inbox.unread(), 0);
    }
}
