//! The catalog below the library: what stands there, and what a reader hears of it.

use dioxus::core::Mutation;
use dioxus_ssr::render;
use futures::{channel::oneshot, FutureExt};
use shared::catalog_search::{CatalogAsk, CatalogMiss, CatalogTrouble};
use shared::metadata::UnifiedCatalogSearch;

use super::*;
use crate::components::search::use_catalog_search;
use crate::components::simple::testing::settle_to_vec;

type Answer = Result<CatalogAnswer, CatalogMiss>;
type Ending = fn(&mut CatalogAnswer);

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
    library_has_more: Signal<bool>,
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
        library_has_more: use_signal(|| false),
    };
    use_hook(|| PAGE.set(Some(page)));
    let (songs, albums) = (search.state().read().answer())
        .map(|answer| (answer.found.tracks.clone(), answer.found.albums.clone()))
        .unwrap_or_default();
    rsx! {
        CatalogResults {
            filter: (page.tab)(),
            search,
            waiting: (page.waiting)(),
            library_missed: (page.library_missed)(),
            library_has_more: (page.library_has_more)(),
            songs: songs.into_iter().skip((page.owned)()).collect::<Vec<_>>(),
            albums,
            on_try_sources: |()| {},
            on_settings: |()| {},
            on_tab: move |tab| page.tab.clone().set(tab),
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

/// The first part of an answer, with `pending` still looked up.
fn partly(songs: &[&str], pending: &[CatalogSection]) -> Answer {
    found(songs, &[]).map(|mut answer| {
        answer.found.pending = pending.to_vec();
        answer.found.stage = 1;
        answer
    })
}

fn artist() -> CatalogArtist {
    CatalogArtist {
        id: "deezer:artist:2".into(),
        name: "Low Tide".into(),
        disambiguation: None,
        picture_url: None,
        fan_count: None,
        mbid: None,
        provider: CatalogProvider::Deezer,
    }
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
    answer.found.artists = vec![artist()];
    let heard = reader.answers(Ok(answer)).unwrap();
    assert_eq!(heard, ["Already in your library"]);
    let html = reader.html();
    assert!(html.contains("Show all"), "{html}");
    assert!(!html.contains("nothing else"), "{html}");
}

/// The headings of the kinds and what stands under each, in the order of the page.
fn kinds(reader: &Reader) -> Vec<(String, String)> {
    let html = reader.html();
    let parts = html.split("<h3").skip(1).map(|part| {
        let (heading, rest) = part.split_once("</h3>").unwrap();
        let heading = heading.split_once('>').unwrap().1.to_string();
        (heading, rest.to_string())
    });
    parts.collect()
}

fn names(kinds: &[(String, String)]) -> Vec<&str> {
    kinds.iter().map(|(name, _)| name.as_str()).collect()
}

#[tokio::test]
async fn a_kind_that_could_not_be_asked_says_so_in_its_place_until_it_answers() {
    let mut reader = Reader::new();
    reader.types("tidal");
    reader.answers(found(&["Tidal Memory"], &[CatalogSection::Artists]));
    let line = |reader: &Reader| {
        let kinds = kinds(reader);
        let (name, artists) = kinds.last().unwrap();
        assert!(kinds[0].1.contains(GET), "the song stays");
        let is_missed = name == "Artists" && artists.contains("Artists couldn’t be loaded.");
        is_missed.then(|| artists.contains("aria-busy=true"))
    };
    assert_eq!(line(&reader), Some(false));
    reader.after(|page| page.search.try_again());
    assert_eq!(line(&reader), Some(true));
    reader.after(|page| page.search.try_again());
    let asked = QUESTIONS.with_borrow(|questions| questions.len());
    assert_eq!(asked, 1, "a second press asks nobody");
    reader.answers(found(&["Tidal Memory"], &[]));
    assert_eq!(line(&reader), None);
    assert!(kinds(&reader)[1].1.contains("No artists in the catalog"), "its place stays");
}

#[tokio::test]
async fn try_again_comes_when_no_row_can_come_above_it() {
    use CatalogSection::{Albums, Artists};
    let mut reader = Reader::new();
    reader.types("tidal");
    let mut part = partly(&["Tidal Memory"], &[Artists]).unwrap();
    part.found.unanswered = vec![Albums];
    reader.answers(Ok(part));
    assert!(!reader.html().contains("Try again"), "{}", reader.html());
    let mut answer = found(&["Tidal Memory"], &[Albums]).unwrap();
    answer.found.artists = vec![artist()];
    reader.answers(Ok(answer));
    let last = kinds(&reader);
    assert_eq!(names(&last), ["Tracks", "Artists", "Albums"]);
    assert!(last[2].1.contains("Albums couldn’t be loaded.") && last[2].1.contains("Try again"));
    assert!(!last[2].1.contains("aria-busy=true"));
}

#[tokio::test]
async fn a_kind_that_is_still_looked_up_keeps_its_place_whatever_comes_of_it() {
    use CatalogSection::{Albums, Artists};
    let in_place = ["Tracks", "Artists", "Albums"];
    // What can be tried again stands below all rows.
    let below = ["Tracks", "Albums", "Artists"];
    let ends: [(&str, Ending, [&str; 3]); 3] = [
        ("Low Tide", |answer| answer.found.artists = vec![artist()], in_place),
        ("Artists couldn’t be loaded.", |answer| answer.found.unanswered = vec![Artists], below),
        ("No artists in the catalog", |_| {}, in_place),
    ];
    for (words, end, order) in ends {
        let mut reader = Reader::new();
        reader.types("tidal");
        assert_eq!(reader.answers(partly(&["Tidal Memory"], &[Artists, Albums])).unwrap(), [""; 0]);
        let first = kinds(&reader);
        assert_eq!(names(&first), in_place, "{words}");
        assert!(first[0].1.contains(GET) && first[1].1.contains("animate-pulse"));

        let mut answer = found(&["Tidal Memory"], &[]).unwrap();
        answer.found.albums = vec![album("Driftwood Codes")];
        answer.found.stage = 2;
        end(&mut answer);
        assert_eq!(reader.answers(Ok(answer)).unwrap().len(), 1, "it is heard once, at the end");
        let last = kinds(&reader);
        assert_eq!(names(&last), order, "{words}");
        let of = |kind| &last.iter().find(|(name, _)| name == kind).unwrap().1;
        assert!(of("Artists").contains(words), "{words}: {}", of("Artists"));
        assert!(of("Albums").contains("Driftwood Codes") && !reader.html().contains("animate-pulse"));
        // Another search has only what it found.
        reader.types("salt");
        reader.answers(found(&["Rust and Salt"], &[]));
        assert_eq!(names(&kinds(&reader)), ["Tracks"], "{words}");
    }
}

/// The titles of the rows below each heading.
fn rows_by_heading(reader: &Reader) -> Vec<(String, Vec<String>)> {
    let titles = |part: String| {
        let rows = part.split("aria-label=\"More options for ").skip(1);
        rows.map(|row| row.split('"').next().unwrap().to_string()).collect()
    };
    kinds(reader).into_iter().map(|(name, part)| (name, titles(part))).collect()
}

#[tokio::test]
async fn songs_that_come_late_stand_below_the_albums_under_a_heading_of_their_own() {
    use CatalogSection::Tracks;
    let mut reader = Reader::new();
    let stage = |songs: &[&str], pending: &[CatalogSection]| {
        partly(songs, pending).map(|mut answer| {
            answer.found.albums = vec![album("Driftwood Codes")];
            answer
        })
    };
    reader.types("tidal");
    reader.answers(stage(&["Tidal Memory"], &[Tracks]));
    let shown = rows_by_heading(&reader);
    assert_eq!(shown[0], ("Tracks".to_string(), vec!["Tidal Memory".to_string()]));
    assert_eq!(shown[1], ("Albums".to_string(), vec!["Driftwood Codes".to_string()]));
    assert_eq!(names(&kinds(&reader)), ["Tracks", "Albums", "Tracks"], "and the place for more");
    reader.answers(stage(&["Tidal Memory", "Rust and Salt"], &[]));
    let whole = rows_by_heading(&reader);
    assert_eq!(whole[..2], shown[..2]);
    assert_eq!(whole[2..], [("Tracks".to_string(), vec!["Rust and Salt".to_string()])]);

    reader.after(|mut page| page.tab.set(SearchFilter::Tracks));
    let songs = vec!["Tidal Memory".to_string(), "Rust and Salt".to_string()];
    assert_eq!(rows_by_heading(&reader), [("Tracks".to_string(), songs)]);
    // As before on the way back.
    reader.after(|mut page| page.tab.set(SearchFilter::All));
    assert_eq!(rows_by_heading(&reader), whole);

    reader.after(|mut page| page.owned.set(1));
    let left = [("Albums".to_string(), 1), ("Tracks".to_string(), 1)];
    let shown = rows_by_heading(&reader).into_iter().map(|(name, rows)| (name, rows.len()));
    assert_eq!(shown.collect::<Vec<_>>(), left);
}

fn choirs(count: usize) -> Vec<CatalogArtist> {
    let choir = |at| CatalogArtist {
        id: format!("deezer:artist:{at}"),
        name: format!("Choir {at}."),
        ..artist()
    };
    (0..count).map(choir).collect()
}

/// The artists below each heading of theirs on a narrow page or on a wide one, and whether Show
/// all stands there.
fn artists_on(reader: &Reader, is_wide: bool) -> Vec<(Vec<usize>, bool)> {
    let hidden = if is_wide { "lg:hidden" } else { "max-lg:hidden" };
    let is_there = |element: &str| {
        let tag = element.split('>').next().unwrap();
        !tag.split(['"', ' ']).any(|class| class == hidden)
    };
    let html = reader.html();
    let parts: Vec<&str> = html.split("<h3 id=\"catalog-artists-").collect();
    let mut shown = Vec::new();
    for part in parts.windows(2) {
        let [above, part] = part else { unreachable!() };
        let around = above.rsplit("<div").nth(1).unwrap();
        if !is_there(around) {
            continue;
        }
        let part = part.split("<h3").next().unwrap();
        let buttons = part.split("<button").skip(1).filter(|button| is_there(button));
        let mut artists = Vec::new();
        let mut leads_to_all = false;
        for button in buttons {
            match button.split_once("Choir ") {
                Some((_, name)) => artists.push(name.split('.').next().unwrap().parse().unwrap()),
                None => leads_to_all |= button.contains("Show all"),
            }
        }
        shown.push((artists, leads_to_all));
    }
    shown
}

#[tokio::test]
async fn beside_the_other_kinds_stand_the_first_artists_and_the_way_to_all() {
    let first = |count: usize| (0..count).collect::<Vec<_>>();
    for (count, narrow, wide) in [
        (6, (6, false), (6, false)),
        (7, (6, true), (7, false)),
        (8, (6, true), (8, false)),
        (20, (6, true), (8, true)),
    ] {
        let mut reader = Reader::new();
        reader.types("tidal");
        let mut answer = found(&["Tidal Memory"], &[]).unwrap();
        answer.found.artists = choirs(count);
        reader.answers(Ok(answer));
        assert_eq!(artists_on(&reader, false), [(first(narrow.0), narrow.1)], "{count}");
        assert_eq!(artists_on(&reader, true), [(first(wide.0), wide.1)], "{count}");

        reader.after(|mut page| page.tab.set(SearchFilter::Artists));
        for is_wide in [false, true] {
            assert_eq!(artists_on(&reader, is_wide), [(first(count), false)], "{count}");
        }
    }
}

#[tokio::test]
async fn show_all_turns_to_the_artists_with_the_same_words() {
    let mut reader = Reader::new();
    reader.types("tidal");
    let mut answer = found(&["Tidal Memory"], &[]).unwrap();
    answer.found.artists = choirs(20);
    let question = QUESTIONS.with_borrow_mut(|questions| questions.pop().unwrap());
    question.send(Ok(answer)).unwrap();
    let show_all = settle_to_vec(&mut reader.dom).into_iter().find_map(|edit| match edit {
        Mutation::SetAttribute { name: "aria-describedby", id, .. } => Some(id),
        _ => None,
    });
    click(&mut reader.dom, show_all.expect("it says what it shows"));
    reader.listen();
    assert_eq!(names(&kinds(&reader)), ["Artists"]);
    assert_eq!(artists_on(&reader, false), [((0..20).collect(), false)]);
    assert_eq!(QUESTIONS.with_borrow(Vec::len), 0, "nothing is asked again");
}

#[tokio::test]
async fn artists_that_come_late_are_no_more_than_the_first_ones() {
    use CatalogSection::Artists;
    for (first, narrow, wide) in [
        (2, vec![(vec![0, 1], false), (vec![2, 3, 4, 5], true)], vec![(vec![0, 1], false), (vec![2, 3, 4, 5, 6, 7], true)]),
        (6, vec![((0..6).collect(), false), (vec![], true)], vec![((0..6).collect(), false), (vec![6, 7], true)]),
        (7, vec![((0..6).collect(), true)], vec![((0..7).collect(), false), (vec![7], true)]),
        (9, vec![((0..6).collect(), true)], vec![((0..8).collect(), true)]),
    ] {
        let mut reader = Reader::new();
        reader.types("tidal");
        for (count, pending) in [(first, &[Artists][..]), (20, &[])] {
            let mut part = partly(&["Tidal Memory"], pending).unwrap();
            part.found.artists = choirs(count);
            reader.answers(Ok(part));
        }
        assert_eq!(artists_on(&reader, false), narrow, "{first}");
        assert_eq!(artists_on(&reader, true), wide, "{first}");
    }
}

#[tokio::test]
async fn a_tab_whose_kind_is_still_looked_up_waits_for_it() {
    let mut reader = Reader::new();
    reader.after(|mut page| page.tab.set(SearchFilter::Artists));
    reader.types("tidal");
    assert!(reader.html().contains("animate-pulse"), "before the first answer too");
    reader.answers(partly(&["Tidal Memory"], &[CatalogSection::Artists]));
    let html = reader.html();
    assert!(html.contains("animate-pulse") && !html.contains("data-notice-card"), "{html}");
    let heard = reader.answers(found(&["Tidal Memory"], &[])).unwrap();
    assert!(heard[0].starts_with("No artists in the catalog"), "{heard:?}");
    assert!(reader.html().contains("Show all") && reader.html().contains("Try sources"));
}

#[tokio::test]
async fn an_empty_tab_leads_to_what_the_library_shows_under_another() {
    for end in [found(&[], &[]), missed(CatalogTrouble::Failed)] {
        for (tab, offers) in [(SearchFilter::Albums, true), (SearchFilter::All, false)] {
            let mut reader = Reader::new();
            reader.after(|mut page| {
                page.tab.set(tab);
                page.library_has_more.set(true);
            });
            reader.types("tidal");
            reader.answers(end.clone());
            assert_eq!(reader.html().contains("Show all"), offers);
        }
    }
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
