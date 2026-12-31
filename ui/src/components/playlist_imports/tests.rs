use std::cell::{Cell, RefCell};

use dioxus::core::ElementId;
use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};
use shared::playlist_import::{ImportJobCandidate, HISTORY_STATES};
use soulbeet_i18n::{Locale, Translator};

use super::*;
use crate::components::downloads::list_that_is::{becomes, use_list_that_is};
use crate::{RowEnd, TransferSection};

fn job(id: &str, state: &str) -> ImportJobSummary {
    ImportJobSummary {
        job_id: id.to_string(),
        batch_id: "pl-batch-1".to_string(),
        artist: "Artist".to_string(),
        title: "Track".to_string(),
        state: state.to_string(),
        error: None,
        failure: None,
        tries_again_at: None,
        candidates: vec![],
    }
}

fn not_found() -> Failure {
    Failure::new(
        FailureCode::SearchNoResults,
        Stage::SourceSearch,
        RetryAdvice::SameSourceLater,
        "raw words of a service",
    )
}

#[test]
fn a_playlist_import_that_runs_again_by_itself_says_when() {
    let t = Translator(Locale::En);
    let mut waits = job("j1", "needs_decision");
    let quiet = import_job_row(t, &waits, false);
    waits.tries_again_at = Some(1_766_320_320);
    let row = import_job_row(t, &waits, false);
    assert!(row.note[0].starts_with("Tries again by itself at "), "{:?}", row.note);
    assert_eq!((row.section, row.main, row.menu), (quiet.section, quiet.main, quiet.menu));
    assert!(import_details(t, &waits).next_try.is_some());
}

#[test]
fn a_playlist_import_is_one_row_of_the_shared_list() {
    use TransferAction::*;
    use TransferSection as Section;

    let t = Translator(Locale::En);
    let row = |state: &str| {
        let mut job = job("j1", state);
        job.error = Some("raw words".into());
        job.failure = Some(not_found());
        import_job_row(t, &job, false)
    };
    for (state, section, main, menu) in [
        (
            "needs_source_choice",
            Section::NeedsSource,
            Some(PickSource),
            vec![Details],
        ),
        (
            "needs_decision",
            Section::NeedsMatch,
            Some(ChooseMatch),
            vec![MatchAgain, CurrentTags, Details],
        ),
        (
            "failed",
            Section::Failed,
            Some(TryAgain),
            vec![Details, RemoveFromList],
        ),
        (
            "cancelled",
            Section::Completed,
            None,
            vec![TryAgain, Details],
        ),
        ("done", Section::Completed, None, vec![]),
    ] {
        let row = row(state);
        assert_eq!(
            (row.section, row.main, row.menu),
            (section, main, menu),
            "{state}"
        );
    }
    // "Clear history" takes exactly what is listed as over.
    for state in HISTORY_STATES {
        assert_eq!(row(state).section, Section::Completed, "{state}");
    }
    for (state, note) in [
        ("queued", "Queued"),
        ("searching", "Searching"),
        ("downloading", "Downloading"),
        ("importing", "Organizing"),
        ("indexing", "Adding to library"),
    ] {
        let row = row(state);
        assert_eq!(row.section, Section::InProgress, "{state}");
        assert_eq!(row.note, [note]);
        assert_eq!(row.end, RowEnd::Working);
    }
}

#[test]
fn why_a_playlist_song_failed_is_plain_on_its_card_and_exact_in_its_details() {
    let t = Translator(Locale::De);
    let mut job = job("j1", "failed");
    job.error = Some("raw words".into());
    // A failure this server does not know the kind of.
    assert_eq!(
        import_job_row(t, &job, false).note,
        [t.downloads_problem_download_failed()]
    );
    assert_eq!(
        import_details(t, &job).results,
        [t.downloads_problem_download_failed(), "raw words"]
    );
    job.failure = Some(not_found());
    let row = import_job_row(t, &job, false);
    assert_eq!(row.note, [t.downloads_problem_not_found()]);
    assert_eq!(
        import_details(t, &job).results,
        [t.downloads_problem_not_found(), "raw words"]
    );
    // One that needs a match reads as on Transfers. The others did not fail.
    for (state, results) in [
        (
            "needs_decision",
            vec![t.downloads_problem_not_added(), "raw words"],
        ),
        ("needs_source_choice", vec!["raw words"]),
    ] {
        let waits = ImportJobSummary {
            state: state.into(),
            ..job.clone()
        };
        assert_eq!(import_details(t, &waits).results, results, "{state}");
    }
    assert!(!row.busy);
    // Only the song that was asked for waits.
    assert!(import_job_row(t, &job, true).busy);
}

