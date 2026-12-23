//! Drives the whole page against a server that answers when a test tells it to.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::task::{Poll, Waker};

use dioxus::core::{
    AttributeValue, DynamicNode, ElementId, TemplateAttribute, TemplateNode, VNode,
};
use dioxus::prelude::*;
use shared::download::{ArchivalUpgradeOutcome, TriggerArchivalUpgradeRequest};
use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};
use shared::library_care::*;
use shared::system::{ReadinessSeverity, SystemReadiness};

use super::server::{CareAnswer, CareApi, CareServer};
use super::{studio::LibraryCarePage, TrackRetagDialog};

pub(super) fn run(job_id: &str, state: BackfillJobState) -> BackfillJobStatus {
    BackfillJobStatus {
        job_id: job_id.into(),
        state,
        total: 10,
        processed: 0,
        artwork_written: 0,
        lyrics_written: 0,
        skipped: 0,
        not_found: 0,
        errors: 0,
        current_label: None,
        scan_status: None,
        error_message: None,
        recent_entries: Vec::new(),
        artwork: true,
        lyrics: true,
        replacing: false,
        stopping: false,
        artwork_not_found: 0,
        lyrics_not_found: 0,
        waiting: 0,
        kept_changed: 0,
        kept_better: 0,
        missed: Vec::new(),
    }
}

struct Slot<T> {
    answer: Option<Result<T, ServerFnError>>,
    waker: Option<Waker>,
}

/// The requests of one kind that wait for an answer.
struct Line<T>(RefCell<VecDeque<Rc<RefCell<Slot<T>>>>>);

impl<T> Default for Line<T> {
    fn default() -> Self {
        Self(RefCell::default())
    }
}

impl<T: 'static> Line<T> {
    fn ask(&self) -> CareAnswer<T> {
        let slot = Rc::new(RefCell::new(Slot {
            answer: None,
            waker: None,
        }));
        self.0.borrow_mut().push_back(slot.clone());
        Box::pin(std::future::poll_fn(move |cx| {
            let mut slot = slot.borrow_mut();
            match slot.answer.take() {
                Some(answer) => Poll::Ready(answer),
                None => {
                    slot.waker = Some(cx.waker().clone());
                    Poll::Pending
                }
            }
        }))
    }

    fn give(&self, answer: Result<T, ServerFnError>) {
        let slot = self.0.borrow_mut().pop_front().expect("a request waits");
        let mut slot = slot.borrow_mut();
        slot.answer = Some(answer);
        if let Some(waker) = slot.waker.take() {
            waker.wake();
        }
    }

    fn waiting(&self) -> usize {
        self.0.borrow().len()
    }
}

#[derive(Default)]
struct Fake {
    audits: Line<LibraryAuditReport>,
    folders: RefCell<Vec<Option<String>>>,
    runs: Line<Option<BackfillJobStatus>>,
    adds: Line<BackfillJobStatus>,
    added: RefCell<Vec<BackfillRequest>>,
    stops: Line<Option<BackfillJobStatus>>,
    stopped: Cell<usize>,
    reviews: Line<ReplacementReview>,
    reviewed: RefCell<Vec<ReplacementReviewRequest>>,
    replaces: Line<BackfillJobStatus>,
    replaced: RefCell<Vec<ReplacementConfirmation>>,
    duplicates: Line<DuplicatesReport>,
    delete_reviews: Cell<usize>,
    deletions: Cell<usize>,
    songs: Line<LowBitrateReport>,
    upgrades: Cell<usize>,
    outcomes: Line<ArchivalUpgradeOutcome>,
    inspects: Line<TrackInspectView>,
    retags: Cell<usize>,
}

struct FakeServer(Rc<Fake>);

fn never<T: 'static>() -> CareAnswer<T> {
    Box::pin(std::future::pending())
}

impl CareServer for FakeServer {
    fn audit(&self, folder_id: Option<String>, _: usize) -> CareAnswer<LibraryAuditReport> {
        self.0.folders.borrow_mut().push(folder_id);
        self.0.audits.ask()
    }
    fn duplicates(&self, _: Option<String>) -> CareAnswer<DuplicatesReport> {
        self.0.duplicates.ask()
    }
    fn review_duplicates(&self, _: Vec<DuplicateSelection>) -> CareAnswer<BatchDeletePreview> {
        self.0.delete_reviews.set(self.0.delete_reviews.get() + 1);
        never()
    }
    fn delete_duplicates(&self, _: BatchDeleteConfirmation) -> CareAnswer<BatchDeleteResult> {
        self.0.deletions.set(self.0.deletions.get() + 1);
        never()
    }
    fn low_quality(&self, _: LowBitrateQuery) -> CareAnswer<LowBitrateReport> {
        self.0.songs.ask()
    }
    fn upgrade(&self, _: TriggerArchivalUpgradeRequest) -> CareAnswer<ArchivalUpgradeOutcome> {
        self.0.upgrades.set(self.0.upgrades.get() + 1);
        self.0.outcomes.ask()
    }
    fn run(&self) -> CareAnswer<Option<BackfillJobStatus>> {
        self.0.runs.ask()
    }
    fn add_missing(&self, req: BackfillRequest) -> CareAnswer<BackfillJobStatus> {
        self.0.added.borrow_mut().push(req);
        self.0.adds.ask()
    }
    fn stop(&self) -> CareAnswer<Option<BackfillJobStatus>> {
        self.0.stopped.set(self.0.stopped.get() + 1);
        self.0.stops.ask()
    }
    fn review_files(&self, req: ReplacementReviewRequest) -> CareAnswer<ReplacementReview> {
        self.0.reviewed.borrow_mut().push(req);
        self.0.reviews.ask()
    }
    fn replace_files(&self, review: ReplacementConfirmation) -> CareAnswer<BackfillJobStatus> {
        self.0.replaced.borrow_mut().push(review);
        self.0.replaces.ask()
    }
    fn inspect(&self, _: String) -> CareAnswer<TrackInspectView> {
        self.0.inspects.ask()
    }
    fn retag(&self, _: TrackRetagRequest) -> CareAnswer<TrackRetagResponse> {
        self.0.retags.set(self.0.retags.get() + 1);
        never()
    }
    fn readiness(&self) -> CareAnswer<SystemReadiness> {
        Box::pin(std::future::ready(Ok(SystemReadiness {
            overall: ReadinessSeverity::Attention,
            ..SystemReadiness::default()
        })))
    }
    fn cover_url(&self, song_id: &str) -> Option<String> {
        Some(format!("/cover/{song_id}"))
    }
    fn picture_url(&self, review_id: &str, file_id: &str) -> Option<String> {
        Some(format!("/reviewed/{review_id}/{file_id}"))
    }
}

