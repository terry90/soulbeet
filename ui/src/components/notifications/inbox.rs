use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;

use dioxus::fullstack::RequestError;
use dioxus::prelude::*;
use futures::future::{select, Either};
use shared::inbox::{Inbox, InboxAct, InboxWrite};
use shared::notifications::{NotificationListPage, UserNotificationDto};

use super::SharedSongsRequest;
use crate::sleep_ms;

/// How long a request may go without an answer.
const ANSWER_WAIT_MS: u32 = 15_000;
/// A list can be outrun by what arrives, so it is asked for again, but not without end.
const LOOKS: usize = 3;
const CARD_MS: u32 = 6_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InboxFailure {
    /// The server has not done it.
    Refused,
    /// The answer got lost, so it may have.
    Unclear,
}

impl From<&ServerFnError> for InboxFailure {
    fn from(error: &ServerFnError) -> Self {
        match error {
            ServerFnError::ServerError { code, .. }
            | ServerFnError::Request(RequestError::Status(_, code)) => Self::from_status(*code),
            _ => Self::Unclear,
        }
    }
}

impl InboxFailure {
    /// Someone between the app and the server gave up waiting for it.
    pub fn from_status(code: u16) -> Self {
        match code {
            408 | 502 | 504 => Self::Unclear,
            _ => Self::Refused,
        }
    }
}

pub type InboxAnswer<T> = Pin<Box<dyn Future<Output = Result<T, InboxFailure>>>>;

/// How a client asks its server.
#[derive(Clone, Copy, PartialEq)]
pub struct InboxRequests {
    pub list: Callback<(), InboxAnswer<NotificationListPage>>,
    /// Answers with the number of unread messages.
    pub write: Callback<InboxAct, InboxAnswer<u64>>,
}

/// What came in since the listener last looked.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct LiveShares {
    pub last: UserNotificationDto,
    pub count: u64,
    pub one_sender: bool,
}

/// The messages of the signed-in listener, their list and the window with the songs of one.
#[derive(Clone, Copy, PartialEq)]
pub struct ShareInbox {
    pub(super) inbox: Signal<Inbox>,
    pub(super) live: Signal<Option<LiveShares>>,
    pub is_open: Signal<bool>,
    /// The songs shown in the window.
    pub songs: Signal<Option<SharedSongsRequest>>,
    /// Has the focus back once the list or the window closes.
    pub bell: Signal<Option<Rc<MountedData>>>,
    look: Callback<()>,
    send: Callback<InboxWrite>,
    count_down: Callback<()>,
}

/// Belongs where the session lives: answers still come once the list or the window is closed.
pub fn use_share_inbox(requests: InboxRequests) -> ShareInbox {
    let inbox = use_signal(Inbox::default);
    let mut live = use_signal(|| None::<LiveShares>);
    let mut card = use_signal(|| 0u64);
    ShareInbox {
        inbox,
        live,
        is_open: use_signal(|| false),
        songs: use_signal(|| None),
        bell: use_signal(|| None),
        look: use_callback(move |()| {
            spawn(async move {
                look(inbox, requests).await;
            });
        }),
        send: use_callback(move |write| {
            spawn(send(inbox, requests, write));
        }),
        count_down: use_callback(move |()| {
            let number = *card.peek() + 1;
            card.set(number);
            spawn(async move {
                sleep_ms(CARD_MS).await;
                if *card.peek() == number {
                    live.set(None);
                }
            });
        }),
    }
}

async fn within<T>(answer: InboxAnswer<T>) -> Result<T, InboxFailure> {
    match select(answer, Box::pin(sleep_ms(ANSWER_WAIT_MS))).await {
        Either::Left((answer, _)) => answer,
        Either::Right(_) => Err(InboxFailure::Unclear),
    }
}

/// Whether the list came.
async fn look(mut inbox: Signal<Inbox>, requests: InboxRequests) -> bool {
    for _ in 0..LOOKS {
        let ticket = inbox.write().look();
        let Ok(page) = within(requests.list.call(())).await else {
            inbox.write().not_listed(ticket);
            return false;
        };
        if !inbox.write().listed(ticket, page) {
            break;
        }
    }
    true
}