#[derive(Default)]
struct Server {
    asked: Vec<String>,
    list: Option<Result<Vec<ImportJobSummary>, String>>,
}

thread_local! {
    static SERVER: RefCell<Server> = RefCell::default();
    static ACCOUNT: RefCell<Option<Signal<&'static str>>> = const { RefCell::new(None) };
    static IS_LEFT: RefCell<Option<Signal<bool>>> = const { RefCell::new(None) };
    static IS_ANOTHER_TAB: RefCell<Option<Signal<bool>>> = const { RefCell::new(None) };
    static LISTS: RefCell<Option<Signal<u32>>> = const { RefCell::new(None) };
    static ANSWERS: Cell<bool> = const { Cell::new(true) };
    static TAKES: Cell<bool> = const { Cell::new(false) };
    static SHOWN: RefCell<Option<PlaylistImports>> = const { RefCell::new(None) };
}

fn asked() -> Vec<String> {
    SERVER.with(|server| std::mem::take(&mut server.borrow_mut().asked))
}

fn serves(list: Result<Vec<ImportJobSummary>, &str>) {
    SERVER.with(|server| server.borrow_mut().list = Some(list.map_err(str::to_string)));
}

/// The server refuses what it is asked for, after a while if it takes its time.
fn request<T: 'static>(what: String, answer: Result<T, String>) -> PlaylistAnswer<T> {
    SERVER.with(|server| server.borrow_mut().asked.push(what));
    Box::pin(async move {
        while !ANSWERS.with(Cell::get) {
            sleep_ms(1).await;
        }
        answer
    })
}

fn refused<T: 'static>(what: String) -> PlaylistAnswer<T> {
    request(what, Err("The server is busy.".to_string()))
}

#[component]
fn Activity(account: &'static str, lists: u32) -> Element {
    let requests = PlaylistRequests {
        list: use_callback(|()| {
            let list = SERVER.with(|server| server.borrow().list.clone());
            request("list".into(), list.expect("a list"))
        }),
        load_choices: use_callback(|job| refused(format!("choices {job}"))),
        import: use_callback(|(job, choice)| {
            let what = format!("import {job} {choice:?}");
            match TAKES.with(Cell::get) {
                true => request(what, Ok(())),
                false => refused(what),
            }
        }),
        pick_source: use_callback(|(job, place)| refused(format!("source {job} {place:?}"))),
        retry: use_callback(|job| refused(format!("retry {job}"))),
        remove: use_callback(|job| refused(format!("remove {job}"))),
        clear: use_callback(|()| refused("clear".into())),
    };
    let imports = use_playlist_imports(Some(account.to_string()), lists, requests);
    SHOWN.with(|shown| shown.replace(Some(imports)));
    let is_another_tab = use_signal(|| false);
    IS_ANOTHER_TAB.with(|slot| slot.replace(Some(is_another_tab)));
    rsx! {
        if !is_another_tab() {
            PlaylistImportsSection {
                imports,
                none: "Nothing here.",
                is_offline: false,
                load_diagnostics: None,
            }
        }
    }
}

fn page() -> VirtualDom {
    page_with_buttons().0
}

fn page_with_buttons() -> (VirtualDom, Vec<ElementId>) {
    asked();
    let mut dom = VirtualDom::new(|| {
        crate::use_notices();
        let account = use_signal(|| "one");
        let is_left = use_signal(|| false);
        let lists = use_signal(|| 1);
        use_list_that_is(Freshness::Live);
        ACCOUNT.with(|slot| slot.replace(Some(account)));
        IS_LEFT.with(|slot| slot.replace(Some(is_left)));
        LISTS.with(|slot| slot.replace(Some(lists)));
        rsx! {
            if !is_left() {
                Activity { account: account(), lists: lists() }
            }
        }
    });
    let mut buttons = crate::listeners(&mut dom, "click");
    // The list comes after the page.
    buttons.extend(crate::settle_and_find(&mut dom, "click"));
    (dom, buttons)
}

fn set<T: 'static>(dom: &mut VirtualDom, slot: Option<Signal<T>>, value: T) {
    let mut signal = slot.expect("a page");
    dom.in_scope(ScopeId::ROOT, || signal.set(value));
    crate::settle(dom);
}

