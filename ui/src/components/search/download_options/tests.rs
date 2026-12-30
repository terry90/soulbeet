mod heard;

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::task::{Poll, Waker};

use dioxus::core::ElementId;
use shared::download::{
    DownloadProgress, DownloadQuery, DownloadableGroup, DownloadableItem, EnqueueStatus, FileFacts,
    QueuedDownload, SearchResult, SearchState, SentFileState,
};
use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};
use shared::metadata::Track;
use shared::source_pick::{BarAction, PickBar, SendRequest, SongState, SourceSort, Unanswered};

use super::controller::AHEAD_MS;
use super::*;
use crate::{use_direct_search, DirectSearch};

const ARCHIVE: &str = shared::archive::BACKEND_ID;
const SOULSEEK: &str = shared::slskd::BACKEND_ID;
const YOUTUBE: &str = shared::ytdlp::BACKEND_ID;

type Answer = Result<Vec<EnqueueStatus>, Option<Failure>>;

thread_local! {
    static PICK: RefCell<Option<PickHandle>> = const { RefCell::new(None) };
    /// The pages that are searched for in the view beside it.
    static BESIDE: RefCell<Option<DirectSearch>> = const { RefCell::new(None) };
    static SESSION: RefCell<Option<PickSession>> = const { RefCell::new(None) };
    static NOTICE: RefCell<Option<PickNotice>> = const { RefCell::new(None) };
    /// Every message there was.
    static MESSAGES: RefCell<Vec<PickMessage>> = const { RefCell::new(Vec::new()) };
    /// What the server was asked to queue: the search, and the files.
    static SENT: RefCell<Vec<(String, Vec<String>)>> = const { RefCell::new(Vec::new()) };
    static ANSWERS: RefCell<VecDeque<Answer>> = const { RefCell::new(VecDeque::new()) };
    static WAITS: RefCell<Vec<Waker>> = const { RefCell::new(Vec::new()) };
    /// Each search that was started, as the service and what it was asked.
    static ASKED: RefCell<Vec<(String, DownloadQuery)>> = const { RefCell::new(Vec::new()) };
    /// The services that are on, or none when nobody can say.
    static ON: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
    /// The services that do not answer, and those that find nothing in their time.
    static SILENT: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
    static LATE: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
    /// Every service answers that it has nothing.
    static NOTHING: Cell<bool> = const { Cell::new(false) };
    static LOSSY: Cell<bool> = const { Cell::new(true) };
    static FOLDER: Cell<bool> = const { Cell::new(true) };
    static HOLD_SEARCHES: Cell<bool> = const { Cell::new(false) };
    /// What the server says of files whose answer was lost, and how often it was asked.
    static FATE: RefCell<Option<Vec<SentFileState>>> = const { RefCell::new(None) };
    static FATE_ASKED: Cell<usize> = const { Cell::new(0) };
    static HOLD_FATE: Cell<bool> = const { Cell::new(false) };
    /// How often Transfers changed, and how often it was read.
    static CHANGES: Cell<u64> = const { Cell::new(0) };
    static READ: Cell<usize> = const { Cell::new(0) };
    static LISTED: RefCell<Vec<DownloadProgress>> = const { RefCell::new(Vec::new()) };
    static IN_FRONT: RefCell<Option<Signal<bool>>> = const { RefCell::new(None) };
    static HELD: Cell<Option<PickHeld>> = const { Cell::new(None) };
}

/// Three songs, named after their place in the album.
fn group(backend: &str, source: &str, score: f64) -> DownloadableGroup {
    let titles = ["Tidal Memory", "Rust and Salt", "Lighthouse Arithmetic"];
    let item = |title: &&str| DownloadableItem {
        id: format!("{source}/{title}.flac"),
        backend: backend.into(),
        source: source.into(),
        title: title.to_string(),
        artist: "Static Harbor".into(),
        album: "Driftwood Codes".into(),
        size: Some(34_000_000),
        duration: Some(200),
        quality: "flac".into(),
        quality_score: 1.0,
        backend_data: None,
        match_score: 1.0,
        below_floor: false,
        facts: FileFacts {
            extension: Some("flac".into()),
            source_upload_speed: Some(2_900_000),
            source_has_free_slot: Some(true),
            ..FileFacts::default()
        },
    };
    DownloadableGroup {
        source: source.into(),
        group_id: "Driftwood Codes".into(),
        title: "Driftwood Codes".into(),
        artist: Some("Static Harbor".into()),
        item_count: 3,
        expected_count: Some(3),
        total_size: 102_000_000,
        items: titles.iter().map(item).collect(),
        quality: "flac".into(),
        score,
    }
}

fn wake() {
    WAITS.with(|waits| waits.borrow_mut().drain(..).for_each(Waker::wake));
}

async fn wait_until<T>(mut ready: impl FnMut() -> Option<T>) -> T {
    std::future::poll_fn(|cx| match ready() {
        Some(ready) => Poll::Ready(ready),
        None => {
            WAITS.with(|waits| waits.borrow_mut().push(cx.waker().clone()));
            Poll::Pending
        }
    })
    .await
}

/// Soulseek and Internet Archive have the album. YouTube Music does not answer.
fn server() -> PickServer {
    PickServer {
        services: use_callback(|()| -> Pending<Option<Vec<String>>> {
            Box::pin(async { ON.with(|on| on.borrow().clone()) })
        }),
        takes_lossy: use_callback(|()| -> Pending<bool> { Box::pin(async { LOSSY.get() }) }),
        has_folder: use_callback(|()| -> Pending<Option<bool>> {
            Box::pin(async { Some(FOLDER.get()) })
        }),
        start: use_callback(|query: DownloadQuery| -> Pending<Option<String>> {
            Box::pin(async move {
                let service = query.backend.clone().unwrap();
                ASKED.with(|asked| asked.borrow_mut().push((service.clone(), query)));
                wait_until(|| (!HOLD_SEARCHES.get()).then_some(())).await;
                let is_silent = SILENT.with(|silent| silent.borrow().contains(&&*service));
                (!is_silent).then(|| format!("in {service}"))
            })
        }),
        poll: use_callback(|search_id: String| -> Pending<Option<SearchResult>> {
            Box::pin(async move {
                let service = search_id.strip_prefix("in ").unwrap();
                let is_late = LATE.with(|late| late.borrow().contains(&service));
                let groups = match service {
                    _ if is_late || NOTHING.get() => vec![],
                    SOULSEEK => vec![group(SOULSEEK, "prism", 0.9)],
                    _ => vec![group(ARCHIVE, "driftwood-codes", 0.7)],
                };
                Some(SearchResult {
                    search_id,
                    groups,
                    has_more: false,
                    state: match is_late {
                        true => SearchState::TimedOut,
                        false => SearchState::Completed,
                    },
                    stats: Default::default(),
                })
            })
        }),
        send: use_callback(|request: SendRequest| -> Pending<_> {
            Box::pin(async move {
                let titles = request.items.iter().map(|item| item.id.clone()).collect();
                SENT.with(|sent| sent.borrow_mut().push((request.search_id.clone(), titles)));
                let next = || ANSWERS.with(|answers| answers.borrow_mut().pop_front());
                let statuses = wait_until(next).await?;
                Ok((request.items.iter().zip(statuses))
                    .map(|(item, status)| QueuedDownload {
                        id: format!("transfer of {}", item.id),
                        source: item.source.clone(),
                        item: item.id.clone(),
                        size: 0,
                        status,
                    })
                    .collect())
            })
        }),
        sent: use_callback(|_: Unanswered| -> Pending<_> {
            Box::pin(async {
                FATE_ASKED.set(FATE_ASKED.get() + 1);
                wait_until(|| (!HOLD_FATE.get()).then_some(())).await;
                FATE.with(|fate| fate.borrow().clone())
            })
        }),
        transfers: use_callback(|()| {
            READ.set(READ.get() + 1);
            LISTED.with_borrow(Clone::clone)
        }),
        transfers_change: use_callback(|()| CHANGES.get()),
    }
}