/// A button or box that listens: what it is called, and whether the browser would let it act.
struct Handle {
    names: Vec<String>,
    id: ElementId,
    disabled: bool,
}

/// Collects the buttons and boxes of `node` that listen for `event`, and returns its text.
fn gather(
    dom: &VirtualDom,
    at: &VNode,
    node: &TemplateNode,
    event: &str,
    out: &mut Vec<Handle>,
) -> String {
    match node {
        TemplateNode::Text { text } => text.to_string(),
        TemplateNode::Dynamic { id } => match &at.dynamic_nodes[*id] {
            DynamicNode::Text(text) => text.value.clone(),
            DynamicNode::Fragment(nodes) => nodes
                .iter()
                .map(|node| gather_all(dom, node, event, out))
                .collect(),
            DynamicNode::Component(part) => part
                .mounted_scope(*id, at, dom)
                .map(|scope| gather_all(dom, scope.root_node(), event, out))
                .unwrap_or_default(),
            DynamicNode::Placeholder(_) => String::new(),
        },
        TemplateNode::Element {
            tag,
            attrs,
            children,
            ..
        } => {
            let mut names = Vec::new();
            let (mut listens, mut disabled, mut unheard) = (None, false, false);
            for attr in attrs.iter() {
                match attr {
                    TemplateAttribute::Static { name, value, .. } => {
                        if matches!(*name, "id" | "aria-label") {
                            names.push(value.to_string());
                        }
                    }
                    TemplateAttribute::Dynamic { id } => {
                        for attr in at.dynamic_attrs[*id].iter() {
                            match (&attr.value, attr.name) {
                                (AttributeValue::Listener(_), name) if name == event => {
                                    listens = at.mounted_dynamic_attribute(*id, dom);
                                }
                                (AttributeValue::Text(text), "id" | "aria-label") => {
                                    names.push(text.clone());
                                }
                                (AttributeValue::Bool(on), "disabled") => disabled = *on,
                                // Words that only keep their room.
                                (AttributeValue::Text(on), "aria-hidden") => unheard = on == "true",
                                _ => {}
                            }
                        }
                    }
                }
            }
            let text: String = children
                .iter()
                .map(|child| gather(dom, at, child, event, out))
                .collect();
            if let Some(id) = listens.filter(|_| matches!(*tag, "button" | "input")) {
                names.push(text.clone());
                out.push(Handle {
                    names,
                    id,
                    disabled,
                });
            }
            if unheard {
                String::new()
            } else {
                text
            }
        }
    }
}

fn gather_all(dom: &VirtualDom, node: &VNode, event: &str, out: &mut Vec<Handle>) -> String {
    (node.template.roots.iter())
        .map(|root| gather(dom, node, root, event, out))
        .collect()
}

/// Where the page reads what the client heard of the run.
type Live = Rc<Cell<Option<Signal<Option<BackfillJobStatus>>>>>;

struct Page {
    dom: VirtualDom,
    server: Rc<Fake>,
    live: Live,
    /// Sleeps run on real time.
    _time: tokio::runtime::Runtime,
}

impl Page {
    /// The page as it opens: nothing was answered yet.
    fn open() -> Self {
        let time = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_time()
            .build()
            .unwrap();
        let server = Rc::new(Fake::default());
        let live = Rc::new(Cell::new(None));
        let dom = VirtualDom::new_with_props(
            |(server, live): (Rc<Fake>, Live)| {
                let heard = use_signal(|| None);
                use_hook(|| live.set(Some(heard)));
                let server = use_hook(|| CareApi::new(FakeServer(server)));
                let mut fixing = use_signal(|| None);
                rsx! {
                    LibraryCarePage {
                        server: server.clone(),
                        live_backfill: heard(),
                        on_open_retag: move |song_id| fixing.set(Some(song_id)),
                        on_navigate_route: |_| {},
                    }
                    if let Some(song_id) = fixing() {
                        TrackRetagDialog { server, song_id, on_close: move |_| fixing.set(None) }
                    }
                }
            },
            (server.clone(), live.clone()),
        );
        let mut page = Self {
            dom,
            server,
            live,
            _time: time,
        };
        let _in = page._time.handle().clone();
        let _in = _in.enter();
        page.dom.rebuild_in_place();
        crate::settle_and_find(&mut page.dom, "click");
        page
    }