fn badge(dom: &VirtualDom, open_songs: usize, unfinished: usize) -> Option<TabBadge> {
    let imports = SHOWN.with(|shown| shown.borrow().expect("a page"));
    dom.in_scope(ScopeId::ROOT, || {
        imports_tab_badge(open_songs, unfinished, imports)
    })
}

#[tokio::test]
async fn the_badge_counts_the_songs_that_wait_first_and_then_what_is_on_its_way() {
    serves(Ok(vec![]));
    assert_eq!(badge(&page(), 0, 0), None);
    let says = |count, tone| Some(TabBadge { count, tone });
    serves(Ok(vec![job("j1", "downloading"), job("j2", "done")]));
    let dom = page();
    assert_eq!(badge(&dom, 0, 2), says(3, TabBadgeTone::Active));
    serves(Ok(vec![
        job("j1", "needs_source_choice"),
        job("j2", "needs_decision"),
        job("j3", "failed"),
        job("j4", "searching"),
    ]));
    let dom = page();
    assert_eq!(badge(&dom, 6, 1), says(9, TabBadgeTone::Attention));
}

#[tokio::test]
async fn every_button_of_a_playlist_song_asks_for_one_thing() {
    let mut waits = job("j1", "needs_source_choice");
    waits.candidates = vec![ImportJobCandidate {
        candidate_index: 4,
        source: "Slow Harbour".into(),
        label: "Slow Harbour.mp3".into(),
        quality: "MP3 320".into(),
        is_lossy: true,
    }];
    serves(Ok(vec![waits, job("j2", "failed"), job("j3", "done")]));
    let count = page_with_buttons().1.len();
    let press = |nth: usize| {
        let (mut dom, buttons) = page_with_buttons();
        asked();
        let opened = crate::click_and_find(&mut dom, buttons[nth], "click");
        (dom, opened)
    };
    let mut all = Vec::new();
    for nth in 0..count {
        let opened = press(nth).1.len();
        all.extend(asked());
        // What opened on the row is pressed too.
        for inside in 0..opened {
            let (mut dom, opened) = press(nth);
            crate::click(&mut dom, opened[inside]);
            all.extend(asked());
        }
    }
    all.sort();
    all.dedup();
    assert_eq!(
        all,
        [
            "clear",
            "list",
            "remove j2",
            "retry j2",
            "source j1 None",
            "source j1 Some(4)"
        ]
    );
}

#[tokio::test]
async fn a_list_that_was_never_read_does_not_say_that_there_are_no_imports() {
    serves(Err("Could not reach the server."));
    let html = dioxus_ssr::render(&page());
    assert!(html.contains("Could not reach the server."), "{html}");
    assert!(!html.contains("Nothing here."), "{html}");
    serves(Ok(vec![]));
    let html = dioxus_ssr::render(&page());
    assert!(html.contains("Nothing here."), "{html}");
}

#[tokio::test]
async fn the_imports_of_another_account_are_forgotten_at_once() {
    serves(Ok(vec![job("j1", "failed")]));
    let mut dom = page();
    assert!(dioxus_ssr::render(&dom).contains("Track"));
    serves(Err("Could not reach the server."));
    set(&mut dom, ACCOUNT.with(|slot| *slot.borrow()), "two");
    let html = dioxus_ssr::render(&dom);
    assert!(!html.contains("Track"), "{html}");
    assert_eq!(badge(&dom, 0, 0), None);
}

