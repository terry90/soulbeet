//! The catalog below the library: what stands there, and what a reader hears of it.

use dioxus_ssr::render;
use futures::{channel::oneshot, FutureExt};
use shared::catalog_search::{CatalogAsk, CatalogMiss, CatalogTrouble};
use shared::metadata::UnifiedCatalogSearch;

use super::*;
use crate::components::search::use_catalog_search;

type Answer = Result<CatalogAnswer, CatalogMiss>;

const HEADING: &str = "id=\"catalog-heading\"";

#[derive(Clone, Copy)]
struct Page {
    search: CatalogSearcher<CatalogAnswer>,
    tab: Signal<SearchFilter>,
    /// The library has not answered yet.
    waiting: Signal<bool>,
    /// How many of the songs the library has.
    owned: Signal<usize>,
    library_missed: Signal<bool>,
}

thread_local! {
    static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
    /// Where the answer to each question goes.
    static QUESTIONS: RefCell<Vec<oneshot::Sender<Answer>>> = const { RefCell::new(Vec::new()) };
}

fn page() -> Element {
    use_app();
    let search = use_catalog_search(use_callback(|_: (CatalogAsk, u32)| {
        let (sender, answer) = oneshot::channel();
        QUESTIONS.with_borrow_mut(|questions| questions.push(sender));
        Box::pin(async move { answer.await.expect("an answer") }) as Pending<Answer>
    }));
    let page = Page {
        search,
        tab: use_signal(|| SearchFilter::All),
        waiting: use_signal(|| false),
        owned: use_signal(|| 0),
        library_missed: use_signal(|| false),
    };
    use_hook(|| PAGE.set(Some(page)));
    let songs = (search.state().read().answer())
        .map(|answer| answer.found.tracks.clone())
        .unwrap_or_default();
    rsx! {
        CatalogResults {
            filter: (page.tab)(),
            search,
            waiting: (page.waiting)(),
            library_missed: (page.library_missed)(),
            songs: songs.into_iter().skip((page.owned)()).collect::<Vec<_>>(),
            albums: vec![],
            on_choose_source: |()| {},
            on_settings: |()| {},
            on_show_all: |()| {},
        }
    }
}

struct Reader {
    dom: VirtualDom,
    region: String,
    heard: Vec<String>,
}

impl Reader {
    fn new() -> Self {
        QUESTIONS.take();
        let mut dom = VirtualDom::new(page);
        dom.rebuild_in_place();
        Self {
            dom,
            region: String::new(),
            heard: vec![],
        }
    }

    /// Does `act` and takes down each text that comes into the region a reader listens to.
    fn after(&mut self, act: impl FnOnce(Page)) -> Vec<String> {
        let page = PAGE.with_borrow(|page| page.unwrap());
        self.dom.in_scope(ScopeId::APP, || act(page));
        self.listen()
    }

    fn listen(&mut self) -> Vec<String> {
        const REGION: &str = "<div role=\"status\" class=\"sr-only\" data-says=\"search\">";
        const DOWNLOADS: &str = "role=\"status\" class=\"sr-only\" data-says=\"downloads\"";
        loop {
            self.dom.render_immediate(&mut dioxus::core::NoOpMutations);
            let html = render(&self.dom);
            let (_, region) = html.split_once(REGION).expect("a region from the start on");
            let (says, rest) = region.split_once("</div>").unwrap();
            assert!(
                !rest.replace(DOWNLOADS, "").contains("role=\"status\"")
                    && !html.contains("role=\"alert\""),
                "{html}"
            );
            if says != self.region {
                self.region = says.into();
                self.heard
                    .extend((!says.is_empty()).then(|| says.to_string()));
            }
            if self.dom.wait_for_work().now_or_never().is_none() {
                return std::mem::take(&mut self.heard);
            }
        }
    }

    fn types(&mut self, words: &'static str) -> Vec<String> {
        self.after(|page| page.search.search(words, None, 0))
    }

    /// Answers the last question. None when nobody waits for it any more.
    fn answers(&mut self, answer: Answer) -> Option<Vec<String>> {
        let question = QUESTIONS.with_borrow_mut(|questions| questions.pop().unwrap());
        question.send(answer).is_ok().then(|| self.listen())
    }

    fn html(&self) -> String {
        render(&self.dom)
    }
}