    /// The page once it knows that the listener has no run and what is missing.
    fn ready(covers: usize, lyrics: usize) -> Self {
        let mut page = Self::open();
        page.told(|server| server.runs.give(Ok(None)));
        page.told(|server| server.audits.give(Ok(report(covers, lyrics))));
        page
    }

    fn settle(&mut self) {
        let time = self._time.handle().clone();
        let _in = time.enter();
        crate::settle_and_find(&mut self.dom, "click");
    }

    /// The server answers something.
    fn told(&mut self, answer: impl FnOnce(&Fake)) {
        answer(&self.server);
        self.settle();
    }

    /// The client hears of the run.
    fn live(&mut self, status: BackfillJobStatus) {
        let mut live = self.live.get().unwrap();
        self.dom.in_scope(ScopeId::ROOT, || live.set(Some(status)));
        self.settle();
    }

    fn handles(&self, event: &str) -> Vec<Handle> {
        let mut out = Vec::new();
        gather_all(
            &self.dom,
            self.dom.base_scope().root_node(),
            event,
            &mut out,
        );
        out
    }

    fn can(&self, name: &str) -> bool {
        (self.handles("onclick").iter())
            .any(|h| h.names.iter().any(|n| n.contains(name)) && !h.disabled)
    }

    fn target(&self, event: &str, name: &str) -> ElementId {
        let handles = self.handles(event);
        // The one that says the least besides it.
        let found = (handles.iter())
            .filter(|h| h.names.iter().any(|n| n.contains(name)))
            .min_by_key(|h| h.names.iter().map(String::len).sum::<usize>())
            .unwrap_or_else(|| {
                panic!(
                    "{name} in {:?}",
                    handles.iter().map(|h| &h.names).collect::<Vec<_>>()
                )
            });
        assert!(!found.disabled, "{name} is disabled");
        found.id
    }

    fn press(&mut self, name: &str) {
        let target = self.target("onclick", name);
        let time = self._time.handle().clone();
        let _in = time.enter();
        crate::click(&mut self.dom, target);
    }

    fn tick(&mut self, id: &str) {
        let target = self.target("onchange", id);
        let time = self._time.handle().clone();
        let _in = time.enter();
        crate::change(&mut self.dom, target);
    }

    fn html(&self) -> String {
        dioxus_ssr::render(&self.dom)
    }

    /// The page without the words that only keep their room.
    fn says(&self, words: &str) -> bool {
        let html = self.html();
        html.match_indices(words).any(|(at, _)| {
            let tag = &html[html[..at].rfind('<').unwrap()..at];
            !tag.contains("invisible")
        })
    }

    fn wait(&mut self, ms: u64) {
        std::thread::sleep(std::time::Duration::from_millis(ms));
        self.settle();
    }
}

fn report(covers: usize, lyrics: usize) -> LibraryAuditReport {
    LibraryAuditReport {
        summary: LibraryAuditSummary {
            missing_cover_art: covers,
            missing_lyrics: lyrics,
            ..LibraryAuditSummary::default()
        },
        folders_audited: Vec::new(),
        untracked_on_disk: Vec::new(),
        missing_in_navidrome: Vec::new(),
        split_albums: Vec::new(),
        missing_mbids: Vec::new(),
        missing_cover_art: Vec::new(),
        missing_lyrics: Vec::new(),
        audited_at: String::new(),
        sample_limit: 50,
        truncated: false,
    }
}

fn folder(id: &str) -> AuditedFolderSummary {
    AuditedFolderSummary {
        folder_id: id.into(),
        name: id.to_uppercase(),
        exists: true,
        path: None,
    }
}

fn file(id: &str, asset: CareAsset) -> ReplacementFile {
    ReplacementFile {
        file_id: id.into(),
        asset,
        song_id: format!("song-{id}"),
        title: format!("Title {id}"),
        artist: "Hollow Pines".into(),
        album: "Night Garden".into(),
        file_name: "cover.jpg".into(),
        place: None,
    }
}

fn review(id: &str, files: Vec<ReplacementFile>) -> ReplacementReview {
    ReplacementReview {
        review_id: (!files.is_empty()).then(|| id.into()),
        expires_in_secs: 600,
        total: files.len(),
        offset: 0,
        unsupported: 0,
        files,
    }
}

fn status_error(code: u16) -> ServerFnError {
    ServerFnError::ServerError {
        message: "no".into(),
        code,
        details: None,
    }
}

fn outdated() -> ServerFnError {
    refusal(FailureCode::DeleteChangedSincePreview)
}

fn refusal(code: FailureCode) -> ServerFnError {
    let failure = Failure::new(code, Stage::Delete, RetryAdvice::NeedsDecision, "gone");
    ServerFnError::ServerError {
        message: "gone".into(),
        code: 409,
        details: serde_json::to_value(failure).ok(),
    }
}