fn page(stays: bool) -> VirtualDom {
    messages();
    SENT.with(|sent| sent.borrow_mut().clear());
    ANSWERS.with(|answers| answers.borrow_mut().clear());
    ASKED.with(|asked| asked.borrow_mut().clear());
    let on = [SOULSEEK, ARCHIVE, YOUTUBE].map(String::from).to_vec();
    ON.with(|services| *services.borrow_mut() = Some(on));
    SILENT.with(|silent| *silent.borrow_mut() = vec![YOUTUBE]);
    LATE.with(|late| late.borrow_mut().clear());
    NOTHING.set(false);
    LOSSY.set(true);
    FOLDER.set(true);
    HOLD_SEARCHES.set(false);
    FATE.with(|fate| *fate.borrow_mut() = None);
    FATE_ASKED.set(0);
    HOLD_FATE.set(false);
    AHEAD_MS.set(0);
    let mut dom = VirtualDom::new_with_props(
        |stays: bool| {
            let notice = use_pick_notice();
            use_effect(move || {
                let message = notice.message();
                MESSAGES.with(|messages| messages.borrow_mut().extend(message));
            });
            let server = server();
            let session = use_pick_session(server, notice, use_callback(|_| {}));
            let pick = use_source_pick(session, stays);
            let beside = use_direct_search(
                use_source_pick(session, true),
                server.services,
                Signal::new(None).into(),
            );
            use_hook(|| {
                SESSION.set(Some(session));
                PICK.set(Some(pick));
                BESIDE.set(Some(beside));
                NOTICE.set(Some(notice));
            });
            let in_front = use_signal(|| true);
            use_hook(|| IN_FRONT.set(Some(in_front)));
            rsx! {
                if in_front() {
                    DownloadOptions { pick, embedded: stays, held: HELD.get(), on_view_transfers: |_| {} }
                }
            }
        },
        stays,
    );
    dom.rebuild_in_place();
    dom
}

fn with_pick<T>(dom: &mut VirtualDom, act: impl FnOnce(PickHandle) -> T) -> T {
    let pick = PICK.with(|pick| pick.borrow().unwrap());
    with(pick, dom, act)
}

/// Looks for `words` in Direct search, which stands beside the page of the album.
fn search_directly(dom: &mut VirtualDom, words: &str) -> PickHandle {
    let direct = BESIDE.with(|beside| beside.borrow().unwrap());
    dom.in_scope(ScopeId::ROOT, || {
        direct.bring(words);
        direct.search();
    });
    crate::settle(dom);
    direct.pick()
}

fn with<T>(pick: PickHandle, dom: &mut VirtualDom, act: impl FnOnce(PickHandle) -> T) -> T {
    let done = dom.in_scope(ScopeId::ROOT, || act(pick));
    crate::settle(dom);
    done
}

fn session() -> PickSession {
    SESSION.with(|session| session.borrow().unwrap())
}

/// A second of the clock behind the pages.
fn looks(dom: &mut VirtualDom) {
    dom.in_scope(ScopeId::ROOT, || session().look());
    crate::settle(dom);
}

/// The section of the page, or another one in front of it.
fn put_in_front(dom: &mut VirtualDom, page: bool) {
    let mut in_front = IN_FRONT.with(|in_front| in_front.borrow().unwrap());
    dom.in_scope(ScopeId::ROOT, || in_front.set(page));
    crate::settle(dom);
}

fn album(title: &str) -> DownloadQuery {
    DownloadQuery::new(vec![Track {
        id: title.into(),
        title: title.into(),
        artist: "Static Harbor".into(),
        album_id: None,
        album_title: None,
        release_date: None,
        duration: None,
        mbid: None,
        release_mbid: None,
        key: None,
        disc: None,
        position: None,
    }])
}

fn open_album(dom: &mut VirtualDom, title: &str) {
    with_pick(dom, |pick| pick.open(album(title), vec![]));
}

fn opened(stays: bool) -> VirtualDom {
    let mut dom = page(stays);
    with_pick(&mut dom, |pick| {
        pick.open(DownloadQuery::new(vec![]), vec![])
    });
    dom
}

fn answer(dom: &mut VirtualDom, answer: Answer) {
    ANSWERS.with(|answers| answers.borrow_mut().push_back(answer));
    wake();
    crate::settle(dom);
}

fn sent() -> Vec<(String, Vec<String>)> {
    SENT.with(|sent| std::mem::take(&mut *sent.borrow_mut()))
}

fn files(source: &str, titles: &[&str]) -> Vec<String> {
    (titles.iter().map(|title| format!("{source}/{title}.flac"))).collect()
}

fn messages() -> Vec<PickMessage> {
    MESSAGES.with(|messages| std::mem::take(&mut *messages.borrow_mut()))
}

const SOULSEEK_CARD: &str = "slskd::prism::Driftwood Codes";

/// The page with all of the first source sent and answered.
fn sent_all(statuses: Vec<EnqueueStatus>) -> VirtualDom {
    let mut dom = opened(false);
    with_pick(&mut dom, |pick| {
        pick.toggle_all(SOULSEEK_CARD);
        pick.download();
    });
    answer(&mut dom, Ok(statuses));
    dom
}

fn refused(code: FailureCode, retry: RetryAdvice) -> EnqueueStatus {
    EnqueueStatus::Failed(Failure::new(
        code,
        Stage::Enqueue,
        retry,
        "raw words of the server",
    ))
}

fn not_shared() -> EnqueueStatus {
    refused(
        FailureCode::TransferRejectedNotShared,
        RetryAdvice::OtherSource,
    )
}

fn busy() -> EnqueueStatus {
    refused(
        FailureCode::TransferRejectedPeerBusy,
        RetryAdvice::SameSourceLater,
    )
}

fn html(dom: &VirtualDom) -> String {
    dioxus_ssr::render(dom)
}

