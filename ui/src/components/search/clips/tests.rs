use std::cell::RefCell;

use dioxus::core::ElementId;
use dioxus_ssr::render;
use futures::channel::oneshot;
use shared::clips::{ClipAddress, ClipAnswer, ClipAsk, ClipOf, ClipReport, ClipState};
use soulbeet_i18n::{use_provide_i18n, Locale};

use super::*;
use crate::components::search::Pending;
use crate::components::simple::testing::{
    click, come_into_view, leave_view, listening_now, opening_tag, settle,
};
use crate::{use_clip_host, use_transfers_link_provider, Attempt, ClipPlayer, PlayerContext, PlayerState};

type Answer = oneshot::Sender<Option<ClipAnswer>>;

thread_local! {
    static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
    static ASKED: RefCell<Vec<(ClipAsk, Answer)>> = const { RefCell::new(Vec::new()) };
    static TOLD: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// Catalog key, title, and whether the library has it.
type Row = (Option<&'static str>, &'static str, bool);

#[derive(Clone, Copy)]
struct Page {
    host: ClipHost,
    player: PlayerContext,
    rows: Signal<Vec<Row>>,
    words: Signal<Option<&'static str>>,
    is_shown: Signal<bool>,
    freshness: Signal<Freshness>,
    is_offered: Signal<bool>,
    locale: Signal<Locale>,
    /// The numbers of the pages over the results.
    open: Signal<Vec<u64>>,
    /// How many rows the first list has. The others stand in a list below.
    first: Signal<usize>,
}

fn app() -> Element {
    let state = use_signal(PlayerState::default);
    let (pos, dur) = (use_signal(|| 0.0), use_signal(|| 0.0));
    let offline = use_memo(move || state.read().offline_only);
    let player = use_hook(|| PlayerContext::new(state, pos, dur, offline, Callback::new(|_| {})));
    let tell = |what: String| TOLD.with_borrow_mut(|told| told.push(what));
    let backend = ClipPlayer {
        start: use_callback(move |(attempt, _): (u64, ClipAddress)| tell(format!("start {attempt}"))),
        sound: use_callback(move |attempt| tell(format!("sound {attempt}"))),
        stop: use_callback(move |attempt| tell(format!("stop {attempt}"))),
    };
    let find = use_callback(|ask| {
        let (sender, answer) = oneshot::channel();
        ASKED.with_borrow_mut(|asked| asked.push((ask, sender)));
        Box::pin(async move { answer.await.ok().flatten() }) as Pending<Option<ClipAnswer>>
    });
    let is_offered = use_signal(|| true);
    let host = use_clip_host(player, backend, move || is_offered.cloned(), Some("FR".into()), find);
    let freshness = use_signal(|| Freshness::Live);
    use_transfers_link_provider(freshness.into(), use_callback(|()| Box::pin(async {}) as Attempt));
    let rows = use_signal(|| vec![(Some("k1"), "One", false), (Some("k2"), "Two", false)]);
    let words = use_signal(|| Some("tidal"));
    let is_shown = use_signal(|| true);
    let locale = use_provide_i18n(Locale::En);
    let open = use_signal(Vec::new);
    let first = use_signal(|| usize::MAX);
    use_hook(|| PAGE.set(Some(Page { host, player, rows, words, is_shown, freshness, is_offered, locale, open, first })));
    use_search_clips(is_shown(), open());
    rsx! {
        for page in [open().last().copied().unwrap_or(0)] {
            Rows { key: "{page}" }
        }
    }
}

#[component]
fn Rows() -> Element {
    let page = PAGE.with_borrow(|page| page.unwrap());
    let words = page.words;
    use_clips(words().is_some(), words().map(str::to_string));
    let mut first: Vec<_> = (page.rows)().into_iter().enumerate().collect();
    let below = first.split_off((page.first)().min(first.len()));
    rsx! {
        for (list, rows) in [first, below].into_iter().enumerate().filter(|(_, rows)| !rows.is_empty()) {
            div { key: "{list}",
                for (at, (key, title, owned)) in rows {
                    RowOf { key: "{at}", clip_key: key.map(str::to_string), title, owned }
                }
            }
        }
    }
}

#[component]
fn RowOf(clip_key: Option<String>, title: String, owned: bool) -> Element {
    let notice = use_clip_notice(&clip_key);
    rsx! {
        ClipPlace { clip_key, title, owned }
        if let Some(notice) = notice {
            p { "{notice}" }
        }
    }
}

struct App {
    dom: VirtualDom,
    page: Page,
}

impl App {
    fn new() -> Self {
        monotonic_ms();
        ASKED.take();
        TOLD.take();
        let mut dom = VirtualDom::new(app);
        dom.rebuild_in_place();
        settle(&mut dom);
        let page = PAGE.with_borrow(|page| page.unwrap());
        Self { dom, page }
    }

    /// Both rows can be seen, One has a clip of 28 seconds and Two has none.
    async fn answered() -> Self {
        let mut app = Self::new();
        app.sees(&[0, 1]);
        app.wait(401).await;
        app.answer(&[("k1", ready()), ("k2", ClipState::None)]);
        app
    }

    fn act(&mut self, act: impl FnOnce(Page)) {
        let page = self.page;
        self.dom.in_scope(ScopeId::APP, || act(page));
        settle(&mut self.dom);
    }

    fn buttons(&self) -> Vec<ElementId> {
        listening_now(&self.dom, "click")
    }

    fn sees(&mut self, rows: &[usize]) {
        for row in rows {
            let button = self.buttons()[*row];
            come_into_view(&mut self.dom, button);
        }
    }

    async fn wait(&mut self, ms: u64) {
        settle(&mut self.dom);
        tokio::time::advance(std::time::Duration::from_millis(ms)).await;
        settle(&mut self.dom);
    }

    /// Opens a page over the others that lists `rows`, or goes back to those of `rows`.
    fn turn_to(&mut self, open: &[u64], words: Option<&'static str>, rows: &[Row]) {
        self.act(|mut page| {
            page.open.set(open.to_vec());
            page.words.set(words);
            page.rows.set(rows.to_vec());
        });
    }

    /// The keys of the one question that waits.
    fn asks(&self) -> Vec<String> {
        ASKED.with_borrow(|asked| match asked.as_slice() {
            [] => vec![],
            [(ask, _)] => ask.keys.clone(),
            _ => panic!("two at once"),
        })
    }

    fn answer(&mut self, clips: &[(&str, ClipState)]) {
        let clips = clips.iter().map(|(key, state)| ClipOf { key: key.to_string(), state: state.clone() });
        let (_, sender) = ASKED.with_borrow_mut(|asked| asked.remove(0));
        sender.send(Some(ClipAnswer { clips: clips.collect() })).unwrap();
        settle(&mut self.dom);
    }

    fn tap(&mut self, row: usize) -> String {
        let button = self.buttons()[row];
        click(&mut self.dom, button);
        TOLD.take().join(", ")
    }

    /// The name of each button, with a star when it can be pressed.
    fn shown(&self) -> Vec<String> {
        let html = render(&self.dom);
        let tags = html.split("<button ").skip(1).map(|rest| rest.split('>').next().unwrap());
        tags.map(|tag| {
            let name = tag.split("aria-label=\"").nth(1).unwrap().split('"').next().unwrap();
            // A button that is held says so, which "false" and nothing at all do not.
            let star = if tag.contains("aria-disabled=\"true\"") || tag.contains("aria-disabled=true") { "" } else { "*" };
            format!("{star}{name}")
        })
        .collect()
    }

    fn html(&self) -> String {
        render(&self.dom)
    }
}

fn of_another_edition() -> ClipState {
    match ready() {
        ClipState::Ready { address, seconds, .. } => {
            ClipState::Ready { address, seconds, other_edition: Some("Driftwood Codes (Live)".into()) }
        }
        _ => unreachable!(),
    }
}

fn ready() -> ClipState {
    ClipState::Ready { address: ClipAddress::new("https://clips.example.test/1.m4a".into()), seconds: 28, other_edition: None }
}

#[tokio::test(start_paused = true)]
async fn a_button_is_there_from_the_start_and_can_be_pressed_once_a_clip_is_known() {
    let mut app = App::new();
    assert_eq!(app.shown(), ["Preview One", "Preview Two"]);
    assert_eq!(app.tap(0), "", "nothing is known yet");
    app.sees(&[0, 1]);
    app.wait(300).await;
    assert!(app.asks().is_empty(), "the rows may still move");
    app.wait(101).await;
    let ask = ASKED.with_borrow(|asked| asked[0].0.clone());
    assert_eq!(ask.keys, ["k1", "k2"]);
    assert_eq!((ask.region.as_deref(), ask.words.as_deref()), (Some("FR"), Some("tidal")));
    app.answer(&[("k1", ready()), ("k2", ClipState::None)]);
    assert_eq!(app.shown(), ["*Preview One", "No preview for Two"]);
    assert_eq!(app.tap(1), "");
    app.wait(120_000).await;
    assert!(app.asks().is_empty(), "both are known");
}

#[tokio::test(start_paused = true)]
async fn only_rows_that_can_be_seen_are_asked_for() {
    let mut app = App::new();
    app.wait(1_000).await;
    assert!(app.asks().is_empty());
    app.sees(&[1]);
    app.wait(401).await;
    assert_eq!(app.asks(), ["k2"]);
    app.answer(&[]);
    assert_eq!(app.shown(), ["Preview One", "No preview for Two"]);
    let button = app.buttons()[1];
    leave_view(&mut app.dom, button);
    app.sees(&[0]);
    app.wait(401).await;
    assert_eq!(app.asks(), ["k1"]);
}

#[tokio::test(start_paused = true)]
async fn nothing_is_asked_until_the_results_of_the_words_are_there() {
    let mut app = App::new();
    app.act(|mut page| page.words.set(None));
    app.sees(&[0]);
    app.wait(5_000).await;
    assert!(app.asks().is_empty());
    app.act(|mut page| page.words.set(Some("tidal memory")));
    app.wait(401).await;
    assert_eq!(app.asks(), ["k1"]);
}

#[tokio::test(start_paused = true)]
async fn the_button_stops_from_the_tap_on() {
    let mut app = App::answered().await;
    assert_eq!(app.tap(0), "start 1");
    assert_eq!(app.shown()[0], "*Stop preview of One");
    let spins = |app: &App| app.html().contains("animate-spin");
    assert!(!spins(&app), "a quick start shows no activity");
    app.wait(181).await;
    assert!(spins(&app) && app.html().contains("motion-reduce:animate-none"));
    app.act(|page| page.host.report(1, ClipReport::Ready));
    app.act(|page| page.host.report(1, ClipReport::Sounding));
    assert!(!spins(&app));
    let html = app.html();
    assert!(opening_tag(&html, "beet-clip-ring").contains("--beet-clip-duration: 28s"), "{html}");
    TOLD.take();
    assert_eq!(app.tap(0), "stop 1");
    assert_eq!(app.shown(), ["*Preview One", "No preview for Two"]);
    assert!(!app.html().contains("beet-clip-ring"));
}

#[tokio::test(start_paused = true)]
async fn songs_of_the_library_keep_the_place_empty() {
    let mut app = App::new();
    app.act(|mut page| page.rows.set(vec![(Some("k1"), "One", true), (None, "Two", false)]));
    assert_eq!(app.shown(), ["No preview for Two"], "the catalog cannot name it");
    assert!(app.html().contains("<div class=\"shrink-0 w-[44px]\"></div>"));
}

#[tokio::test(start_paused = true)]
async fn there_is_no_button_where_clips_cannot_play() {
    let nothing = |app: &App| !app.html().contains("w-[44px]");
    let mut app = App::answered().await;
    app.act(|mut page| page.is_offered.set(false));
    assert!(nothing(&app), "the server has none, or the page has an older player");
    app.act(|mut page| page.is_offered.set(true));
    assert_eq!(app.shown().len(), 2);
    app.act(|page| page.player.state_signal().write().remote_device_id = Some("kitchen".into()));
    assert!(nothing(&app));

    let alone = || rsx! { ClipPlace { clip_key: Some("k1".to_string()), title: "One", owned: false } };
    let mut dom = VirtualDom::new(alone);
    dom.rebuild_in_place();
    assert!(!render(&dom).contains("w-[44px]"), "an app without a player for clips");
}

#[tokio::test(start_paused = true)]
async fn a_clip_ends_with_its_row() {
    let mut app = App::answered().await;
    app.tap(0);
    app.act(|mut page| page.rows.set(vec![(Some("k9"), "Nine", false)]));
    assert_eq!(TOLD.take(), ["stop 1"], "another song took the place");

    let mut app = App::answered().await;
    app.tap(0);
    app.act(|mut page| page.rows.write()[0].2 = true);
    assert_eq!(TOLD.take(), ["stop 1"], "it is in the library now");

    let mut app = App::answered().await;
    app.tap(0);
    let button = app.buttons()[0];
    leave_view(&mut app.dom, button);
    app.act(|mut page| page.rows.write()[1] = (Some("k3"), "Three", false));
    assert!(TOLD.take().is_empty(), "scrolling and other rows change nothing");
}

#[tokio::test(start_paused = true)]
async fn a_clip_goes_on_while_a_row_of_its_song_is_left() {
    let twice: [Row; 2] = [(Some("k1"), "One", false), (Some("k1"), "One", false)];
    let mut app = App::answered().await;
    app.act(|mut page| page.rows.set(twice.to_vec()));
    app.tap(1);
    app.act(|mut page| page.rows.set(twice[..1].to_vec()));
    assert_eq!(app.shown(), ["*Stop preview of One"]);
    app.act(|mut page| page.rows.set(vec![]));
    assert_eq!(TOLD.take(), ["stop 1"]);

    // Late rows of a kind join the first ones once nothing stands in between.
    let mut app = App::answered().await;
    app.act(|mut page| {
        page.rows.set(vec![(Some("k2"), "Two", false), (Some("k1"), "One", false)]);
        page.first.set(1);
    });
    app.tap(1);
    for first in [usize::MAX, 1, 0] {
        app.act(|mut page| page.first.set(first));
        assert_eq!(app.shown(), ["No preview for Two", "*Stop preview of One"]);
    }
    assert!(TOLD.take().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_clip_ends_with_its_button_when_another_device_is_controlled() {
    let mut app = App::answered().await;
    app.tap(0);
    app.act(|page| page.host.report(1, ClipReport::Ready));
    app.act(|page| page.host.report(1, ClipReport::Sounding));
    TOLD.take();
    app.act(|page| page.player.state_signal().write().remote_device_id = Some("kitchen".into()));
    assert!(app.shown().is_empty());
    assert_eq!(TOLD.take(), ["stop 1"]);
}

#[tokio::test(start_paused = true)]
async fn a_clip_ends_when_sources_are_shown_instead() {
    let mut app = App::answered().await;
    app.tap(0);
    app.act(|mut page| page.is_shown.set(false));
    assert_eq!(TOLD.take(), ["stop 1"]);
    app.act(|mut page| page.is_shown.set(true));
    assert_eq!(app.shown()[0], "*Preview One");
}

#[tokio::test(start_paused = true)]
async fn the_way_back_leads_to_buttons_that_are_ready_and_asks_only_for_the_others() {
    let results: [Row; 3] = [(Some("k1"), "One", false), (Some("k2"), "Two", false), (Some("k3"), "Three", false)];
    let mut app = App::new();
    app.turn_to(&[], Some("tidal"), &results);
    app.sees(&[0, 1]);
    app.wait(401).await;
    app.answer(&[("k1", ready()), ("k2", ClipState::None)]);
    app.sees(&[2]);
    app.wait(401).await;
    assert_eq!(app.asks(), ["k3"]);
    app.tap(0);

    app.turn_to(&[1], Some(""), &[(Some("k1"), "One", false)]);
    assert_eq!(TOLD.take(), ["stop 1"]);
    assert_eq!(app.shown(), ["Preview One"], "another page can have another answer");
    ASKED.take();
    app.sees(&[0]);
    app.wait(401).await;
    app.answer(&[("k1", ready())]);
    app.turn_to(&[1, 2], Some(""), &[(Some("k9"), "Nine", false)]);
    app.turn_to(&[1], Some(""), &[(Some("k1"), "One", false)]);
    assert_eq!(app.shown(), ["*Preview One"]);

    app.turn_to(&[], Some("tidal"), &results);
    assert_eq!(app.shown(), ["*Preview One", "No preview for Two", "Preview Three"]);
    app.sees(&[0, 1, 2]);
    app.wait(401).await;
    assert_eq!(app.asks(), ["k3"], "its answer found nobody");
    app.answer(&[("k3", ready())]);

    // A page that was closed is gone, and other words start anew.
    app.turn_to(&[3], Some(""), &[(Some("k1"), "One", false)]);
    assert_eq!(app.shown(), ["Preview One"]);
    app.turn_to(&[], Some("salt"), &results);
    assert_eq!(app.shown(), ["Preview One", "Preview Two", "Preview Three"]);
}

#[tokio::test(start_paused = true)]
async fn without_a_connection_nothing_can_start() {
    let mut app = App::answered().await;
    app.tap(0);
    app.act(|mut page| page.freshness.set(Freshness::Stale));
    assert_eq!(app.shown(), ["*Stop preview of One", "No preview for Two"]);
    assert_eq!(app.tap(0), "stop 1");
    assert_eq!(app.shown()[0], "Preview One");
    assert_eq!(app.tap(0), "");
    app.act(|mut page| page.freshness.set(Freshness::Live));
    assert_eq!(app.shown()[0], "*Preview One");
    app.act(|page| page.player.state_signal().write().offline_only = true);
    assert_eq!(app.shown()[0], "Preview One");
}

#[tokio::test(start_paused = true)]
async fn a_server_that_says_nothing_is_asked_again_much_later() {
    let mut app = App::new();
    app.sees(&[0]);
    app.wait(401).await;
    app.wait(12_001).await;
    assert_eq!(app.shown()[0], "Preview One", "nobody said that there is none");
    ASKED.take();
    app.wait(29_000).await;
    assert!(app.asks().is_empty());
    app.wait(1_002).await;
    assert_eq!(app.asks(), ["k1"]);
}

#[tokio::test(start_paused = true)]
async fn the_name_of_another_edition_stays_while_its_clip_plays_whatever_the_rows_forget() {
    const LINE: &str = "<p>Other edition: Driftwood Codes (Live)</p>";
    const HINT: &str = " hidden=true>Other edition: Driftwood Codes (Live)<";
    let forget: [fn(Page); 3] = [
        |mut page| page.freshness.set(Freshness::Stale),
        |mut page| page.words.set(Some("tidal memory")),
        |mut page| page.words.set(None),
    ];
    for forget in forget {
        let mut app = App::new();
        app.sees(&[0, 1]);
        app.wait(401).await;
        app.answer(&[("k1", of_another_edition()), ("k2", ready())]);
        assert!(app.html().contains(HINT) && !app.html().contains(LINE));
        app.tap(0);
        let is_told = |app: &App| app.html().contains(LINE) && app.html().contains(HINT);
        assert!(is_told(&app), "from the tap on");
        app.act(|page| page.host.report(1, ClipReport::Ready));
        app.act(|page| page.host.report(1, ClipReport::Sounding));
        app.act(forget);
        let html = app.html();
        assert!(is_told(&app), "{html}");
        assert!(html.contains("--beet-clip-duration: 28s"), "the line around the button goes on: {html}");
        app.act(|page| page.host.report(1, ClipReport::Ended));
        assert!(!app.html().contains(LINE));
    }

    let mut app = App::answered().await;
    app.tap(0);
    assert!(!app.html().contains("Other edition"), "it is of this one");
}

#[tokio::test(start_paused = true)]
async fn only_the_rows_of_the_clip_that_is_on_name_its_edition() {
    const LINE: &str = "<p>Other edition: Driftwood Codes (Live)</p>";
    let mut app = App::new();
    app.act(|mut page| page.rows.set(vec![(Some("k1"), "One", false), (Some("k2"), "Two", false), (Some("k1"), "One", false)]));
    app.sees(&[0, 1, 2]);
    app.wait(401).await;
    app.answer(&[("k1", of_another_edition()), ("k2", ready())]);
    let lines = |app: &App| app.html().matches(LINE).count();

    app.tap(0);
    assert_eq!(lines(&app), 2, "the song is there twice");
    app.tap(1);
    assert_eq!(lines(&app), 0);
    app.tap(2);
    assert_eq!(lines(&app), 2);
    app.act(|mut page| page.locale.set(Locale::De));
    assert_eq!(app.html().matches("<p>Andere Ausgabe: Driftwood Codes (Live)</p>").count(), 2);
    app.act(|page| page.host.report(3, ClipReport::Failed));
    assert!(!app.html().contains("<p>"), "it failed before it was heard");
}