#[test]
fn covers_alone_never_ask_for_lyrics_and_nothing_is_overwritten() {
    let mut page = Page::ready(3, 12);
    assert!(
        page.says("3 albums") && page.says("12 songs"),
        "{}",
        page.html()
    );
    page.tick("care-choice-lyrics");
    page.press("Find & add covers");
    let asked = page.server.added.borrow().clone();
    let [asked] = &asked[..] else {
        panic!("{asked:?}");
    };
    assert!(asked.artwork && !asked.lyrics && !asked.overwrite);
    assert_eq!(
        asked.selection,
        CareTrackSelection::AllMissingFromAudit {
            folder_id: None,
            limit: DEFAULT_BACKFILL_LIMIT
        }
    );
}

#[test]
fn what_is_complete_is_not_asked_for() {
    let mut page = Page::ready(0, 12);
    page.press("Find & add");
    let asked = page.server.added.borrow();
    assert!(!asked[0].artwork && asked[0].lyrics);
}

#[test]
fn a_second_press_starts_nothing() {
    let mut page = Page::ready(3, 12);
    page.press("Find & add");
    page.press("Starting...");
    assert_eq!(page.server.added.borrow().len(), 1);
    page.told(|server| server.adds.give(Ok(run("job", BackfillJobState::Running))));
    assert!(page.can("Stop"), "{}", page.html());
    assert_eq!(page.server.added.borrow().len(), 1);
}

#[test]
fn the_second_tap_of_a_double_tap_does_not_stop_the_run() {
    let mut page = Page::ready(3, 12);
    page.press("Find & add");
    page.told(|server| server.adds.give(Ok(run("job", BackfillJobState::Running))));
    page.press("Stop");
    assert_eq!(page.server.stopped.get(), 0);

    page.wait(600);
    page.press("Stop");
    assert_eq!(page.server.stopped.get(), 1);
    page.told(|server| {
        server.stops.give(Ok(Some(BackfillJobStatus {
            stopping: true,
            ..run("job", BackfillJobState::Running)
        })))
    });
    assert!(page.says("Stopping..."));
    // Pressed again while the current song is finished.
    page.press("Stop");
    assert_eq!(page.server.stopped.get(), 1);
}

#[test]
fn the_second_tap_on_cancel_does_not_start_a_run() {
    for nothing_to_replace in [false, true] {
        let mut page = Page::ready(3, 12);
        page.press("More options");
        page.press("Replace existing files");
        if nothing_to_replace {
            page.press("Review files");
            page.told(|server| server.reviews.give(Ok(review("review-1", Vec::new()))));
            page.press("Close");
        } else {
            page.press("Cancel");
        }
        page.wait(100);
        page.press("Find & add");
        assert!(page.server.added.borrow().is_empty());

        page.wait(500);
        page.press("Find & add");
        assert_eq!(page.server.added.borrow().len(), 1);
    }
}

#[test]
fn late_and_old_answers_change_nothing() {
    let mut page = Page::ready(3, 12);
    page.press("Find & add");
    page.told(|server| server.adds.give(Ok(run("job", BackfillJobState::Running))));
    let at = |processed, state| BackfillJobStatus {
        processed,
        artwork_written: processed.min(3),
        ..run("job", state)
    };
    page.live(at(5, BackfillJobState::Running));
    assert!(page.says("5 of 10 songs checked"));
    page.live(at(2, BackfillJobState::Running));
    assert!(page.says("5 of 10 songs checked"));

    let audits = page.server.folders.borrow().len();
    page.live(at(10, BackfillJobState::Completed));
    assert!(page.says("Added 3 covers"), "{}", page.html());
    assert_eq!(
        page.server.folders.borrow().len(),
        audits + 1,
        "one fresh scan"
    );
    page.live(at(6, BackfillJobState::Running));
    assert!(page.says("Added 3 covers"));
    assert_eq!(page.server.folders.borrow().len(), audits + 1);
}

#[test]
fn counts_go_down_with_the_run_and_are_not_taken_off_twice() {
    let mut page = Page::ready(3, 12);
    page.press("Find & add");
    page.told(|server| server.adds.give(Ok(run("job", BackfillJobState::Running))));
    let mut now = BackfillJobStatus {
        processed: 4,
        lyrics_written: 4,
        ..run("job", BackfillJobState::Running)
    };
    page.live(now.clone());
    assert!(page.says("8 songs"), "{}", page.html());
    now.state = BackfillJobState::Completed;
    page.live(now);
    page.told(|server| server.audits.give(Ok(report(3, 8))));
    assert!(page.says("8 songs"), "{}", page.html());
}

#[test]
fn the_next_run_takes_the_place_of_the_last_result() {
    let mut page = Page::ready(3, 12);
    page.press("Find & add");
    page.told(|server| {
        server
            .adds
            .give(Ok(run("first", BackfillJobState::Running)))
    });
    let first = BackfillJobStatus {
        processed: 10,
        artwork_written: 3,
        ..run("first", BackfillJobState::Completed)
    };
    page.live(first);
    page.told(|server| server.audits.give(Ok(report(0, 12))));
    assert!(page.says("Added 3 covers"), "{}", page.html());

    let mut second = BackfillJobStatus {
        replacing: true,
        lyrics: false,
        total: 1,
        ..run("second", BackfillJobState::Running)
    };
    page.live(second.clone());
    assert!(page.says("0 of 1 file checked"), "{}", page.html());
    second.state = BackfillJobState::Completed;
    second.processed = 1;
    second.artwork_written = 1;
    page.live(second);
    assert!(page.says("Replaced 1 cover"), "{}", page.html());
    assert!(!page.says("Added 3 covers"), "{}", page.html());
}