fn found(songs: &[&str], unanswered: &[CatalogSection]) -> Answer {
    let found = UnifiedCatalogSearch {
        query: "tidal".into(),
        provider: CatalogProvider::Deezer,
        fallback_used: false,
        tracks: songs.iter().map(|title| track(title, None)).collect(),
        albums: vec![],
        artists: vec![],
        unanswered: unanswered.to_vec(),
        pending: Vec::new(),
        stage: 0,
    };
    Ok(found.into())
}

fn missed(trouble: CatalogTrouble) -> Answer {
    Err(CatalogMiss::new(trouble))
}

#[tokio::test]
async fn each_end_of_a_search_is_heard_once_and_nothing_while_the_listener_types() {
    use CatalogSection::Albums;
    let two = ["Tidal Memory", "Rust and Salt"];
    let ends = [
        ("Catalog. 2 matches", SearchFilter::All, found(&two, &[])),
        (
            "Catalog. 2 matches. Albums couldn’t be loaded.",
            SearchFilter::All,
            found(&two, &[Albums]),
        ),
        (
            "Couldn’t reach the catalog. ",
            SearchFilter::Albums,
            found(&two, &[Albums]),
        ),
        (
            "No albums in the catalog. ",
            SearchFilter::Albums,
            found(&two, &[]),
        ),
        ("No catalog matches. ", SearchFilter::All, found(&[], &[])),
        (
            "Catalog took too long. ",
            SearchFilter::All,
            missed(CatalogTrouble::TimedOut),
        ),
        (
            "Couldn’t reach the catalog. ",
            SearchFilter::All,
            missed(CatalogTrouble::Failed),
        ),
        (
            "No server connected. ",
            SearchFilter::All,
            missed(CatalogTrouble::NotConnected),
        ),
        (
            "Session expired. Please log in again.",
            SearchFilter::All,
            missed(CatalogTrouble::SignedOut),
        ),
    ];
    for (words, tab, end) in ends {
        let mut reader = Reader::new();
        reader.after(|mut page| page.tab.set(tab));
        for typed in ["t", "ti", "tidal"] {
            assert_eq!(reader.types(typed), [""; 0], "{words}");
        }
        let last = QUESTIONS.with_borrow_mut(|questions| questions.pop().unwrap());
        while let Some(old) = QUESTIONS.with_borrow_mut(Vec::pop) {
            assert!(
                old.send(end.clone()).is_err(),
                "nobody waits for it any more"
            );
        }
        assert_eq!(reader.listen(), [""; 0], "{words}");
        last.send(end.clone()).unwrap();
        let heard = reader.listen();
        assert!(
            matches!(&heard[..], [once] if once.starts_with(words)),
            "{words}: {heard:?}"
        );

        // Typing on ends it, and the next answer is heard again.
        assert_eq!(reader.types("tidal m"), [""; 0], "{words}");
        let next = reader.answers(end).unwrap();
        assert_eq!(next, [heard[0].replace("“tidal”", "“tidal m”")]);
    }
}

#[tokio::test]
async fn a_change_of_the_library_below_an_answer_is_not_heard() {
    let mut reader = Reader::new();
    reader.types("tidal");
    let two = found(&["Tidal Memory", "Rust and Salt"], &[]);
    assert_eq!(reader.answers(two).unwrap(), ["Catalog. 2 matches"]);
    assert_eq!(reader.after(|mut page| page.owned.set(1)), [""; 0]);
    assert!(
        !reader.html().contains(GET),
        "the song stands in the library now"
    );
    for waiting in [true, false] {
        assert_eq!(reader.after(|mut page| page.waiting.set(waiting)), [""; 0]);
    }
    // Another tab is a question of the listener.
    let heard = reader.after(|mut page| page.tab.set(SearchFilter::Tracks));
    assert_eq!(heard, ["Catalog. 1 match"]);
}

#[tokio::test]
async fn trying_again_is_heard_again_and_offline_only_is_left_to_the_page() {
    let mut reader = Reader::new();
    reader.types("tidal");
    let first = reader.answers(missed(CatalogTrouble::Failed)).unwrap();
    assert_eq!(reader.after(|page| page.search.try_again()), [""; 0]);
    assert_eq!(
        reader.answers(missed(CatalogTrouble::Failed)).unwrap(),
        first
    );
    assert_eq!(reader.after(|page| page.search.clear()), [""; 0]);
    reader.types("tidal");
    assert_eq!(
        reader.answers(missed(CatalogTrouble::Offline)).unwrap(),
        [""; 0]
    );
}