#[tokio::test]
async fn an_answer_that_comes_after_the_page_was_left_changes_nothing() {
    serves(Ok(vec![job("j1", "needs_decision")]));
    let mut dom = page();
    let imports = SHOWN.with(|shown| shown.borrow().expect("a page"));
    ANSWERS.with(|answers| answers.set(false));
    let ended = std::rc::Rc::new(Cell::new(false));
    let end = ended.clone();
    dom.in_scope(ScopeId::ROOT, || {
        let answer = imports.import.call(("j1".into(), ImportChoice::AsIs));
        dioxus::core::spawn_forever(async move {
            end.set(answer.await.is_err());
        })
    });
    crate::settle(&mut dom);
    set(&mut dom, IS_LEFT.with(|slot| *slot.borrow()), true);
    ANSWERS.with(|answers| answers.set(true));
    for _ in 0..50 {
        crate::settle(&mut dom);
        if ended.get() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    panic!("the answer was lost");
}

#[tokio::test]
async fn matching_again_keeps_what_was_typed_for_a_song() {
    TAKES.with(|takes| takes.set(true));
    serves(Ok(vec![job("j1", "needs_decision")]));
    let link = |dom: &VirtualDom, typed: Option<&str>| {
        dom.in_scope(ScopeId::ROOT, || {
            crate::edit_match_draft("j1", |draft| {
                if let Some(typed) = typed {
                    draft.link = typed.to_string();
                }
                draft.link.clone()
            })
        })
    };
    let menu = |nth: usize| {
        let (mut dom, buttons) = page_with_buttons();
        link(&dom, Some("typed"));
        let items = crate::click_and_find(&mut dom, *buttons.get(nth)?, "click");
        Some((dom, items))
    };
    let mut dom = (0..)
        .map_while(|nth| menu(nth).map(|(_, items)| (nth, items.len())))
        .flat_map(|(nth, count)| (0..count).map(move |item| (nth, item)))
        .find_map(|(nth, item)| {
            let (mut dom, items) = menu(nth)?;
            asked();
            crate::click(&mut dom, *items.get(item)?);
            asked()
                .contains(&"import j1 Auto".to_string())
                .then_some(dom)
        })
        .expect("a menu that looks again");
    let mut list = SHOWN.with(|shown| shown.borrow().expect("a page")).list;
    for state in ["importing", "needs_decision"] {
        serves(Ok(vec![job("j1", state)]));
        dom.in_scope(ScopeId::ROOT, || list.restart());
        crate::settle(&mut dom);
    }
    assert_eq!(link(&dom, None), "typed");
}

#[tokio::test]
async fn what_ended_while_the_page_slept_is_right_once_the_connection_is_back() {
    const WAITS: &str = "Checking transfers…";
    serves(Ok(vec![job("j1", "downloading"), job("j2", "failed")]));
    let mut dom = page();
    becomes(&mut dom, Freshness::Stale);
    assert_eq!(asked(), ["list"]);

    // The song ended, and its list takes a while to come.
    serves(Ok(vec![job("j1", "done"), job("j2", "failed")]));
    ANSWERS.with(|answers| answers.set(false));
    set(&mut dom, LISTS.with(|slot| *slot.borrow()), 2);
    becomes(&mut dom, Freshness::Live);
    assert_eq!(asked(), ["list"]);
    let html = dioxus_ssr::render(&dom);
    assert!(
        html.contains("Downloading") && html.contains(WAITS),
        "{html}"
    );

    ANSWERS.with(|answers| answers.set(true));
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    crate::settle(&mut dom);
    let html = dioxus_ssr::render(&dom);
    assert!(html.contains("Completed"), "{html}");
    assert!(
        !html.contains("Downloading") && !html.contains(WAITS),
        "{html}"
    );
    assert_eq!(asked(), [""; 0]);
}

#[tokio::test]
async fn the_first_list_loads_the_imports_again_only_when_it_came_late() {
    serves(Ok(vec![job("j1", "failed")]));
    for (first, loads) in [(Freshness::Asking, 0), (Freshness::Unanswered, 1)] {
        let mut dom = page();
        set(&mut dom, LISTS.with(|slot| *slot.borrow()), 0);
        becomes(&mut dom, first);
        asked();
        set(&mut dom, LISTS.with(|slot| *slot.borrow()), 1);
        becomes(&mut dom, Freshness::Live);
        assert_eq!(asked().len(), loads, "{first:?}");
    }
}

#[tokio::test]
async fn details_are_closed_once_another_tab_is_opened() {
    serves(Ok(vec![job("j1", "failed")]));
    let mut dom = page();
    let imports = SHOWN.with(|shown| shown.borrow().expect("a page"));
    let details = ("j1".to_string(), TransferAction::Details);
    dom.in_scope(ScopeId::ROOT, || imports.on_action.call(details));
    crate::settle(&mut dom);
    assert!(dioxus_ssr::render(&dom).contains("role=\"dialog\""));
    let tab = IS_ANOTHER_TAB.with(|slot| *slot.borrow());
    set(&mut dom, tab, true);
    set(&mut dom, tab, false);
    let html = dioxus_ssr::render(&dom);
    assert!(html.contains("Track") && !html.contains("role=\"dialog\""), "{html}");
}
