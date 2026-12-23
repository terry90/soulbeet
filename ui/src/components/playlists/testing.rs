//! A server for review tests: it answers when and how the test says.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use dioxus::core::ElementId;
use dioxus::prelude::*;
use futures::channel::oneshot;
use shared::playlist_import::*;

use super::import_calls::{ImportAnswer, ImportCalls, ImportEnd, ImportFailure, ImportService};
use super::import_review::{use_playlist_review, PlaylistReview};
use super::kept_import::{use_kept_imports, KeptImportNotice, KeptImports};
use super::review_view::{ReviewBody, ReviewFoot, ReviewSource};
use super::PlaylistImportModal;
use crate::components::simple::{click_and_find, settle, settle_and_find};
use crate::use_notices;

type Commit = Result<CommitPlaylistImportResponse, ImportFailure>;

#[derive(Default)]
pub(super) struct Server {
    pub previews: RefCell<VecDeque<Result<PlaylistImportPreview, ImportFailure>>>,
    pub commits: RefCell<Vec<CommitPlaylistImportRequest>>,
    /// One for every commit still waiting for its answer.
    waiting: RefCell<VecDeque<oneshot::Sender<Commit>>>,
    pub retries: RefCell<Vec<RetryPlaylistImportRequest>>,
    pub outcomes: RefCell<VecDeque<Result<Vec<ImportOutcome>, ImportFailure>>>,
    /// The next retry answers when this does.
    pub held_retry: RefCell<Option<oneshot::Receiver<()>>>,
    pub no_folder: RefCell<bool>,
    /// The names of the playlists the listener has.
    pub playlists: RefCell<Vec<String>>,
    pub offline: RefCell<bool>,
    /// The names of the playlists the review showed.
    pub opened: RefCell<Vec<String>>,
    pub ends: RefCell<Vec<ImportEnd>>,
}

struct Calls(Rc<Server>, KeptImports);

impl ImportCalls for Calls {
    fn preview(&self, _: String) -> ImportAnswer<PlaylistImportPreview> {
        let answer = self.0.previews.borrow_mut().pop_front();
        Box::pin(async move { answer.unwrap_or(Err(ImportFailure::Other)) })
    }

    fn commit(
        &self,
        request: CommitPlaylistImportRequest,
    ) -> ImportAnswer<CommitPlaylistImportResponse> {
        self.0.commits.borrow_mut().push(request);
        let (tell, told) = oneshot::channel();
        self.0.waiting.borrow_mut().push_back(tell);
        Box::pin(async move { told.await.unwrap_or(Err(ImportFailure::NoAnswer)) })
    }

    fn retry(&self, request: RetryPlaylistImportRequest) -> ImportAnswer<Vec<ImportOutcome>> {
        self.0.retries.borrow_mut().push(request);
        let answer = self.0.outcomes.borrow_mut().pop_front();
        let held = self.0.held_retry.borrow_mut().take();
        Box::pin(async move {
            if let Some(held) = held {
                _ = held.await;
            }
            answer.unwrap_or(Err(ImportFailure::Other))
        })
    }

    fn has_folder(&self) -> ImportAnswer<bool> {
        let has_folder = !*self.0.no_folder.borrow();
        Box::pin(async move { Ok(has_folder) })
    }

    fn has_playlist(&self, name: &str) -> bool {
        self.0.playlists.borrow().iter().any(|list| list == name)
    }

    fn library_notice(&self) -> Option<String> {
        None
    }

    fn offline(&self) -> bool {
        *self.0.offline.borrow()
    }

    fn ended(&self, end: ImportEnd) {
        self.1.ended(&end);
        self.0.ends.borrow_mut().push(end);
    }

    fn kept(&self) -> KeptImports {
        self.1
    }

    fn open_playlist(&self, name: String) {
        self.0.opened.borrow_mut().push(name);
    }
}

impl Server {
    pub fn service(self: Rc<Self>, kept: KeptImports) -> ImportService {
        ImportService::new(Calls(self, kept))
    }

    /// Answers the import that waits longest.
    pub fn answer(&self, answer: Commit) {
        let waiting = self.waiting.borrow_mut().pop_front();
        _ = waiting.expect("an import is waiting").send(answer);
    }
}

pub(super) fn song(
    index: usize,
    title: &str,
    match_status: ImportMatchStatus,
) -> ImportPreviewTrack {
    ImportPreviewTrack {
        index,
        artist: "Hollow Pines".into(),
        title: title.into(),
        album: None,
        duration_s: Some(200 + index as u32),
        recording_mbid: Some(format!("mbid-{index}")),
        match_status,
        matched_song_id: None,
        matched_label: (match_status == ImportMatchStatus::Fuzzy)
            .then(|| format!("Hollow Pines - {title} (Live)")),
        lookup_failed: false,
    }
}

pub(super) fn playlist(tracks: Vec<ImportPreviewTrack>) -> PlaylistImportPreview {
    PlaylistImportPreview {
        platform: PlaylistPlatform::Spotify,
        source_url: "https://open.spotify.com/playlist/1".into(),
        title: "Night Walk".into(),
        description: None,
        truncated_note: None,
        library_checked: true,
        tracks,
    }
}

/// Nine songs: two owned, one possible match, six to download.
pub(super) fn night_walk() -> PlaylistImportPreview {
    use ImportMatchStatus::{Fuzzy, InLibrary, Missing};
    let titles = [
        "Moth Lantern",
        "Wisteria",
        "Quiet Antenna",
        "Paper Lanterns",
        "Kiln Weather",
        "Solstice Echoes",
        "Low Water",
        "Brass Orchard",
        "Cold Frame",
    ];
    let state = |index| match index {
        0 | 1 => InLibrary,
        2 => Fuzzy,
        _ => Missing,
    };
    let songs = titles.iter().enumerate();
    playlist(songs.map(|(i, title)| song(i, title, state(i))).collect())
}

