use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::task::{Poll, Waker};

use dioxus::core::ElementId;
use shared::download::{
    DownloadQuery, DownloadableGroup, DownloadableItem, EnqueueStatus, FileFacts, QueuedDownload,
    SearchResult, SearchState,
};
use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};
use shared::source_pick::{SendRequest, SourceSort};

use super::*;

const ARCHIVE: &str = shared::archive::BACKEND_ID;
const SOULSEEK: &str = shared::slskd::BACKEND_ID;
const YOUTUBE: &str = shared::ytdlp::BACKEND_ID;

type Answer = Result<Vec<EnqueueStatus>, Option<Failure>>;

thread_local! {
    static PICK: RefCell<Option<PickHandle>> = const { RefCell::new(None) };
    static MESSAGES: RefCell<Vec<PickMessage>> = const { RefCell::new(Vec::new()) };
    /// What the server was asked to queue: the search, and the files.
    static SENT: RefCell<Vec<(String, Vec<String>)>> = const { RefCell::new(Vec::new()) };
    static ANSWERS: RefCell<VecDeque<Answer>> = const { RefCell::new(VecDeque::new()) };
    static WAITS: RefCell<Vec<Waker>> = const { RefCell::new(Vec::new()) };
    /// Each search that was started, as the service and what it was asked.
    static ASKED: RefCell<Vec<(String, DownloadQuery)>> = const { RefCell::new(Vec::new()) };
    static LOSSY: Cell<bool> = const { Cell::new(true) };
    static FOLDER: Cell<bool> = const { Cell::new(true) };
    static HOLD_SEARCHES: Cell<bool> = const { Cell::new(false) };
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
        services: use_callback(|()| -> Pending<Vec<String>> {
            Box::pin(async { [SOULSEEK, ARCHIVE, YOUTUBE].map(String::from).to_vec() })
        }),
        takes_lossy: use_callback(|()| -> Pending<bool> { Box::pin(async { LOSSY.get() }) }),
        has_folder: use_callback(|()| -> Pending<bool> { Box::pin(async { FOLDER.get() }) }),
        start: use_callback(|query: DownloadQuery| -> Pending<Option<String>> {
            Box::pin(async move {
                let service = query.backend.clone().unwrap();
                ASKED.with(|asked| asked.borrow_mut().push((service.clone(), query)));
                wait_until(|| (!HOLD_SEARCHES.get()).then_some(())).await;
                (service != YOUTUBE).then(|| format!("in {service}"))
            })
        }),
        poll: use_callback(|search_id: String| -> Pending<Option<SearchResult>> {
            Box::pin(async move {
                let found = match search_id.strip_prefix("in ") {
                    Some(SOULSEEK) => group(SOULSEEK, "prism", 0.9),
                    _ => group(ARCHIVE, "driftwood-codes", 0.7),
                };
                Some(SearchResult {
                    search_id,
                    groups: vec![found],
                    has_more: false,
                    state: SearchState::Completed,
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
        transfers: use_callback(|()| Transfers::default()),
    }
}

fn page(stays: bool) -> VirtualDom {
    messages();
    SENT.with(|sent| sent.borrow_mut().clear());
    ANSWERS.with(|answers| answers.borrow_mut().clear());
    ASKED.with(|asked| asked.borrow_mut().clear());
    LOSSY.set(true);
    FOLDER.set(true);
    HOLD_SEARCHES.set(false);
    let mut dom = VirtualDom::new_with_props(
        |stays: bool| {
            let on_message = use_callback(|message| {
                MESSAGES.with(|messages| messages.borrow_mut().push(message));
            });
            let pick = use_source_pick(server(), stays, on_message);
            use_hook(|| PICK.set(Some(pick)));
            rsx! {
                DownloadOptions { pick, embedded: stays, on_view_transfers: |_| {} }
            }
        },
        stays,
    );
    dom.rebuild_in_place();
    dom
}

fn with_pick<T>(dom: &mut VirtualDom, act: impl FnOnce(PickHandle) -> T) -> T {
    let pick = PICK.with(|pick| pick.borrow().unwrap());
    let done = dom.in_scope(ScopeId::ROOT, || act(pick));
    crate::settle(dom);
    done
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

fn texts_in(html: &str) -> Vec<String> {
    (html.split('<').skip(1))
        .filter_map(|part| part.split_once('>'))
        .map(|(_, text)| text.trim().replace("&#62;", ">"))
        .filter(|text| !text.is_empty())
        .collect()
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
        shown[..2],
        ["Choose another source", "For Rust and Salt"],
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
        page.iter().any(|text| text == "No results found"),
        "{page:?}"
    );
    assert!(
        page.iter()
            .any(|text| text.contains("only offer standard quality")),
        "{page:?}"
    );
    assert_eq!(page.last().unwrap(), "Search again");
    assert!(!html(&dom).contains("download-bar"));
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
            },
        );
        dom.rebuild_in_place();
        texts_in(&html(&dom))
    };
    assert_eq!(said("Nothing was queued", false), ["Nothing was queued"]);
    assert_eq!(said("1 queued", true), ["1 queued", "View transfers"]);
}