#[test]
fn an_answer_asked_for_before_the_run_started_does_not_hide_it() {
    let old = |state| run("old", state);
    for late in [None, Some(old(BackfillJobState::Completed))] {
        let mut page = Page::ready(3, 12);
        page.live(old(BackfillJobState::Running));
        page.wait(3_000);
        assert_eq!(page.server.runs.waiting(), 1);
        page.live(old(BackfillJobState::Completed));
        page.live(BackfillJobStatus {
            processed: 2,
            ..run("new", BackfillJobState::Running)
        });
        page.told(|server| server.runs.give(Ok(late)));
        assert!(page.says("2 of 10 songs checked"), "{}", page.html());
    }
}

#[test]
fn a_scan_of_the_folder_left_behind_is_dropped() {
    let mut page = Page::open();
    page.told(|server| server.runs.give(Ok(None)));
    let both = LibraryAuditReport {
        folders_audited: vec![folder("a"), folder("b")],
        ..report(3, 12)
    };
    page.told(|server| server.audits.give(Ok(both)));
    page.press("Scan again");
    page.press("Filter by library folder");
    page.press("B");
    assert_eq!(
        page.server.folders.borrow().last(),
        Some(&Some("b".to_string()))
    );
    page.told(|server| server.audits.give(Ok(report(50, 60))));
    assert!(!page.says("50 albums"));
    page.told(|server| server.audits.give(Ok(report(1, 2))));
    assert!(
        page.says("1 album") && page.says("2 songs"),
        "{}",
        page.html()
    );
}

#[test]
fn a_result_found_on_opening_the_page_is_old_news() {
    let mut page = Page::open();
    assert_eq!(
        page.server.audits.waiting(),
        0,
        "the run is known before the counts"
    );
    page.told(|server| {
        server.runs.give(Ok(Some(BackfillJobStatus {
            artwork_written: 2,
            ..run("old", BackfillJobState::Completed)
        })))
    });
    page.told(|server| server.audits.give(Ok(report(3, 12))));
    assert!(
        page.says("3 albums"),
        "what it wrote is in the counts already"
    );
    assert!(page.can("Find & add"));
    assert!(!page.says("Added 2 covers"));
}

#[test]
fn a_run_of_another_device_is_picked_up_when_a_start_is_refused() {
    let mut page = Page::ready(3, 12);
    page.press("Find & add");
    page.told(|server| server.adds.give(Err(status_error(409))));
    page.told(|server| {
        server
            .runs
            .give(Ok(Some(run("other", BackfillJobState::Running))))
    });
    assert!(page.says("0 of 10 songs checked"), "{}", page.html());
    assert!(page.can("Stop"));
    // The second press on "Find & add".
    page.press("Stop");
    assert_eq!(page.server.stopped.get(), 0);
}

#[test]
fn a_run_that_ends_at_once_is_not_followed_by_a_new_one() {
    let mut page = Page::ready(3, 12);
    page.live(run("job", BackfillJobState::Running));
    page.wait(600);
    page.press("Stop");
    page.told(|server| {
        let ended = run("job", BackfillJobState::Cancelled);
        server.stops.give(Ok(Some(ended)));
    });
    page.press("Find & add");
    assert!(page.server.added.borrow().is_empty());
    page.wait(600);
    page.press("Find & add");
    assert_eq!(page.server.added.borrow().len(), 1);
}

#[test]
fn a_failed_stop_says_so_and_leaves_the_result_alone() {
    let mut page = Page::ready(3, 12);
    let at = |processed| BackfillJobStatus {
        processed,
        artwork_written: 3,
        lyrics_not_found: 2,
        ..run("job", BackfillJobState::Running)
    };
    page.live(at(4));
    page.wait(600);
    page.press("Stop");
    page.told(|server| server.stops.give(Err(status_error(503))));
    assert!(page.says("Server error (503)"), "{}", page.html());
    page.live(at(5));
    assert!(page.says("Server error (503)"), "it has to be readable");
    page.live(BackfillJobStatus {
        state: BackfillJobState::Completed,
        ..at(10)
    });
    assert!(!page.says("Server error (503)"), "{}", page.html());
    assert!(page.says("We couldn’t find lyrics for 2 songs."));
}

#[test]
fn an_old_refusal_does_not_hide_the_result_of_the_run_behind_it() {
    let mut page = Page::ready(3, 12);
    page.press("Find & add");
    page.told(|server| server.adds.give(Err(refusal(FailureCode::AlreadyRunning))));
    assert!(page.says("Covers and lyrics are already being updated."));
    page.live(run("other", BackfillJobState::Running));
    page.live(BackfillJobStatus {
        artwork_written: 3,
        ..run("other", BackfillJobState::Completed)
    });
    assert!(!page.says("Covers and lyrics are already being updated."));
}

#[test]
fn the_counts_of_one_folder_are_never_shown_for_another() {
    let mut page = Page::open();
    page.told(|server| server.runs.give(Ok(None)));
    let both = LibraryAuditReport {
        folders_audited: vec![folder("a"), folder("b")],
        ..report(0, 0)
    };
    page.told(|server| server.audits.give(Ok(both)));
    page.told(|server| server.songs.give(Ok(low_quality())));
    assert!(page.says("lyrics are complete"), "{}", page.html());
    assert!(page.says("1 song"));
    page.press("Filter by library folder");
    page.press("B");
    assert!(!page.says("lyrics are complete"), "{}", page.html());
    assert!(!page.says("1 song"), "{}", page.html());
    page.told(|server| server.audits.give(Err(status_error(500))));
    assert!(!page.says("lyrics are complete"), "{}", page.html());
}