/// The answer to an import of eight songs: two owned, four queued, one running, one refused.
pub(super) fn one_refused(can_retry: bool) -> CommitPlaylistImportResponse {
    use ImportOutcomeStatus::*;
    let statuses = [
        InLibrary,
        InLibrary,
        Queued,
        Queued,
        Refused,
        Queued,
        Queued,
        AlreadyRunning,
    ];
    CommitPlaylistImportResponse {
        batch_id: Some("batch".into()),
        playlist_id: "playlist".into(),
        playlist_name: "Night Walk".into(),
        already_in_library: 2,
        queued_for_download: 4,
        already_running: 1,
        refused: 1,
        outcomes: (statuses.into_iter().enumerate())
            .map(|(position, status)| ImportOutcome {
                position,
                status,
                reason: (status == Refused).then_some(ImportRefusal::DownloadLimit),
                can_retry: can_retry && status == Refused,
            })
            .collect(),
    }
}

type Shown = Rc<RefCell<Option<PlaylistReview>>>;

/// A page that shows one review or the import window, and the server behind it.
pub(super) struct Page {
    pub dom: VirtualDom,
    pub server: Rc<Server>,
    shown: Shown,
}

#[derive(Clone)]
struct PageProps(ImportService, Shown, Signal<Open>);

#[derive(Clone, Copy, PartialEq)]
enum Open {
    Review,
    Window,
    Nothing,
}

#[component]
fn Review() -> Element {
    let PageProps(service, shown, _) = use_context::<PageProps>();
    let review = use_playlist_review(service);
    use_hook(|| *shown.borrow_mut() = Some(review));
    rsx! {
        ReviewSource { review, on_back: |_| {} }
        ReviewBody { review }
        ReviewFoot { review, on_done: |_| {}, on_view_activity: |_| {} }
    }
}

impl Page {
    pub fn new(server: Server) -> Self {
        let (server, shown) = (Rc::new(server), Shown::default());
        let mut dom = VirtualDom::new_with_props(
            |(server, shown): (Rc<Server>, Shown)| {
                let open = use_signal(|| Open::Review);
                let kept = use_kept_imports();
                let service = use_hook(|| server.service(kept));
                let notices = use_notices();
                use_context_provider(|| PageProps(service.clone(), shown, open));
                rsx! {
                    KeptImportNotice { service: service.clone(), notices, on_view_activity: |_| {} }
                    match open() {
                        Open::Review => rsx! { Review {} },
                        Open::Window => rsx! { PlaylistImportModal { service, on_close: |_| {} } },
                        Open::Nothing => rsx! {},
                    }
                }
            },
            (server.clone(), shown.clone()),
        );
        dom.rebuild_in_place();
        settle(&mut dom);
        Self { dom, server, shown }
    }

    pub fn with(server: Server, preview: PlaylistImportPreview) -> Self {
        let mut page = Self::new(server);
        page.act(|review| review.show(preview));
        page
    }

    /// Does `act` as the page would and runs what that starts.
    pub fn act<T>(&mut self, act: impl FnOnce(PlaylistReview) -> T) -> T {
        let review = self.shown.borrow().expect("the review is open");
        let done = self.dom.in_scope(ScopeId::ROOT, || act(review));
        settle(&mut self.dom);
        done
    }

    fn open(&mut self, what: Open) -> Vec<ElementId> {
        self.dom.in_scope(ScopeId::APP, || {
            let PageProps(.., mut open) = consume_context::<PageProps>();
            open.set(what);
        });
        self.settled()
    }

    pub fn close(&mut self) {
        self.open(Open::Nothing);
    }

    /// Opens Import Playlist and returns what can be clicked in it.
    pub fn open_window(&mut self) -> Vec<ElementId> {
        self.open(Open::Window)
    }

    pub fn kept(&self) -> KeptImports {
        (self.dom).in_scope(ScopeId::APP, || consume_context::<PageProps>().0.kept())
    }

    pub fn sign_out(&mut self) {
        let kept = self.kept();
        self.dom.in_scope(ScopeId::APP, || kept.clear());
        settle(&mut self.dom);
    }

    /// Returns what can be clicked in what the answer brought.
    pub fn answer(&mut self, answer: Commit) -> Vec<ElementId> {
        self.server.answer(answer);
        self.settled()
    }

    /// Lets everything that can go on do so and returns what can be clicked in what that brought.
    pub fn settled(&mut self) -> Vec<ElementId> {
        settle_and_find(&mut self.dom, "click")
    }

    /// Clicks `target` and returns what can be clicked in what that brought.
    pub fn click(&mut self, target: ElementId) -> Vec<ElementId> {
        click_and_find(&mut self.dom, target, "click")
    }

    pub fn html(&self) -> String {
        dioxus_ssr::render(&self.dom)
    }

    /// The text a listener sees and hears, without what only holds a place.
    pub fn text(&self) -> String {
        let html = self.html();
        let mut text = String::new();
        let mut rest = html.as_str();
        while let Some(at) = rest.find('<') {
            text.push_str(&rest[..at]);
            let end = rest[at..].find('>').map_or(rest.len(), |end| at + end + 1);
            let hidden = rest[at..end].contains("aria-hidden=\"true\"")
                || rest[at..end].contains("aria-hidden=true");
            rest = &rest[end..];
            if hidden {
                rest = rest.find("</").map_or("", |close| &rest[close..]);
            }
            text.push(' ');
        }
        text.push_str(rest);
        let words: Vec<&str> = text.split_whitespace().collect();
        words.join(" ")
    }
}