#[tokio::test]
async fn the_rows_stay_when_the_larger_catalog_gives_no_answer() {
    let mut reader = Reader::new();
    reader.types("tidal");
    reader.answers(found(&["Tidal Memory"], &[]));
    let html = reader.html();
    assert!(html.contains(HEADING) && html.contains(GET), "{html}");
    assert_eq!(html.matches("Search MusicBrainz").count(), 1, "{html}");
    reader.after(|page| {
        page.search
            .search("tidal", Some(CatalogProvider::Musicbrainz), 0)
    });
    reader.answers(missed(CatalogTrouble::TimedOut));
    let html = reader.html();
    let row = html.find(GET).expect("the song");
    let card = html.rfind("Catalog took too long").expect("the card");
    assert!(row < card && html.contains(HEADING), "{html}");
    assert_eq!(
        html.matches("Search MusicBrainz").count(),
        0,
        "it was just asked: {html}"
    );
}

#[tokio::test]
async fn nothing_is_said_before_the_library_has_answered() {
    let mut reader = Reader::new();
    reader.after(|mut page| page.waiting.set(true));
    reader.types("tidal");
    assert_eq!(
        reader.answers(found(&["Tidal Memory"], &[])).unwrap(),
        [""; 0]
    );
    let html = reader.html();
    assert!(
        html.contains(HEADING) && html.contains("Searching…"),
        "{html}"
    );
    assert!(!html.contains(GET), "{html}");
    assert_eq!(
        reader.after(|mut page| page.waiting.set(false)),
        ["Catalog. 1 match"]
    );
}

#[tokio::test]
async fn what_the_library_has_already_is_not_called_nothing() {
    let mut reader = Reader::new();
    reader.after(|mut page| page.owned.set(1));
    reader.types("tidal");
    let heard = reader.answers(found(&["Tidal Memory"], &[])).unwrap();
    assert!(
        heard[0].starts_with("Already in your library. "),
        "{heard:?}"
    );
    assert!(!reader.html().contains(HEADING));
}

#[tokio::test]
async fn a_tab_with_only_owned_songs_leads_to_the_rest() {
    let mut reader = Reader::new();
    reader.after(|mut page| {
        page.owned.set(1);
        page.tab.set(SearchFilter::Tracks);
    });
    reader.types("tidal");
    let Ok(mut answer) = found(&["Tidal Memory"], &[]) else {
        unreachable!()
    };
    answer.found.artists = vec![CatalogArtist {
        id: "deezer:artist:2".into(),
        name: "Low Tide".into(),
        disambiguation: None,
        picture_url: None,
        fan_count: None,
        mbid: None,
        provider: CatalogProvider::Deezer,
    }];
    let heard = reader.answers(Ok(answer)).unwrap();
    assert_eq!(heard, ["Already in your library"]);
    let html = reader.html();
    assert!(html.contains("Show all"), "{html}");
    assert!(!html.contains("nothing else"), "{html}");
}

#[tokio::test]
async fn a_part_that_could_not_be_asked_is_named_below_the_rows_until_it_answers() {
    let mut reader = Reader::new();
    reader.types("tidal");
    let gap = [CatalogSection::Albums];
    reader.answers(found(&["Tidal Memory"], &gap));
    let line = |reader: &Reader| {
        let html = reader.html();
        let row = html.find(GET).expect("the song stays");
        let line = html.rfind("id=\"catalog-missed\"");
        assert!(line.is_none_or(|line| row < line), "{html}");
        line.map(|line| html[line..].contains("aria-busy=true"))
    };
    assert_eq!(line(&reader), Some(false));
    reader.after(|page| page.search.try_again());
    assert_eq!(line(&reader), Some(true));
    reader.after(|page| page.search.try_again());
    let asked = QUESTIONS.with_borrow(|questions| questions.len());
    assert_eq!(asked, 1, "a second press asks nobody");
    reader.answers(found(&["Tidal Memory"], &[]));
    assert_eq!(line(&reader), None);
}

#[tokio::test]
async fn a_library_that_was_not_searched_is_told_with_the_end() {
    let mut reader = Reader::new();
    reader.after(|mut page| page.library_missed.set(true));
    reader.types("tidal");
    let heard = reader.answers(found(&["Tidal Memory"], &[])).unwrap();
    assert_eq!(
        heard,
        ["Your library couldn’t be searched. Catalog. 1 match"]
    );
}