#[test]
fn the_songs_that_were_not_found_stay_while_they_are_read() {
    let mut page = Page::ready(0, 2);
    page.live(run("job", BackfillJobState::Running));
    page.live(BackfillJobStatus {
        missed: json(serde_json::json!([{
            "song_id": "frame", "title": "Cold Frame", "artist": "Hollow Pines",
            "album": "Night Garden", "lyrics_status": "not_found",
        }])),
        lyrics_not_found: 1,
        ..run("job", BackfillJobState::Completed)
    });
    page.wait(600);
    page.press("See songs");
    assert!(page.says("Cold Frame"), "{}", page.html());
    page.live(run("next", BackfillJobState::Running));
    assert!(page.says("Cold Frame"), "{}", page.html());
}

#[test]
fn a_menu_that_a_run_took_away_does_not_open_again_by_itself() {
    let mut page = Page::ready(3, 12);
    page.press("More options");
    assert!(page.says("Replace existing files"));
    page.live(run("other", BackfillJobState::Running));
    page.live(run("other", BackfillJobState::Completed));
    assert!(!page.says("Replace existing files"), "{}", page.html());
}

#[test]
fn a_silent_run_is_asked_for_and_one_the_server_forgot_was_interrupted() {
    let mut page = Page::ready(3, 12);
    page.press("Find & add");
    page.told(|server| server.adds.give(Ok(run("job", BackfillJobState::Running))));
    assert_eq!(page.server.runs.waiting(), 0);
    page.wait(2_700);
    assert_eq!(page.server.runs.waiting(), 1);
    page.told(|server| server.runs.give(Ok(None)));
    assert!(
        page.says("This was interrupted. What was done so far stays."),
        "{}",
        page.html()
    );
    assert!(page.can("Find & add"));
}

#[test]
fn a_failed_scan_keeps_the_other_rows_and_can_be_repeated() {
    let mut page = Page::open();
    page.told(|server| server.runs.give(Ok(None)));
    page.told(|server| server.audits.give(Err(status_error(500))));
    assert!(page.says("Couldn’t check your library."), "{}", page.html());
    assert!(page.can("Service status"));
    page.press("Try again");
    let scans = page.server.folders.borrow().len();
    assert!(page.says("Scanning..."), "{}", page.html());
    page.press("care-box-act");
    assert_eq!(page.server.folders.borrow().len(), scans);
    page.told(|server| server.audits.give(Ok(report(3, 12))));
    assert!(page.says("3 albums"));
    // The button is another one now, and the press was meant for the old one.
    page.press("Find & add");
    assert!(page.server.added.borrow().is_empty());
}

fn reviewing(files: Vec<ReplacementFile>) -> Page {
    let mut page = Page::ready(0, 12);
    page.press("More options");
    page.press("Replace existing files");
    page.press("Review files");
    assert!(page.server.added.borrow().is_empty());
    page.told(|server| server.reviews.give(Ok(review("review-1", files))));
    page.wait(600);
    page
}

#[test]
fn every_cover_in_the_list_is_the_file_itself() {
    let page = reviewing(vec![
        file("a", CareAsset::Artwork),
        ReplacementFile {
            place: Some("Disc 2".into()),
            ..file("b", CareAsset::Artwork)
        },
        file("c", CareAsset::Lyrics),
    ]);
    let html = page.html();
    for picture in [
        "/reviewed/review-1/a",
        "/reviewed/review-1/b",
        "/cover/song-c",
    ] {
        assert!(html.contains(&format!("src=\"{picture}\"")), "{html}");
    }
    assert!(!html.contains("/cover/song-a"), "{html}");
    assert!(page.says(" · Disc 2"), "{html}");
}

#[test]
fn the_first_press_after_the_list_arrived_ticks_nothing() {
    let mut page = Page::ready(0, 12);
    page.press("More options");
    page.press("Replace existing files");
    page.press("Review files");
    page.told(|server| {
        let files = vec![file("a", CareAsset::Artwork)];
        server.reviews.give(Ok(review("review-1", files)));
    });
    assert!((page.handles("onchange").iter()).any(|h| h.disabled));
    page.wait(600);
    page.tick_row("Title a");
    assert!(page.can("Replace 1 cover"), "{}", page.html());
}

#[test]
fn the_end_of_a_long_list_leads_to_the_next_files() {
    let part = |id: &str, offset| ReplacementReview {
        total: 3,
        offset,
        ..review(id, vec![file(id, CareAsset::Artwork)])
    };
    let mut page = Page::ready(0, 12);
    page.press("More options");
    page.press("Replace existing files");
    page.press("Review files");
    page.told(|server| server.reviews.give(Ok(part("one", 0))));
    page.wait(600);
    assert!(page.says("1 to 1 of 3"), "{}", page.html());
    page.tick_row("Title one");
    page.press("Show the next files");
    page.told(|server| server.reviews.give(Ok(part("two", 1))));
    page.wait(600);
    assert!(page.says("Title two") && !page.says("Title one"));
    page.press("Replace");
    assert!(
        page.server.replaced.borrow().is_empty(),
        "nothing is ticked"
    );
    page.press("Show the next files");
    page.told(|server| server.reviews.give(Ok(part("three", 2))));
    page.wait(600);
    page.press("Back to the first files");
    let asked: Vec<_> = (page.server.reviewed.borrow().iter())
        .map(|req| req.offset)
        .collect();
    assert_eq!(asked, [0, 1, 2, 0]);
}

