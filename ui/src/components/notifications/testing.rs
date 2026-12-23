//! A list of shared music whose server the test plays.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;

use dioxus::core::{ElementId, Mutation};
use dioxus::prelude::*;
use futures::channel::oneshot::{channel, Sender};
use shared::inbox::InboxAct;
use shared::notifications::{
    NotificationKind, NotificationListPage, ShareBatchDetailDto, ShareBatchTrackDto,
    ShareBatchTrackStatus, ShareNotificationPayload, UserNotificationDto,
};

use super::{
    use_share_inbox, InboxAnswer, InboxFailure, InboxRequests, LiveShareCard, NotificationsDrawer,
    ShareInbox, SharedSongs, SharedSongsAnswer, SharedSongsRequest, SharedSongsRequests,
    SharedTracks,
};
use crate::{
    settle_and_find, use_player, CoverArtMode, LocalPlayerProvider, OfflineShown, PlayerContext,
};

type Answer<T> = Sender<Result<T, InboxFailure>>;

thread_local! {
    static INBOX: Cell<Option<ShareInbox>> = const { Cell::new(None) };
    static PLAYER: Cell<Option<PlayerContext>> = const { Cell::new(None) };
    static OFFLINE: Cell<Option<Signal<OfflineShown>>> = const { Cell::new(None) };
    static WENT_ONLINE: Cell<u32> = const { Cell::new(0) };
    static SONGS: RefCell<VecDeque<Sender<ShareBatchDetailDto>>> = const { RefCell::new(VecDeque::new()) };
    static LISTS: RefCell<VecDeque<Answer<NotificationListPage>>> = const { RefCell::new(VecDeque::new()) };
    static WRITES: RefCell<VecDeque<(InboxAct, Answer<u64>)>> = const { RefCell::new(VecDeque::new()) };
}

pub fn share(sender: &str, title: &str, artist: &str) -> ShareNotificationPayload {
    ShareNotificationPayload {
        batch_id: format!("batch of {title}"),
        sender_user_id: "u-1".into(),
        sender_username: sender.into(),
        is_album: true,
        track_count: 9,
        already_owned_count: 0,
        lead_title: title.into(),
        lead_artist: artist.into(),
        lead_album: title.into(),
        lead_song_id: None,
        cover_art_id: None,
    }
}

pub fn message(id: &str, share: &ShareNotificationPayload) -> UserNotificationDto {
    UserNotificationDto {
        id: id.into(),
        kind: NotificationKind::ShareReceived,
        title: String::new(),
        body: String::new(),
        payload: serde_json::to_value(share).unwrap(),
        created_at: (chrono::Utc::now() - chrono::Duration::minutes(13)).to_rfc3339(),
        read_at: None,
    }
}

/// Songs that are ready to play, with one cover for all of them.
pub fn songs(titles: &[&str]) -> ShareBatchDetailDto {
    let song = |title: &&str| ShareBatchTrackDto {
        share_id: format!("share of {title}"),
        song_id: Some(format!("song of {title}")),
        title: title.to_string(),
        artist: "Tin Weather".into(),
        album: "Low Tide".into(),
        duration_s: Some(181),
        album_id: None,
        cover_art_id: None,
        status: ShareBatchTrackStatus::Ready,
    };
    ShareBatchDetailDto {
        batch_id: "batch".into(),
        sender_username: "Sam".into(),
        recipient_usernames: Vec::new(),
        is_recipient: true,
        created_at: chrono::Utc::now().to_rfc3339(),
        is_album: false,
        album_name: None,
        album_id: None,
        cover_art_id: Some("cover".into()),
        already_owned_count: 0,
        indexing_count: 0,
        tracks: titles.iter().map(song).collect(),
    }
}

/// Unread shares of these names, the newest first.
pub fn page(titles: &[&str]) -> NotificationListPage {
    let items: Vec<_> = (titles.iter())
        .map(|title| message(title, &share("Mina", title, "Hollow Pines")))
        .collect();
    NotificationListPage {
        unread_count: items.len() as u64,
        newest_id: items.first().map(|item| item.id.clone()),
        next_cursor: None,
        items,
    }
}

fn answered<T: 'static>(
    answer: futures::channel::oneshot::Receiver<Result<T, InboxFailure>>,
) -> InboxAnswer<T> {
    Box::pin(async move { answer.await.unwrap_or(Err(InboxFailure::Unclear)) })
}