async fn send(mut inbox: Signal<Inbox>, requests: InboxRequests, mut write: InboxWrite) {
    let was_done = |write: &InboxWrite| inbox.peek().is_done(write);
    let mut done = false;
    if write.unclear {
        // Without knowing what the server has, nothing is sent on top of it.
        if !look(inbox, requests).await {
            inbox.write().refuse(write);
            return;
        }
        done = was_done(&write);
    }
    let mut unread = None;
    if !done {
        match within(requests.write.call(write.act.clone())).await {
            Ok(left) => (done, unread) = (true, Some(left)),
            Err(InboxFailure::Refused) => write.unclear = false,
            Err(InboxFailure::Unclear) => {
                write.unclear = true;
                done = look(inbox, requests).await && was_done(&write);
            }
        }
    }
    if !done {
        inbox.write().refuse(write);
    } else if inbox.write().confirm(&write, unread) {
        look(inbox, requests).await;
    }
}

impl ShareInbox {
    /// Loads the list again: at the start, after a gap in the live connection, or when the server
    /// says that it changed. Never takes back what is known since.
    pub fn reload(self) {
        self.look.call(());
    }

    /// Another account or server, or none.
    pub fn reset(mut self) {
        self.inbox.write().reset();
        self.live.set(None);
        self.is_open.set(false);
        self.songs.set(None);
    }

    /// A message over the live connection.
    pub fn arrived(mut self, message: UserNotificationDto) {
        let is_new = self.inbox.write().arrived(message.clone());
        if !is_new || !message.is_unread() || *self.is_open.peek() {
            return;
        }
        let sender = |message: &UserNotificationDto| {
            message.share_payload().map(|share| share.sender_username)
        };
        let before = self.live.take();
        self.live.set(Some(match before {
            Some(before) => LiveShares {
                count: before.count + 1,
                one_sender: before.one_sender && sender(&before.last) == sender(&message),
                last: message,
            },
            None => LiveShares {
                last: message,
                count: 1,
                one_sender: true,
            },
        }));
        self.count_down.call(());
    }

    pub fn hide_card(mut self) {
        if self.live.peek().is_some() {
            self.live.set(None);
        }
    }

    pub fn unread(self) -> u64 {
        self.inbox.read().unread()
    }

    /// Opens the list or closes it. It is loaded again each time it opens.
    pub fn toggle(mut self) {
        let open = !*self.is_open.peek();
        self.is_open.set(open);
        if open {
            self.hide_card();
            self.reload();
        }
    }

    pub fn close(mut self) {
        if *self.is_open.peek() {
            self.is_open.set(false);
        }
    }

    /// Shows the songs of a share. What plays goes on.
    pub fn open_songs(mut self, request: SharedSongsRequest) {
        self.hide_card();
        let bell = self.bell.peek().clone().filter(|_| *self.is_open.peek());
        self.close();
        let Some(bell) = bell else {
            // The page of a link goes away at once, and a task of its own would go with it.
            self.songs.set(Some(request));
            return;
        };
        spawn(async move {
            // The window gives the focus back to where it was, and the row is hidden by then.
            let _ = bell.set_focus(true).await;
            self.songs.set(Some(request));
        });
    }

    /// Marks the message of these songs read. `false` while no message of theirs is known: a link
    /// can be there before the list.
    pub(super) fn opened(self, request: &SharedSongsRequest, batch_id: &str) -> bool {
        let known = request.notification_id.clone().or_else(|| {
            let inbox = self.inbox.read();
            inbox
                .message_of_batch(batch_id)
                .map(|message| message.id.clone())
        });
        if let Some(id) = &known {
            self.mark_read(id);
        }
        known.is_some()
    }

    pub fn mark_all_read(mut self) {
        let write = self.inbox.write().read_all();
        self.start(write);
    }

    fn mark_read(mut self, id: &str) {
        let write = self.inbox.write().read(id);
        self.start(write);
    }

    pub fn dismiss(mut self, id: &str) {
        let write = self.inbox.write().dismiss(id);
        self.start(write);
    }

    /// Whatever the header says failed.
    pub fn retry(mut self) {
        let write = self.inbox.write().retry();
        if write.is_none() {
            self.reload();
        }
        self.start(write);
    }

    fn start(self, write: Option<InboxWrite>) {
        if let Some(write) = write {
            self.send.call(write);
        }
    }
}