#[test]
fn storage_that_cannot_replace_safely_is_said_in_the_list() {
    let mut page = Page::ready(0, 12);
    page.press("More options");
    page.press("Replace existing files");
    page.press("Review files");
    page.told(|server| {
        server.reviews.give(Ok(ReplacementReview {
            unsupported: 4,
            ..review("review-1", vec![file("a", CareAsset::Artwork)])
        }))
    });
    assert!(page.says("4 files can’t be replaced safely on their storage"));
    assert!(page.says("Title a"));

    let mut page = Page::ready(0, 12);
    page.press("More options");
    page.press("Replace existing files");
    page.press("Review files");
    page.told(|server| {
        server.reviews.give(Ok(ReplacementReview {
            unsupported: 4,
            ..review("review-1", Vec::new())
        }))
    });
    assert!(page.says("Your files can’t be replaced safely on this storage."));
}

#[test]
fn only_ticked_files_are_replaced_and_only_once() {
    let mut page = reviewing(vec![
        file("a", CareAsset::Artwork),
        file("b", CareAsset::Artwork),
        file("c", CareAsset::Lyrics),
    ]);
    assert!(page.says("Title a") && page.says("Title c"));
    // Nothing is ticked at first.
    page.press("Replace");
    assert!(page.server.replaced.borrow().is_empty());

    page.tick_row("Title b");
    page.press("Replace 1 cover");
    page.press("Starting...");
    assert_eq!(
        *page.server.replaced.borrow(),
        [ReplacementConfirmation {
            review_id: "review-1".into(),
            file_ids: vec!["b".into()],
        }]
    );
    page.told(|server| {
        server.replaces.give(Ok(BackfillJobStatus {
            replacing: true,
            total: 1,
            lyrics: false,
            ..run("job", BackfillJobState::Running)
        }))
    });
    assert!(!page.says("Title a"), "the dialog is closed");
    assert!(
        page.says("Replacing covers") && page.says("0 of 1 file checked"),
        "{}",
        page.html()
    );
}

#[test]
fn a_review_that_is_out_of_date_starts_over_with_nothing_ticked() {
    let mut page = reviewing(vec![file("a", CareAsset::Artwork)]);
    page.tick_row("Title a");
    page.press("Replace 1 cover");
    page.told(|server| server.replaces.give(Err(outdated())));
    assert_eq!(page.server.reviewed.borrow().len(), 2);
    page.told(|server| {
        server
            .reviews
            .give(Ok(review("review-2", vec![file("z", CareAsset::Artwork)])))
    });
    assert!(page.says("Nothing was replaced."), "{}", page.html());
    page.press("Replace");
    assert_eq!(page.server.replaced.borrow().len(), 1);
}

#[test]
fn an_older_server_replaces_nothing_and_says_what_to_do() {
    let mut page = Page::ready(0, 12);
    page.press("More options");
    page.press("Replace existing files");
    page.press("Review files");
    page.told(|server| server.reviews.give(Err(status_error(404))));
    assert!(
        page.says("Update Soulbeet on your server"),
        "{}",
        page.html()
    );
    assert!(!page.can("Replace"));
    assert!(page.server.replaced.borrow().is_empty() && page.server.added.borrow().is_empty());
}

#[test]
fn an_unclear_answer_does_not_offer_the_same_replacement_again() {
    let mut page = reviewing(vec![file("a", CareAsset::Artwork)]);
    page.tick_row("Title a");
    page.press("Replace 1 cover");
    page.told(|server| server.replaces.give(Err(status_error(502))));
    assert!(!page.can("Replace 1 cover"), "{}", page.html());
    assert!(page.can("Check again"));
    assert_eq!(page.server.runs.waiting(), 1, "it may have started");
}

#[test]
fn with_nothing_to_replace_the_page_returns_to_what_is_missing() {
    let mut page = reviewing(Vec::new());
    assert!(
        page.says("There are no files to replace here yet."),
        "{}",
        page.html()
    );
    page.press("Close");
    assert!(page.can("Find & add"));
}

#[test]
fn a_tool_opens_in_place_of_the_page_and_back_returns() {
    let mut page = Page::ready(3, 12);
    page.told(|server| {
        server.duplicates.give(Ok(DuplicatesReport {
            total_groups: 0,
            ..DuplicatesReport::default()
        }))
    });
    assert!(!page.can("Duplicate songs"), "nothing to open");
    page.press("Scan again");
    page.told(|server| {
        server.duplicates.give(Ok(DuplicatesReport {
            total_groups: 2,
            ..DuplicatesReport::default()
        }))
    });
    page.press("Duplicate songs");
    assert!(!page.says("Missing artwork"));
    page.press("Back");
    assert!(page.says("Missing artwork"), "{}", page.html());
    assert_eq!(page.server.deletions.get(), 0);
}

fn json<T: dioxus::fullstack::serde::de::DeserializeOwned>(value: serde_json::Value) -> T {
    serde_json::from_value(value).unwrap()
}