#[component]
fn Page() -> Element {
    let list = use_callback(|()| {
        let (sender, answer) = channel();
        LISTS.with_borrow_mut(|lists| lists.push_back(sender));
        answered(answer)
    });
    let write = use_callback(|act| {
        let (sender, answer) = channel();
        WRITES.with_borrow_mut(|writes| writes.push_back((act, sender)));
        answered(answer)
    });
    let inbox = use_share_inbox(InboxRequests { list, write });
    INBOX.set(Some(inbox));
    let load = use_callback(|_: SharedSongsRequest| -> SharedSongsAnswer {
        let (sender, answer) = channel();
        SONGS.with_borrow_mut(|songs| songs.push_back(sender));
        Box::pin(async move { Ok(answer.await.unwrap()) })
    });
    let tracks = use_callback(|wanted: SharedTracks| {
        Box::pin(std::future::ready(wanted.plain(CoverArtMode::Desktop))) as _
    });
    let songs = (inbox.songs)();
    let offline = use_signal(OfflineShown::default);
    OFFLINE.set(Some(offline));
    let went_online = |()| WENT_ONLINE.set(WENT_ONLINE.get() + 1);
    rsx! {
        LocalPlayerProvider {
            Player {}
            NotificationsDrawer { inbox, offline: offline(), on_go_online: went_online }
            LiveShareCard { inbox }
            if let Some(request) = songs {
                SharedSongs {
                    key: "{request:?}",
                    inbox,
                    request,
                    requests: SharedSongsRequests { load, tracks },
                    on_open_album: |_| {},
                }
            }
        }
    }
}

#[component]
fn Player() -> Element {
    PLAYER.set(Some(use_player()));
    rsx! {}
}

pub struct Shown {
    pub dom: VirtualDom,
    pub inbox: ShareInbox,
    pub player: PlayerContext,
    /// Mark all read, Marking and Retry are one button.
    pub status: ElementId,
    /// What tells which words of the status have room: three ways for each trouble, then Mark all
    /// read.
    pub sizes: Vec<ElementId>,
}

impl Shown {
    /// Open, with its first list still on its way.
    pub fn loading() -> Self {
        LISTS.take();
        WRITES.take();
        SONGS.take();
        WENT_ONLINE.set(0);
        let mut dom = VirtualDom::new(Page);
        let built = dom.rebuild_to_vec().edits;
        let listen_for = |event: &str| -> Vec<ElementId> {
            let ids = built.iter().filter_map(|edit| match edit {
                Mutation::NewEventListener { name, id } if name == event => Some(*id),
                _ => None,
            });
            ids.collect()
        };
        // The page behind and the cross are not asked where the focus is.
        let watched = listen_for("blur");
        let status = listen_for("click")
            .into_iter()
            .find(|id| watched.contains(id));
        let mut shown = Self {
            inbox: INBOX.get().unwrap(),
            player: PLAYER.get().unwrap(),
            status: status.unwrap(),
            sizes: listen_for("resize"),
            dom,
        };
        shown.act(ShareInbox::toggle);
        shown
    }

    /// Open with these unread shares.
    pub fn with(titles: &[&str]) -> Self {
        let mut shown = Self::loading();
        shown.list(Ok(page(titles)));
        shown
    }

    /// Offline only as the page shows it, and what can be pressed since.
    pub fn offline(&mut self, shown: OfflineShown) -> Vec<ElementId> {
        self.act(|_| OFFLINE.get().unwrap().set(shown))
    }

    /// How often the listener asked to go online.
    pub fn went_online() -> u32 {
        WENT_ONLINE.get()
    }

    pub fn act(&mut self, act: impl FnOnce(ShareInbox)) -> Vec<ElementId> {
        let inbox = self.inbox;
        self.dom.in_scope(ScopeId::ROOT, || act(inbox));
        settle_and_find(&mut self.dom, "click")
    }

    /// Answers the oldest request for the list, and returns what can be pressed since.
    pub fn list(&mut self, answer: Result<NotificationListPage, InboxFailure>) -> Vec<ElementId> {
        let sender = LISTS
            .with_borrow_mut(VecDeque::pop_front)
            .expect("asked for the list");
        let _ = sender.send(answer);
        settle_and_find(&mut self.dom, "click")
    }

    /// Answers the oldest write and tells what it asked for.
    pub fn write(&mut self, answer: Result<u64, InboxFailure>) -> InboxAct {
        let (act, sender) = WRITES
            .with_borrow_mut(VecDeque::pop_front)
            .expect("a write");
        let _ = sender.send(answer);
        crate::settle(&mut self.dom);
        act
    }

    /// Answers the oldest request for songs, and returns what can be pressed since.
    pub fn songs(&mut self, detail: ShareBatchDetailDto) -> Vec<ElementId> {
        let sender = SONGS
            .with_borrow_mut(VecDeque::pop_front)
            .expect("asked for songs");
        let _ = sender.send(detail);
        settle_and_find(&mut self.dom, "click")
    }

    /// How many lists and writes wait for their answer.
    pub fn waiting(&self) -> (usize, usize) {
        (
            LISTS.with_borrow(VecDeque::len),
            WRITES.with_borrow(VecDeque::len),
        )
    }

    pub fn html(&self) -> String {
        dioxus_ssr::render(&self.dom)
    }

    pub fn dots(&self) -> usize {
        self.html().matches("unread-dot").count()
    }

    pub fn has(&self, text: &str) -> bool {
        self.html().contains(text)
    }
}