/// Every text a reader finds.
fn texts_in(html: &str) -> Vec<String> {
    let mut texts = Vec::new();
    let mut hidden = 0;
    for part in html.split('<').skip(1) {
        let Some((tag, text)) = part.split_once('>') else {
            continue;
        };
        let is_whole = tag.ends_with('/') || tag.starts_with("!--");
        if tag.starts_with('/') {
            hidden -= i32::from(hidden > 0);
        } else if !is_whole && (hidden > 0 || tag.contains(r#"aria-hidden="true""#)) {
            hidden += 1;
        }
        let text = text.trim().replace("&#62;", ">");
        if hidden == 0 && !text.is_empty() {
            texts.push(text);
        }
    }
    texts
}

/// Every text, in its order.
fn texts(dom: &VirtualDom) -> Vec<String> {
    texts_in(&html(dom))
}

fn bar(dom: &VirtualDom) -> Vec<String> {
    let page = html(dom);
    texts_in(&page[page.find(r#"data-testid="download-bar""#).unwrap()..])
}

fn boxes(dom: &VirtualDom) -> usize {
    html(dom).matches(r#"type="checkbox""#).count()
}

#[tokio::test]
async fn the_page_opens_with_the_first_source_open_and_nothing_ticked() {
    let dom = opened(false);
    let texts = texts(&dom);
    let from = texts
        .iter()
        .position(|text| text == "Driftwood Codes")
        .unwrap();
    assert_eq!(
        texts[from - 1],
        "2 sources · YouTube Music is unavailable",
        "{texts:?}"
    );
    assert_eq!(
        (boxes(&dom), html(&dom).matches("checked=true").count()),
        (3, 0)
    );
    assert_eq!(bar(&dom), ["Download"]);
    let page = html(&dom);
    let button = &page[page.rfind("<button").unwrap()..];
    assert!(button.contains("aria-disabled=true"), "{button}");
    let mut dom = dom;
    with_pick(&mut dom, |pick| pick.download());
    assert_eq!(sent(), []);
}

#[tokio::test]
async fn a_retry_sends_only_the_song_its_source_was_too_busy_for() {
    let queued = EnqueueStatus::Enqueued;
    let mut dom = sent_all(vec![queued.clone(), busy(), queued]);
    let all = files(
        "prism",
        &["Tidal Memory", "Rust and Salt", "Lighthouse Arithmetic"],
    );
    assert_eq!(sent(), [("in slskd".to_string(), all)]);
    assert_eq!(
        bar(&dom),
        [
            "2 queued, 1 not sent",
            "The source of Rust and Salt is busy.",
            "Retry 1",
            "View transfers"
        ]
    );
    assert!(!html(&dom).contains("raw words of the server"));
    assert_eq!(messages(), []);

    with_pick(&mut dom, |pick| pick.retry());
    assert_eq!(bar(&dom)[2], "Starting…");
    with_pick(&mut dom, |pick| pick.retry());
    let one = files("prism", &["Rust and Salt"]);
    assert_eq!(sent(), [("in slskd".to_string(), one)]);

    answer(&mut dom, Ok(vec![EnqueueStatus::Enqueued]));
    let message = PickMessage {
        text: r#"Queued "Driftwood Codes" (3 tracks) for download"#.into(),
        all_queued: true,
        detail: None,
        transfers: true,
        choice: None,
        opened_for: Some(DownloadQuery::new(vec![])),
    };
    assert_eq!(messages(), [message]);
    assert!(!html(&dom).contains("Download options"));
}

#[tokio::test]
async fn a_song_no_longer_shared_is_sent_from_another_source() {
    let queued = EnqueueStatus::Enqueued;
    let mut dom = sent_all(vec![queued.clone(), not_shared(), queued]);
    sent();
    assert_eq!(
        bar(&dom)[..3],
        [
            "2 queued, 1 needs a source",
            "Rust and Salt is no longer shared.",
            "Choose another source"
        ]
    );

    with_pick(&mut dom, |pick| pick.choose_other_source());
    let shown = texts(&dom);
    assert_eq!(
        shown[..3],
        ["Choose another source", "For", "Rust and Salt"],
        "{shown:?}"
    );
    assert!(shown
        .iter()
        .any(|text| text == "Static Harbor · Internet Archive"));
    assert_eq!(
        (boxes(&dom), bar(&dom)),
        (1, vec!["Download (1)".into(), "Cancel".into()])
    );

    assert!(with_pick(&mut dom, |pick| pick.leave_other_source()).is_some());
    assert_eq!(bar(&dom)[0], "2 queued, 1 needs a source");
    assert_eq!(sent(), []);

    let takes = |dom: &mut VirtualDom, action, ms| {
        AHEAD_MS.set(ms);
        with_pick(dom, |pick| pick.takes_press(action, 0))
    };
    assert!(takes(&mut dom, BarAction::OtherSource, 10_000));
    assert!(
        !takes(&mut dom, BarAction::Download, 10_450),
        "a double tap"
    );
    assert!(!takes(&mut dom, BarAction::Download, 10_900));
    assert!(takes(&mut dom, BarAction::Download, 11_450));
    with_pick(&mut dom, |pick| {
        pick.choose_other_source();
        pick.download();
    });
    let one = files("driftwood-codes", &["Rust and Salt"]);
    assert_eq!(sent(), [("in archive".to_string(), one)]);
    answer(&mut dom, Ok(vec![EnqueueStatus::Enqueued]));
    assert_eq!(messages().len(), 1);
}

#[tokio::test]
async fn all_songs_of_a_sorted_source_leave_out_what_is_queued() {
    let queued = EnqueueStatus::Enqueued;
    let mut dom = sent_all(vec![queued.clone(), not_shared(), queued]);
    sent();
    with_pick(&mut dom, |pick| {
        pick.set_sort(SourceSort::MostTracks);
        pick.toggle_all(SOULSEEK_CARD);
        pick.download();
    });
    assert_eq!(sent(), []);
    assert_eq!(boxes(&dom), 0);
}

#[tokio::test]
async fn without_an_answer_only_transfers_can_be_opened() {
    let mut dom = opened(false);
    with_pick(&mut dom, |pick| {
        pick.toggle_song("slskd::prism/Rust and Salt.flac::prism");
        pick.download();
    });
    answer(&mut dom, Err(None));
    assert_eq!(
        bar(&dom),
        [
            "1 not confirmed",
            "Rust and Salt may be on its way. Check Transfers before you send it again.",
            "View transfers"
        ]
    );
    assert!(texts(&dom).iter().any(|text| text == "Couldn’t confirm"));
}

#[tokio::test]
async fn a_page_left_too_early_still_says_what_became_of_its_songs() {
    let mut dom = opened(false);
    with_pick(&mut dom, |pick| {
        pick.toggle_all(SOULSEEK_CARD);
        pick.download();
        pick.close();
    });
    assert_eq!(texts(&dom), Vec::<String>::new());
    let queued = EnqueueStatus::Enqueued;
    answer(&mut dom, Ok(vec![queued.clone(), not_shared(), queued]));
    let message = PickMessage {
        text: "2 queued, 1 needs a source".into(),
        all_queued: false,
        detail: Some("Rust and Salt is no longer shared.".into()),
        transfers: true,
        choice: None,
        opened_for: Some(DownloadQuery::new(vec![])),
    };
    assert_eq!(messages(), [message]);
    assert_eq!(texts(&dom), Vec::<String>::new());
}

#[tokio::test]
async fn a_part_of_another_page_stays_after_a_download() {
    let mut dom = opened(true);
    assert!(!html(&dom).contains("<h1"));
    with_pick(&mut dom, |pick| {
        pick.toggle_song("slskd::prism/Rust and Salt.flac::prism");
        pick.download();
    });
    answer(&mut dom, Ok(vec![EnqueueStatus::AlreadyRunning]));
    let said: Vec<String> = messages().into_iter().map(|message| message.text).collect();
    assert_eq!(said, ["Track is already downloading"]);
    assert_eq!((boxes(&dom), bar(&dom)), (2, vec!["Download".to_string()]));
}

#[tokio::test]
async fn an_answer_to_an_older_search_is_dropped() {
    let mut dom = page(false);
    HOLD_SEARCHES.set(true);
    with_pick(&mut dom, |pick| {
        pick.open(DownloadQuery::new(vec![]), vec![ARCHIVE.into()])
    });
    assert!(texts(&dom).iter().any(|text| text == "Searching sources…"));
    with_pick(&mut dom, |pick| {
        pick.open(DownloadQuery::new(vec![]), vec![SOULSEEK.into()])
    });
    HOLD_SEARCHES.set(false);
    wake();
    crate::settle(&mut dom);
    let page = texts(&dom);
    assert!(page.iter().any(|text| text == "1 source"), "{page:?}");
    assert!(
        !page.iter().any(|text| text.contains("Internet Archive")),
        "{page:?}"
    );
}

#[tokio::test]
async fn a_service_that_did_not_answer_is_named_and_asked_again_alone() {
    let mut dom = opened(false);
    ASKED.with(|asked| asked.borrow_mut().clear());
    with_pick(&mut dom, |pick| pick.ask_again(YOUTUBE.into()));
    let asked: Vec<String> = ASKED.with(|asked| {
        (asked.borrow().iter())
            .map(|(service, _)| service.clone())
            .collect()
    });
    assert_eq!(asked, [YOUTUBE]);
}

#[tokio::test]
async fn nothing_can_be_sent_before_there_is_a_music_folder() {
    let mut dom = page(false);
    FOLDER.set(false);
    with_pick(&mut dom, |pick| {
        pick.open(DownloadQuery::new(vec![]), vec![]);
    });
    with_pick(&mut dom, |pick| {
        pick.toggle_all(SOULSEEK_CARD);
        pick.download();
    });
    assert_eq!(sent(), []);
    let said = "Choose a music folder in Settings > My Library before downloading.";
    assert_eq!(bar(&dom), [said, "Download (3)"]);
}

#[tokio::test]
async fn lossy_services_are_left_out_for_a_listener_who_never_takes_them() {
    let mut dom = page(false);
    LOSSY.set(false);
    with_pick(&mut dom, |pick| {
        pick.open(DownloadQuery::new(vec![]), vec![YOUTUBE.into()])
    });
    let page = texts(&dom);
    assert!(
        page.iter()
            .any(|text| text == "No source can do this search"),
        "{page:?}"
    );
    assert!(
        page.iter()
            .any(|text| text.contains("only offer standard quality")),
        "{page:?}"
    );
    assert!(page.iter().any(|text| text == "Try again"), "{page:?}");
    assert!(!html(&dom).contains("download-bar"));
}

fn asked() -> Vec<String> {
    ASKED.with(|asked| {
        let asked = std::mem::take(&mut *asked.borrow_mut());
        asked.into_iter().map(|(service, _)| service).collect()
    })
}

/// The page on which `silent` do not answer and `late` find nothing in their time.
fn missed(silent: &[&'static str], late: &[&'static str]) -> VirtualDom {
    let mut dom = page(false);
    SILENT.with(|services| *services.borrow_mut() = silent.to_vec());
    LATE.with(|services| *services.borrow_mut() = late.to_vec());
    let query = DownloadQuery::direct("driftwood", shared::download::DirectSearchScope::Files);
    with_pick(&mut dom, |pick| pick.open(query, vec![]));
    dom
}

#[tokio::test]
async fn services_that_all_failed_are_not_told_as_no_results() {
    let mut dom = missed(&[SOULSEEK, ARCHIVE], &[]);
    let said = texts(&dom);
    let from = (said.iter())
        .position(|text| text == "Couldn’t reach the sources")
        .unwrap_or_else(|| panic!("{said:?}"));
    assert_eq!(
        said[from + 1..from + 3],
        ["Try again, or come back later.", "Try again"].map(String::from)
    );
    assert!(!html(&dom).contains("No results found"));
    assert_eq!(asked(), [SOULSEEK, ARCHIVE]);

    // The card waits with them, and a second press asks nobody.
    HOLD_SEARCHES.set(true);
    with_pick(&mut dom, |pick| pick.search_again());
    with_pick(&mut dom, |pick| pick.search_again());
    let page = html(&dom);
    assert!(page.contains("aria-busy=true"), "{page}");
    assert!(page.contains("Couldn’t reach the sources"), "{page}");
    SILENT.with(|silent| silent.borrow_mut().clear());
    HOLD_SEARCHES.set(false);
    wake();
    crate::settle(&mut dom);
    assert_eq!(asked(), [SOULSEEK, ARCHIVE]);
    let page = html(&dom);
    assert!(!page.contains("Couldn’t reach the sources"), "{page}");
    assert!(page.contains("2 sources"), "{page}");
}

#[tokio::test]
async fn services_that_were_all_too_slow_say_so() {
    let dom = missed(&[], &[SOULSEEK, ARCHIVE]);
    assert!(texts(&dom).contains(&"Sources took too long".to_string()));
    assert!(!html(&dom).contains("No results found"));
}

#[tokio::test]
async fn the_found_files_stay_and_only_the_silent_service_is_asked_again() {
    let mut dom = missed(&[ARCHIVE], &[]);
    let line = "1 source · Internet Archive is unavailable".to_string();
    assert!(texts(&dom).contains(&line), "{:?}", texts(&dom));
    with_pick(&mut dom, |pick| {
        let song = pick.view().unwrap().cards[0].songs[0].key.clone();
        pick.toggle_song(&song);
    });
    asked();
    SILENT.with(|silent| silent.borrow_mut().clear());
    with_pick(&mut dom, |pick| {
        pick.ask_again(ARCHIVE.into());
        pick.ask_again(ARCHIVE.into());
    });
    assert_eq!(asked(), [ARCHIVE], "two presses at once ask once");
    assert_eq!(bar(&dom), ["Download (1)"], "the ticks stay");
    assert!(texts(&dom).contains(&"2 sources".to_string()));
}

#[tokio::test]
async fn nobody_is_asked_while_no_service_is_on() {
    let mut dom = page(false);
    ON.with(|on| *on.borrow_mut() = Some(vec![]));
    open_album(&mut dom, "Driftwood Codes");
    assert_eq!(asked(), [""; 0]);
    let said = texts(&dom);
    assert!(
        said.contains(&"No source is switched on".to_string()),
        "{said:?}"
    );
    ON.with(|on| *on.borrow_mut() = None);
    with_pick(&mut dom, |pick| pick.search_again());
    assert_eq!(asked(), [SOULSEEK], "nobody could say which are on");
}

/// The open page, and what on it listens for `name`, in document order.
fn opened_and_found(name: &str) -> (VirtualDom, Vec<ElementId>) {
    let mut dom = page(false);
    let pick = PICK.with(|pick| pick.borrow().unwrap());
    dom.in_scope(ScopeId::ROOT, || {
        pick.open(DownloadQuery::new(vec![]), vec![])
    });
    let found = crate::settle_and_find(&mut dom, name);
    (dom, found)
}

#[tokio::test]
async fn the_box_of_a_song_ticks_it_once() {
    let (mut dom, songs) = opened_and_found("change");
    crate::change(&mut dom, songs[1]);
    assert_eq!(bar(&dom), ["Download (1)"]);
    assert!(html(&dom).contains("aria-checked=\"mixed\""));
    crate::change(&mut dom, songs[1]);
    assert_eq!(bar(&dom), ["Download"]);
}

#[tokio::test]
async fn a_wide_page_shows_the_services_and_a_narrow_one_a_button() {
    let (mut dom, root) = opened_and_found("resize");
    let services = |dom: &VirtualDom| html(dom).contains("Internet Archive (1)");
    assert!(!services(&dom) && html(&dom).contains(r#"aria-label="Filters""#));
    let widest = root.into_iter().find(|&target| {
        crate::resize(&mut dom, target, WIDE_PX);
        services(&dom)
    });
    let target = widest.expect("the page looks at its width");
    assert!(!html(&dom).contains(r#"aria-label="Filters""#));
    assert_eq!(bar(&dom), ["Download"]);
    crate::resize(&mut dom, target, WIDE_PX - 1.0);
    assert!(!services(&dom));
}

#[tokio::test]
async fn an_active_filter_is_said_in_words_and_as_a_number() {
    let mut dom = opened(false);
    with_pick(&mut dom, |pick| {
        pick.set_sort(SourceSort::Fastest);
        pick.set_service(Some(ARCHIVE.into()));
    });
    assert!(html(&dom).contains(r#"aria-label="Filters, 2 active""#));
    let page = texts(&dom);
    assert!(
        !page.iter().any(|text| text.contains("· Soulseek")),
        "{page:?}"
    );
}

#[tokio::test]
async fn a_message_links_to_transfers_only_where_those_show_something() {
    let said = |text: &str, transfers| {
        let mut dom = VirtualDom::new_with_props(
            |message: PickMessage| {
                let notice = use_pick_notice();
                use_hook(|| notice.show(message));
                rsx! {
                    PickNoticeCard { notice, on_view_transfers: |_| {} }
                }
            },
            PickMessage {
                text: text.to_string(),
                all_queued: transfers,
                detail: None,
                transfers,
                choice: None,
                opened_for: None,
            },
        );
        dom.rebuild_in_place();
        texts_in(&html(&dom))
    };
    assert_eq!(said("Nothing was queued", false), ["Nothing was queued"]);
    assert_eq!(said("1 queued", true), ["1 queued", "View transfers"]);
}

#[tokio::test]
async fn a_message_without_a_sure_source_leads_to_the_choice() {
    let said = |leads: bool| {
        let mut dom = VirtualDom::new_with_props(
            |leads: bool| {
                let notice = use_pick_notice();
                use_hook(|| {
                    notice.show(PickMessage {
                        text: "No confident match".into(),
                        all_queued: false,
                        detail: None,
                        transfers: false,
                        choice: Some(DownloadQuery::new(vec![])),
                        opened_for: None,
                    });
                });
                let on_pick_source = leads.then(|| EventHandler::new(|_| {}));
                rsx! {
                    PickNoticeCard { notice, on_view_transfers: |_| {}, on_pick_source }
                }
            },
            leads,
        );
        dom.rebuild_in_place();
        texts_in(&html(&dom))
    };
    assert_eq!(said(true), ["No confident match", "Pick source"]);
    assert_eq!(said(false), ["No confident match"]);
}

const RESULT: [&str; 2] = [
    "2 queued, 1 needs a source",
    "Rust and Salt is no longer shared.",
];

/// The album of `title`, with two songs accepted and one no longer shared.
fn needs_a_source(title: &str) -> VirtualDom {
    let mut dom = page(false);
    open_album(&mut dom, title);
    with_pick(&mut dom, |pick| {
        pick.toggle_all(SOULSEEK_CARD);
        pick.download();
    });
    let queued = EnqueueStatus::Enqueued;
    answer(&mut dom, Ok(vec![queued.clone(), not_shared(), queued]));
    sent();
    dom
}

#[tokio::test]
async fn a_page_that_was_put_away_comes_back_as_it_was_and_sends_nothing_twice() {
    let mut dom = needs_a_source("Driftwood Codes");
    let as_it_was = texts(&dom);
    assert_eq!(bar(&dom)[..2], RESULT);
    let queued = |dom: &VirtualDom| texts(dom).iter().filter(|text| *text == "Queued").count();
    // Two in the card that is open. The card of the other source is closed.
    assert_eq!((boxes(&dom), queued(&dom)), (0, 2));

    with_pick(&mut dom, |pick| pick.close());
    open_album(&mut dom, "Driftwood Codes");
    assert_eq!(texts(&dom), as_it_was);

    with_pick(&mut dom, |pick| {
        pick.toggle_card("archive::driftwood-codes::Driftwood Codes")
    });
    assert_eq!((boxes(&dom), queued(&dom)), (1, 4), "only the missing song");
    with_pick(&mut dom, |pick| pick.close());
    open_album(&mut dom, "Another Album");
    // The same files, so it knows two of them.
    assert_eq!((boxes(&dom), bar(&dom)), (1, vec!["Download".to_string()]));

    open_album(&mut dom, "Driftwood Codes");
    assert_eq!((boxes(&dom), queued(&dom)), (1, 4));
    with_pick(&mut dom, |pick| {
        pick.toggle_song("archive::driftwood-codes/Rust and Salt.flac::driftwood-codes")
    });
    open_album(&mut dom, "Another Album");
    open_album(&mut dom, "Driftwood Codes");
    assert_eq!(bar(&dom).last().unwrap(), "Download (1)", "with its tick");

    with_pick(&mut dom, |pick| {
        pick.toggle_all(SOULSEEK_CARD);
        pick.toggle_all("archive::driftwood-codes::Driftwood Codes");
        pick.toggle_all("archive::driftwood-codes::Driftwood Codes");
        pick.download();
    });
    let one = files("driftwood-codes", &["Rust and Salt"]);
    assert_eq!(sent(), [("in archive".to_string(), one)]);
    answer(&mut dom, Ok(vec![EnqueueStatus::Enqueued]));
    let said: Vec<String> = messages().into_iter().map(|message| message.text).collect();
    assert_eq!(
        said,
        [r#"Queued "Driftwood Codes" (3 tracks) for download"#]
    );

    open_album(&mut dom, "Driftwood Codes");
    assert_eq!((boxes(&dom), queued(&dom)), (0, 3), "a new page knows it");
    assert_eq!(bar(&dom), ["Download"]);
}

#[tokio::test]
async fn the_choice_of_another_source_comes_back_too() {
    let mut dom = needs_a_source("Driftwood Codes");
    with_pick(&mut dom, |pick| pick.choose_other_source());
    let as_it_was = texts(&dom);
    open_album(&mut dom, "Another Album");
    open_album(&mut dom, "Driftwood Codes");
    assert_eq!(texts(&dom), as_it_was);
}

#[tokio::test]
async fn a_page_behind_another_section_tells_what_was_refused() {
    let mut dom = page(false);
    open_album(&mut dom, "Driftwood Codes");
    with_pick(&mut dom, |pick| {
        pick.toggle_all(SOULSEEK_CARD);
        pick.download();
    });
    put_in_front(&mut dom, false);
    let queued = EnqueueStatus::Enqueued;
    answer(&mut dom, Ok(vec![queued.clone(), not_shared(), queued]));
    let message = messages().pop().expect("the page tells it to nobody");
    assert_eq!((&*message.text, message.all_queued), (RESULT[0], false));
    assert_eq!(message.opened_for, Some(album("Driftwood Codes")));
    put_in_front(&mut dom, true);
    assert_eq!(bar(&dom)[..2], RESULT);
    assert_eq!(messages(), []);
}

#[tokio::test]
async fn a_filter_of_the_page_does_not_show_where_another_source_is_chosen() {
    let mut dom = needs_a_source("Driftwood Codes");
    with_pick(&mut dom, |pick| {
        pick.set_sort(SourceSort::Fastest);
        pick.set_service(Some(SOULSEEK.into()));
    });
    assert!(html(&dom).contains("Filters, 2 active"));
    with_pick(&mut dom, |pick| pick.choose_other_source());
    assert!(!html(&dom).contains("Filters"), "{}", html(&dom));
    with_pick(&mut dom, |pick| pick.leave_other_source());
    assert!(html(&dom).contains("Filters, 2 active"));
}

#[tokio::test]
async fn an_answer_that_never_came_is_asked_for_and_only_then_the_song_is_not_sent() {
    let mut dom = page(false);
    open_album(&mut dom, "Driftwood Codes");
    with_pick(&mut dom, |pick| {
        pick.toggle_song("slskd::prism/Rust and Salt.flac::prism");
        pick.download();
    });
    answer(&mut dom, Err(None));
    looks(&mut dom);
    assert_eq!(
        (bar(&dom)[0].as_str(), FATE_ASKED.get()),
        ("1 not confirmed", 0)
    );

    // An older server does not know the question.
    AHEAD_MS.set(11_000);
    looks(&mut dom);
    assert_eq!(
        (bar(&dom)[0].as_str(), FATE_ASKED.get()),
        ("1 not confirmed", 1)
    );

    FATE.with(|fate| *fate.borrow_mut() = Some(vec![SentFileState::Unknown]));
    AHEAD_MS.set(11_000 + 61_000);
    looks(&mut dom);
    assert_eq!(
        bar(&dom)[..3],
        [
            "Nothing was queued",
            "Rust and Salt did not reach the server. You can send it again.",
            "Retry 1"
        ]
    );
    assert_eq!(messages(), []);
}

#[tokio::test]
async fn an_answer_found_later_is_told_when_the_page_was_put_away() {
    let mut dom = page(false);
    open_album(&mut dom, "Driftwood Codes");
    with_pick(&mut dom, |pick| {
        pick.toggle_song("slskd::prism/Rust and Salt.flac::prism");
        pick.download();
    });
    answer(&mut dom, Err(None));
    open_album(&mut dom, "Another Album");
    FATE.with(|fate| *fate.borrow_mut() = Some(vec![SentFileState::Queued]));
    AHEAD_MS.set(11_000);
    looks(&mut dom);
    let said: Vec<String> = messages().into_iter().map(|message| message.text).collect();
    assert_eq!(said, ["Queued 1 track for download"]);
    assert!(
        html(&dom).contains("Download options"),
        "the page in sight stays"
    );
}

#[tokio::test]
async fn a_direct_search_for_the_same_searches_anew_and_knows_what_was_sent() {
    let mut dom = page(true);
    open_album(&mut dom, "Driftwood Codes");
    with_pick(&mut dom, |pick| {
        pick.toggle_all(SOULSEEK_CARD);
        pick.download();
    });
    let queued = EnqueueStatus::Enqueued;
    answer(&mut dom, Ok(vec![queued.clone(), not_shared(), queued]));
    let searches = || ASKED.with(|asked| asked.borrow().len());
    let before = searches();
    open_album(&mut dom, "Driftwood Codes");
    assert_eq!(searches(), before + 3);
    assert_eq!((boxes(&dom), bar(&dom)[0].as_str()), (0, RESULT[0]));
}

const RUST_AND_SALT: &str = "slskd::prism/Rust and Salt.flac::prism";

#[tokio::test]
async fn a_direct_search_for_the_same_never_sends_a_queued_song_again() {
    let mut dom = page(true);
    open_album(&mut dom, "Driftwood Codes");
    with_pick(&mut dom, |pick| {
        pick.toggle_song(RUST_AND_SALT);
        pick.download();
    });
    answer(&mut dom, Ok(vec![EnqueueStatus::Enqueued]));
    sent();
    open_album(&mut dom, "Another Album");
    open_album(&mut dom, "Driftwood Codes");
    assert!(texts(&dom).iter().any(|text| text == "Queued"));
    assert_eq!(boxes(&dom), 2);
    with_pick(&mut dom, |pick| {
        pick.toggle_all(SOULSEEK_CARD);
        pick.download();
    });
    let others = files("prism", &["Tidal Memory", "Lighthouse Arithmetic"]);
    assert_eq!(sent(), [("in slskd".to_string(), others)]);
}

#[tokio::test]
async fn a_queued_song_that_failed_later_gets_its_box_back() {
    let mut dom = page(true);
    open_album(&mut dom, "Driftwood Codes");
    with_pick(&mut dom, |pick| {
        pick.toggle_song(RUST_AND_SALT);
        pick.download();
    });
    answer(&mut dom, Ok(vec![EnqueueStatus::Enqueued]));
    let EnqueueStatus::Failed(gone) = not_shared() else {
        unreachable!()
    };
    let fates = [
        (SentFileState::Undecided, 2),
        (SentFileState::Queued, 2),
        (SentFileState::Refused(gone), 3),
    ];
    for (nth, (fate, left)) in (1..).zip(fates) {
        FATE.with(|known| *known.borrow_mut() = Some(vec![fate.clone()]));
        AHEAD_MS.set(nth * 11_000);
        open_album(&mut dom, "Driftwood Codes");
        assert_eq!(boxes(&dom), left, "{fate:?}");
    }
    assert_eq!(bar(&dom), ["Download"], "it is like any other song");
}

/// The first song of the album page is accepted, and its page is closed.
fn queued_one() -> VirtualDom {
    let mut dom = page(false);
    open_album(&mut dom, "Driftwood Codes");
    with_pick(&mut dom, |pick| {
        pick.toggle_song(RUST_AND_SALT);
        pick.download();
    });
    answer(&mut dom, Ok(vec![EnqueueStatus::Enqueued]));
    sent();
    dom
}

fn offline() -> SentFileState {
    SentFileState::Refused(Failure::new(
        FailureCode::PeerOffline,
        Stage::Transfer,
        RetryAdvice::OtherSource,
        "peer is offline",
    ))
}

#[tokio::test]
async fn a_page_that_was_never_open_offers_a_song_that_failed_since() {
    let mut dom = queued_one();
    open_album(&mut dom, "Another Album");
    assert_eq!((boxes(&dom), FATE_ASKED.get()), (2, 0));
    FATE.with(|fate| *fate.borrow_mut() = Some(vec![offline()]));
    AHEAD_MS.set(60_000);
    open_album(&mut dom, "A Third Album");
    assert_eq!((boxes(&dom), FATE_ASKED.get()), (3, 1), "asked once");

    let beside = search_directly(&mut dom, "other words");
    let view = dom.in_scope(ScopeId::ROOT, || beside.view()).unwrap();
    let all = view
        .cards
        .iter()
        .map(|card| card.songs.len())
        .sum::<usize>();
    let boxes = (view.cards.iter().flat_map(|card| &card.songs))
        .filter(|song| song.state == SongState::Box { ticked: false });
    assert_eq!(boxes.count(), all);
}

#[tokio::test]
async fn the_questions_of_several_searches_go_out_one_after_the_other() {
    let mut dom = page(false);
    open_album(&mut dom, "Driftwood Codes");
    with_pick(&mut dom, |pick| {
        pick.toggle_song(RUST_AND_SALT);
        pick.toggle_song("archive::driftwood-codes/Tidal Memory.flac::driftwood-codes");
        pick.download();
    });
    assert_eq!(sent().len(), 2);
    answer(&mut dom, Ok(vec![EnqueueStatus::Enqueued]));
    answer(&mut dom, Ok(vec![EnqueueStatus::Enqueued]));
    FATE.with(|fate| *fate.borrow_mut() = Some(vec![offline()]));
    HOLD_FATE.set(true);
    AHEAD_MS.set(60_000);
    open_album(&mut dom, "Another Album");
    assert_eq!((boxes(&dom), FATE_ASKED.get()), (1, 1));
    HOLD_FATE.set(false);
    wake();
    crate::settle(&mut dom);
    assert_eq!((boxes(&dom), FATE_ASKED.get()), (3, 2));
}

#[tokio::test]
async fn an_open_page_asks_again_when_transfers_changed() {
    let mut dom = queued_one();
    AHEAD_MS.set(60_000);
    FATE.with(|fate| *fate.borrow_mut() = Some(vec![SentFileState::Queued]));
    open_album(&mut dom, "Another Album");
    assert_eq!((boxes(&dom), FATE_ASKED.get()), (2, 1));
    FATE.with(|fate| *fate.borrow_mut() = Some(vec![offline()]));
    let looks_at = |dom: &mut VirtualDom, ms| {
        AHEAD_MS.set(ms);
        looks(dom);
        (boxes(dom), FATE_ASKED.get())
    };
    assert_eq!(looks_at(&mut dom, 200_000), (2, 1), "nothing changed");
    CHANGES.set(CHANGES.get() + 1);
    assert_eq!(looks_at(&mut dom, 201_000), (3, 2));
}

#[tokio::test]
async fn a_song_that_is_being_sent_cannot_be_taken_on_another_page() {
    let mut dom = page(false);
    open_album(&mut dom, "Driftwood Codes");
    with_pick(&mut dom, |pick| {
        pick.toggle_song(RUST_AND_SALT);
        pick.download();
        pick.close();
    });
    sent();
    open_album(&mut dom, "Another Album");
    assert_eq!(boxes(&dom), 2);
    assert!(texts(&dom).iter().any(|text| text == "Starting…"));
    with_pick(&mut dom, |pick| {
        pick.toggle_all(SOULSEEK_CARD);
        pick.download();
    });
    let others = files("prism", &["Tidal Memory", "Lighthouse Arithmetic"]);
    assert_eq!(sent(), [("in slskd".to_string(), others)]);
}

#[tokio::test]
async fn the_next_listener_knows_nothing_of_the_one_before() {
    let mut dom = queued_one();
    open_album(&mut dom, "Another Album");
    assert_eq!(boxes(&dom), 2);
    with_pick(&mut dom, |pick| {
        pick.toggle_all(SOULSEEK_CARD);
        pick.download();
    });
    dom.in_scope(ScopeId::ROOT, || session().forget());
    crate::settle(&mut dom);
    assert_eq!(texts(&dom), Vec::<String>::new());
    messages();
    open_album(&mut dom, "Driftwood Codes");
    answer(&mut dom, Ok(vec![EnqueueStatus::Enqueued; 2]));
    assert_eq!((boxes(&dom), messages()), (3, vec![]));
}

#[tokio::test]
async fn a_song_queued_on_its_own_page_is_not_missing_on_the_album_page() {
    let mut dom = needs_a_source("Driftwood Codes");
    open_album(&mut dom, "Rust and Salt");
    let archive = "archive::driftwood-codes/Rust and Salt.flac::driftwood-codes";
    with_pick(&mut dom, |pick| {
        pick.toggle_song(archive);
        pick.download();
    });
    answer(&mut dom, Ok(vec![EnqueueStatus::Enqueued]));
    let one = files("driftwood-codes", &["Rust and Salt"]);
    assert_eq!(sent(), [("in archive".to_string(), one)]);
    let said: Vec<String> = messages().into_iter().map(|message| message.text).collect();
    assert_eq!(said, ["Queued 1 track for download"]);

    open_album(&mut dom, "Driftwood Codes");
    assert_eq!((boxes(&dom), bar(&dom)), (0, vec!["Download".to_string()]));
    with_pick(&mut dom, |pick| {
        pick.choose_other_source();
        pick.download();
    });
    assert_eq!(sent(), []);
    assert_eq!(messages(), []);
}

#[tokio::test]
async fn a_direct_search_and_an_album_page_know_of_each_other() {
    let mut dom = needs_a_source("Driftwood Codes");
    let beside = search_directly(&mut dom, "Rust and Salt");
    with(beside, &mut dom, |direct| {
        for card in [SOULSEEK_CARD, "archive::driftwood-codes::Driftwood Codes"] {
            direct.toggle_all(card);
        }
        direct.download();
    });
    let sent = sent();
    assert_eq!(sent.len(), 1, "only the missing one: {sent:?}");
    answer(&mut dom, Ok(vec![EnqueueStatus::Enqueued]));
    assert_eq!((boxes(&dom), bar(&dom)), (0, vec!["Download".to_string()]));
}

#[tokio::test]
async fn a_page_that_is_opened_again_asks_for_the_folder_again() {
    let mut dom = page(false);
    FOLDER.set(false);
    open_album(&mut dom, "Driftwood Codes");
    with_pick(&mut dom, |pick| pick.toggle_all(SOULSEEK_CARD));
    assert!(html(&dom).contains("aria-disabled=true"));
    // The listener makes one elsewhere, and comes back in one way or the other.
    let comes_back: [fn(&mut VirtualDom); 3] = [
        |dom| {
            put_in_front(dom, false);
            put_in_front(dom, true);
        },
        |dom| {
            with_pick(dom, |pick| pick.close());
            open_album(dom, "Driftwood Codes");
        },
        |dom| with_pick(dom, |pick| pick.search_again()),
    ];
    let is_missing = |dom: &mut VirtualDom| {
        let view = with_pick(dom, |pick| pick.view()).unwrap();
        matches!(
            view.bar,
            PickBar::Choose {
                folder_missing: true,
                ..
            }
        )
    };
    for comes_back in comes_back {
        for has_folder in [true, false] {
            FOLDER.set(has_folder);
            comes_back(&mut dom);
            assert_eq!(is_missing(&mut dom), !has_folder);
        }
    }
}

/// The services with a source on the page.
fn services(dom: &mut VirtualDom) -> Vec<String> {
    let view = with_pick(dom, |pick| pick.view()).unwrap();
    view.cards
        .into_iter()
        .map(|card| card.service.name)
        .collect()
}

#[tokio::test]
async fn sources_that_are_shown_already_leave_a_running_search_alone() {
    let mut dom = page(false);
    let choose = |pick: PickHandle| {
        let found = vec![group(YOUTUBE, "found", 0.8)];
        pick.open_found("s1", found, album("Driftwood Codes"));
    };
    with_pick(&mut dom, choose);
    HOLD_SEARCHES.set(true);
    with_pick(&mut dom, |pick| pick.search_again());
    with_pick(&mut dom, |pick| pick.close());
    with_pick(&mut dom, choose);
    HOLD_SEARCHES.set(false);
    wake();
    crate::settle(&mut dom);
    let view = with_pick(&mut dom, |pick| pick.view()).unwrap();
    assert!(!view.searching, "a page never searches for ever");
    let found = services(&mut dom);
    assert!(found.contains(&"Soulseek".to_string()), "{found:?}");
}

#[tokio::test]
async fn a_folder_that_mixes_flac_and_mp3_names_both() {
    let mut dom = page(false);
    let mut mixed = group(SOULSEEK, "prism", 0.9);
    mixed.items[1].facts.extension = Some("mp3".into());
    with_pick(&mut dom, |pick| {
        pick.open_found("s1", vec![mixed], album("Driftwood Codes"))
    });
    let texts = texts(&dom);
    let names_both = |text: &String| text.contains("FLAC + MP3");
    assert!(texts.iter().any(names_both), "{texts:?}");
}

#[tokio::test]
async fn a_page_opened_for_given_sources_shows_them() {
    let mut dom = page(false);
    let given = |pick: PickHandle, search: &str, service: &str| {
        let found = vec![group(service, "found", 0.8)];
        pick.open_found(search, found, album("Driftwood Codes"));
    };
    HOLD_SEARCHES.set(true);
    open_album(&mut dom, "Driftwood Codes");
    with_pick(&mut dom, |pick| pick.close());
    with_pick(&mut dom, |pick| given(pick, "s1", YOUTUBE));
    assert_eq!(services(&mut dom), ["YouTube Music"]);
    HOLD_SEARCHES.set(false);
    wake();
    crate::settle(&mut dom);
    let after = services(&mut dom);
    assert_eq!(after, ["YouTube Music"], "the search before is over");

    // They are what the page shows already.
    with_pick(&mut dom, |pick| {
        pick.toggle_all("ytdlp::found::Driftwood Codes")
    });
    with_pick(&mut dom, |pick| given(pick, "s1", YOUTUBE));
    assert!(texts(&dom).contains(&"Download (3)".to_string()));
    with_pick(&mut dom, |pick| given(pick, "s2", ARCHIVE));
    assert_eq!(services(&mut dom), ["Internet Archive"]);
}

#[tokio::test]
async fn a_page_with_nothing_in_it_is_searched_for_again() {
    let mut dom = page(false);
    let only_youtube = |dom: &mut VirtualDom| {
        with_pick(dom, |pick| {
            pick.open(album("Driftwood Codes"), vec![YOUTUBE.into()])
        })
    };
    only_youtube(&mut dom);
    let asked = || ASKED.with(|asked| asked.borrow().len());
    assert_eq!((services(&mut dom).len(), asked()), (0, 1));
    with_pick(&mut dom, |pick| pick.close());
    open_album(&mut dom, "Driftwood Codes");
    assert_eq!((services(&mut dom).len(), asked()), (2, 4));
    with_pick(&mut dom, |pick| pick.close());
    open_album(&mut dom, "Driftwood Codes");
    assert_eq!(asked(), 4, "a page with sources comes back as it was");
}

#[tokio::test]
async fn nothing_called_cancel_can_be_pressed_while_songs_are_sent() {
    let mut dom = needs_a_source("Driftwood Codes");
    let cancel = |dom: &VirtualDom| {
        let page = html(dom);
        let button = &page[page.rfind("<button").unwrap()..];
        assert!(button.contains("Cancel"), "{button}");
        button.contains("aria-disabled=true")
    };
    with_pick(&mut dom, |pick| pick.choose_other_source());
    assert!(!cancel(&dom));
    with_pick(&mut dom, |pick| pick.download());
    assert!(cancel(&dom));
    // The arrow in the head leaves.
    with_pick(&mut dom, |pick| pick.leave_other_source());
    assert!(html(&dom).contains("Starting…") && html(&dom).contains(r#"aria-label="Back""#));
}

#[tokio::test]
async fn the_message_of_a_page_goes_when_the_page_comes_into_sight() {
    let shown = || NOTICE.with(|notice| notice.borrow().unwrap());
    let mut dom = page(false);
    open_album(&mut dom, "Driftwood Codes");
    with_pick(&mut dom, |pick| {
        pick.toggle_all(SOULSEEK_CARD);
        pick.download();
    });
    put_in_front(&mut dom, false);
    let queued = EnqueueStatus::Enqueued;
    answer(&mut dom, Ok(vec![queued.clone(), not_shared(), queued]));
    assert!(dom.in_scope(ScopeId::ROOT, || shown().message()).is_some());
    put_in_front(&mut dom, true);
    assert_eq!(dom.in_scope(ScopeId::ROOT, || shown().message()), None);

    // One of another page stays.
    let other = PickMessage {
        text: "Queued".into(),
        all_queued: true,
        detail: None,
        transfers: true,
        choice: None,
        opened_for: Some(album("Another Album")),
    };
    dom.in_scope(ScopeId::ROOT, || shown().show(other));
    put_in_front(&mut dom, false);
    put_in_front(&mut dom, true);
    assert!(dom.in_scope(ScopeId::ROOT, || shown().message()).is_some());
    open_album(&mut dom, "Another Album");
    assert_eq!(dom.in_scope(ScopeId::ROOT, || shown().message()), None);
}

#[tokio::test]
async fn a_song_asked_for_with_its_arrow_has_no_box() {
    let by_its_arrow = || DownloadProgress {
        batch_label: Some("Static Harbor - Rust and Salt".into()),
        ..DownloadProgress::queued("t".into(), "peer".into(), "Rust and Salt.flac".into(), 100)
    };
    LISTED.with_borrow_mut(|rows| rows.push(by_its_arrow()));
    let mut dom = page(false);
    open_album(&mut dom, "Driftwood Codes");
    assert_eq!(boxes(&dom), 2);
    assert!(texts(&dom).iter().any(|text| text == "Already downloading"));
    // It came, or it failed: then the box is there again.
    LISTED.with_borrow_mut(Vec::clear);
    CHANGES.set(CHANGES.get() + 1);
    looks(&mut dom);
    assert_eq!(boxes(&dom), 3);
    LISTED.with_borrow_mut(|rows| rows.push(by_its_arrow()));
    CHANGES.set(CHANGES.get() + 1);
    looks(&mut dom);
    assert_eq!(boxes(&dom), 2, "also while the page is open");
}

#[tokio::test]
async fn transfers_is_read_only_after_it_changed() {
    let mut dom = page(false);
    open_album(&mut dom, "Driftwood Codes");
    with_pick(&mut dom, |pick| {
        pick.toggle_all(SOULSEEK_CARD);
        pick.download();
    });
    answer(&mut dom, Err(None));
    let read_in_two_looks = |dom: &mut VirtualDom| {
        let before = READ.get();
        looks(dom);
        looks(dom);
        READ.get() - before
    };
    read_in_two_looks(&mut dom);
    assert_eq!(read_in_two_looks(&mut dom), 0);
    CHANGES.set(CHANGES.get() + 1);
    assert_eq!(read_in_two_looks(&mut dom), 1);
}

#[tokio::test]
async fn what_holds_a_download_back_is_said_in_words() {
    let whys = [
        (
            PickHeld::OfflineOnly,
            "Offline only is on. Go online first.",
        ),
        (
            PickHeld::NoConnection,
            "No connection to the server. You can download when it is back.",
        ),
    ];
    for (held, why) in whys {
        HELD.set(Some(held));
        let mut dom = opened(false);
        with_pick(&mut dom, |pick| pick.toggle_all(SOULSEEK_CARD));
        assert_eq!(bar(&dom), [why, "Download (3)"]);
        let page = html(&dom);
        let button = &page[page.rfind("<button").unwrap()..];
        assert!(button.contains("aria-disabled=true"), "{button}");
        HELD.set(None);
    }
    HELD.set(Some(PickHeld::NoConnection));
    let dom = sent_all(vec![busy(); 3]);
    assert_eq!(
        bar(&dom)[1],
        format!("The source of these 3 songs is busy. {}", whys[1].1)
    );
    HELD.set(None);
}

/// All the widths a button may need are there from the start, so it never changes.
#[tokio::test]
async fn a_button_of_the_bar_has_room_for_everything_it_may_say() {
    let words_of = |dom: &VirtualDom, first: &str| {
        let page = html(dom);
        let bar = &page[page.find(r#"data-testid="download-bar""#).unwrap()..];
        let button = (bar.split("<button").skip(1))
            .find(|button| button.contains(&format!("{first}</span>")))
            .unwrap_or_else(|| panic!("no {first} in {bar}"));
        let mut words: Vec<String> = (button.split("</span>"))
            .filter_map(|part| part.rsplit_once('>'))
            .map(|(_, text)| text.to_string())
            .filter(|text| !text.is_empty())
            .collect();
        words.sort();
        words
    };
    let mut dom = opened(false);
    let none = words_of(&dom, "Download");
    with_pick(&mut dom, |pick| pick.toggle_all(SOULSEEK_CARD));
    assert_eq!(words_of(&dom, "Download (3)"), none);
    with_pick(&mut dom, |pick| pick.download());
    assert_eq!(words_of(&dom, "Starting…"), none);

    let mut dom = sent_all(vec![busy(), not_shared(), EnqueueStatus::Enqueued]);
    let retry = words_of(&dom, "Retry 1");
    with_pick(&mut dom, |pick| pick.retry());
    assert_eq!(words_of(&dom, "Starting…"), retry);
}