fn copy(id: &str, format: &str) -> serde_json::Value {
    serde_json::json!({
        "song_id": id, "title": "Moth Lantern", "artist": "Hollow Pines", "album": id,
        "format": format, "bitrate_kbps": 320, "starred": false, "rating": 0, "play_count": 0,
        "is_lossless": format == "flac", "is_own_folder": true,
    })
}

#[test]
fn duplicates_are_reviewed_once_and_the_choice_stays_while_they_are() {
    let mut page = Page::ready(3, 12);
    page.told(|server| {
        server.duplicates.give(Ok(json(serde_json::json!({
            "total_groups": 1, "total_extra_copies": 1,
            "groups": [{
                "group_key": "moth", "artist": "Hollow Pines", "title": "Moth Lantern",
                "same_recording": true, "recommended_keep_song_id": "Best",
                "copies": [copy("Best", "flac"), copy("Spare", "mp3")],
            }],
        }))))
    });
    page.press("Duplicate songs");
    page.press("Select Lower-Quality Copies");
    assert!(page.says("Remove (0)"), "{}", page.html());
    page.wait(600);
    page.press("Review & Remove (0)");
    assert_eq!(page.server.delete_reviews.get(), 0, "nothing was chosen");

    page.tick_row("Best");
    page.press("Review & Remove (1)");
    page.press("Checking protection...");
    page.press("Select Lower-Quality Copies");
    assert_eq!(page.server.delete_reviews.get(), 1);
    let html = page.html();
    let best = html.find(">Best<").unwrap();
    assert!(
        html[..best].contains("border-beet-crimson-text/45"),
        "{html}"
    );
    assert_eq!(page.server.deletions.get(), 0);
}

fn low_quality() -> LowBitrateReport {
    json(serde_json::json!({
        "total": 1, "offset": 0, "limit": 50,
        "items": [{
            "song_id": "relay", "title": "Substation Relay", "artist": "Vela Norte",
            "album": "Senders", "format": "mp3", "bitrate_kbps": 192, "has_musicbrainz_match": true,
            "is_own_folder": true, "archival_eligible": true,
        }],
    }))
}

#[test]
fn a_failed_list_says_so_until_it_is_there_and_is_asked_for_once() {
    let mut page = Page::ready(3, 12);
    page.told(|server| server.songs.give(Ok(low_quality())));
    page.press("Low audio quality");
    page.told(|server| server.songs.give(Err(status_error(500))));
    assert!(page.says("Couldn’t check your library"), "{}", page.html());
    page.press("Try again");
    page.press("Try again");
    assert_eq!(page.server.songs.waiting(), 1);
    assert!(page.says("Couldn’t check your library"), "{}", page.html());

    page.told(|server| server.songs.give(Ok(low_quality())));
    assert!(page.says("Substation Relay"), "{}", page.html());
    page.press("Upgrade to FLAC");
    assert_eq!(page.server.upgrades.get(), 0, "the second press on the row");
    page.wait(600);
    page.press("Upgrade to FLAC");
    page.press("Queueing...");
    assert_eq!(page.server.upgrades.get(), 1);

    page.told(|server| {
        let queued = serde_json::json!({ "outcome": "already_scheduled", "upgrade_id": "up-1" });
        server.outcomes.give(Ok(json(queued)));
    });
    assert!(page.says("Queued"), "{}", page.html());
    page.press("All Lossy");
    assert!(
        page.says("Queued"),
        "it is still queued while the list loads"
    );
    page.told(|server| server.songs.give(Ok(low_quality())));
    assert!(!page.says("Queued"), "the new list says it");
}

#[test]
fn a_song_is_matched_once_however_often_the_button_is_pressed() {
    let mut page = Page::open();
    page.told(|server| server.runs.give(Ok(None)));
    let mut unmatched = report(0, 0);
    unmatched.summary.missing_mbids = 1;
    unmatched.missing_mbids = json(serde_json::json!([{
        "song_id": "oxide", "title": "Oxide Glow", "artist": "Marrow Choir",
        "album": "Copper Season", "folder_id": "a",
    }]));
    page.told(|server| server.audits.give(Ok(unmatched)));
    page.press("Unmatched songs");
    page.wait(600);
    page.press("Fix Match");
    page.told(|server| {
        server.inspects.give(Ok(json(serde_json::json!({
            "song_id": "oxide", "title": "Oxide Glow", "artist": "Marrow Choir",
            "album": "Copper Season", "duration_secs": 198, "has_cover_art": false,
            "has_synced_lyrics": false, "has_musicbrainz_match": false, "is_own_folder": true,
            "is_pending_discovery": false, "can_relocate": false, "visible_to_other_users": false,
        }))))
    });
    page.press("Find Matches");
    page.press("Find Matches");
    page.press("Saving...");
    page.press("Close");
    assert_eq!(page.server.retags.get(), 1);
    assert!(page.says("Find Matches"), "the dialog stays while it works");
}

impl Page {
    /// Ticks the row that shows `text`.
    fn tick_row(&mut self, text: &str) {
        let html = self.html();
        let at = html.find(&format!(">{text}<")).unwrap();
        let nth = html[..at].matches("type=\"checkbox\"").count() - 1;
        let row = &self.handles("onchange")[nth];
        assert!(!row.disabled, "{text} is held");
        let target = row.id;
        let time = self._time.handle().clone();
        let _in = time.enter();
        crate::change(&mut self.dom, target);
    }
}
