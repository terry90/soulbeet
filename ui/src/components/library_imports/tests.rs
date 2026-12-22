use std::cell::RefCell;

use dioxus::core::ElementId;
use shared::download::{MatchChoices, MatchKind};
use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};
use shared::import_card::{ImportSong, OpenSongs, Sent};
use shared::library_import::{
    LibraryImportBatch, LibraryImportItem, LibraryImportItemStatus as ItemStatus,
    LibraryImportMode, LibraryImportOrigin,
};
use shared::matching::{ImportWay, MatchDraft};

use super::*;

thread_local! {
    static ASKED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn ask(what: String) {
    ASKED.with(|asked| asked.borrow_mut().push(what));
}

fn asked() -> Vec<String> {
    ASKED.with(|asked| std::mem::take(&mut *asked.borrow_mut()))
}

/// The server refuses everything.
fn request(what: String) -> Request {
    ask(what);
    Box::pin(async { Err("The server is busy.".to_string()) })
}

fn batch(id: &str, status: Status) -> LibraryImportBatch {
    LibraryImportBatch {
        id: id.into(),
        user_id: "u1".into(),
        target_folder_id: "f1".into(),
        target_path: "/music/library".into(),
        source_path: format!("/music/{id}"),
        mode: LibraryImportMode::TagAndOrganize,
        status,
        total_units: 3_000,
        total_files: 30_000,
        completed_units: 1_500,
        imported_units: 1_204,
        needs_decision_units: 0,
        skipped_units: 2,
        failed_units: 0,
        already_indexed_files: 7,
        origin: LibraryImportOrigin::Ui,
        error: None,
        created_at: "2026-12-22 09:41:00".into(),
        updated_at: "2026-12-22 09:41:00".into(),
        finished_at: None,
    }
}

fn import(status: Status) -> ImportCard {
    let batch = batch("Incoming", status);
    ImportCard::new(&batch, std::slice::from_ref(&batch))
}

fn song() -> ImportSong {
    let item = LibraryImportItem {
        id: "song-1".into(),
        batch_id: "Incoming".into(),
        seq: 1,
        source_path: "/music/Incoming/Greenhouse Radio.flac".into(),
        display_name: "Greenhouse Radio.flac".into(),
        is_album_dir: false,
        file_count: 1,
        status: ItemStatus::Failed,
        skip_kind: None,
        failure: Some(Failure::new(
            FailureCode::ImportLookupFailed,
            Stage::Import,
            RetryAdvice::SameSourceLater,
            "beets said no",
        )),
        choices: Some(MatchChoices {
            kind: MatchKind::Track,
            candidates: vec![],
            missing_tags: false,
        }),
        updated_at: "2026-12-22 09:41:00".into(),
    };
    ImportSong::new(&item, LibraryImportMode::TagAndOrganize)
}

/// An import with failed songs, of which the second is shown.
fn with_failed(needs_match: u64, failed: u64) -> ImportCard {
    ImportCard {
        open: Some(OpenSongs {
            kind: OpenKind::Failed,
            needs_match,
            failed,
            song: Some(song()),
            place: 2,
            is_turning: false,
            load_refused: None,
        }),
        ..import(Status::Running)
    }
}

fn view(cards: Vec<ImportCard>) -> ImportsView {
    ImportsView {
        load: ImportsLoad::Known,
        cards,
        ..ImportsView::default()
    }
}

/// The page with these imports, whose handlers write down what they are asked.
fn page(view: ImportsView) -> VirtualDom {
    asked();
    VirtualDom::new_with_props(
        |view: ImportsView| {
            let handlers = ImportHandlers {
                refresh: use_callback(|()| ask("refresh".into())),
                control: use_callback(|(id, control): (String, ImportControl)| {
                    request(format!("{control:?} {id}"))
                }),
                import: use_callback(|(id, song, choice): (String, String, ImportChoice)| {
                    request(format!("import {id} {song} {choice:?}"))
                }),
                remove: use_callback(|(id, song): (String, String)| {
                    request(format!("remove {id} {song}"))
                }),
                show_kind: use_callback(|(_, kind): (String, OpenKind)| ask(format!("{kind:?}"))),
                turn: use_callback(|(_, forward): (String, bool)| ask(format!("turn {forward}"))),
                read_again: use_callback(|id: String| ask(format!("read {id}"))),
                clock: use_callback(|()| 0),
            };
            let view = use_signal(|| view);
            rsx! { LibraryImports { view, handlers, on_new: |()| ask("new".into()) } }
        },
        view,
    )
}

fn shown(view: ImportsView) -> String {
    let mut dom = page(view);
    dom.rebuild_in_place();
    dioxus_ssr::render(&dom)
}

/// Every text of `html`, in its order, without the words a button only has the room for.
fn texts(html: &str) -> Vec<&str> {
    (html.split('<').skip(1))
        .filter_map(|part| part.split_once('>'))
        .filter(|(tag, text)| !tag.contains("aria-hidden=\"true\"") && !text.trim().is_empty())
        .map(|(_, text)| text.trim())
        .collect()
}

/// What each thing on the page asks for when it is the first to be pressed.
fn everything_pressed(view: impl Fn() -> ImportsView) -> Vec<String> {
    let count = crate::listeners(&mut page(view()), "click").len();
    let mut all: Vec<String> = (0..count)
        .flat_map(|nth| {
            let mut dom = page(view());
            let target = crate::listeners(&mut dom, "click")[nth];
            crate::click(&mut dom, target);
            asked()
        })
        .collect();
    all.sort();
    all
}

/// Presses what opens the menu with this item, and gives the items of that menu.
fn menu_with(view: impl Fn() -> ImportsView, item: &str) -> (VirtualDom, Vec<ElementId>) {
    let count = crate::listeners(&mut page(view()), "click").len();
    (0..count)
        .find_map(|nth| {
            let mut dom = page(view());
            let target = crate::listeners(&mut dom, "click")[nth];
            let items = crate::click_and_find(&mut dom, target, "click");
            let html = dioxus_ssr::render(&dom);
            let has_item = html.contains("role=\"menu\"") && html.contains(item);
            has_item.then_some((dom, items))
        })
        .unwrap_or_else(|| panic!("no menu has {item}"))
}

#[test]
fn a_card_counts_what_was_imported_skipped_and_there_before_apart() {
    let html = shown(view(vec![import(Status::Running)]));
    let said = texts(&html);
    for text in [
        "Running · 1,500 of 3,000 processed",
        "1,204 imported · 2 skipped · 7 files already in your library",
    ] {
        assert!(said.contains(&text), "{text} in {said:?}");
    }
    let bar = crate::opening_tag(&html, "role=\"progressbar\"");
    assert!(bar.contains("aria-valuenow=\"50\""), "{bar}");
}

#[test]
fn everything_on_a_card_asks_for_one_thing() {
    let pressed = everything_pressed(|| view(vec![with_failed(1, 3)]));
    assert_eq!(
        pressed,
        [
            "Failed",
            "NeedsMatch",
            "Pause Incoming",
            "import Incoming song-1 Auto",
            "new",
            "refresh",
            "turn false",
            "turn true",
        ]
    );
}

#[test]
fn what_is_old_can_be_looked_at_but_nothing_is_changed() {
    let old = || ImportsView {
        is_held: true,
        is_offline: true,
        ..view(vec![with_failed(1, 3)])
    };
    assert_eq!(
        everything_pressed(old),
        ["Failed", "NeedsMatch", "turn false", "turn true"]
    );
    for item in ["Remove from list", "Cancel remaining import…"] {
        let (mut dom, items) = menu_with(old, item);
        for item in items {
            crate::click(&mut dom, item);
        }
        assert_eq!(asked(), Vec::<String>::new(), "{item}");
    }
    let html = shown(old());
    assert!(html.contains("Last update · 1,500 of 3,000"), "{html}");
}

#[test]
fn a_new_import_can_be_started_before_the_list_is_there_but_not_without_a_connection() {
    let of = |load: ImportsLoad, is_offline: bool| {
        everything_pressed(|| ImportsView {
            load,
            is_held: true,
            is_offline,
            ..ImportsView::default()
        })
    };
    assert_eq!(of(ImportsLoad::Loading, false), ["new"]);
    assert_eq!(of(ImportsLoad::Loading, true), Vec::<String>::new());
    assert_eq!(of(ImportsLoad::Known, false), Vec::<String>::new());
}

#[test]
fn a_song_that_was_sent_is_not_sent_again() {
    let sent = |sent| {
        move || {
            let mut card = with_failed(0, 1);
            let song = (card.open.as_mut()).and_then(|open| open.song.as_mut());
            song.unwrap().sent = Some(sent);
            view(vec![card])
        }
    };
    for sent in [sent(Sent::Import), sent(Sent::Remove)] {
        let pressed = everything_pressed(sent);
        assert!(
            !pressed.iter().any(|asked| asked.contains("song-1")),
            "{pressed:?}"
        );
    }
}

#[test]
fn a_song_leaves_the_list_from_its_menu_and_nothing_there_deletes_files() {
    let (mut dom, items) = menu_with(|| view(vec![with_failed(0, 1)]), "Remove from list");
    let html = dioxus_ssr::render(&dom);
    let menu = &html[html.find("role=\"menu\"").unwrap()..];
    assert!(
        !menu.contains("Discard") && !menu.contains("elete"),
        "{menu}"
    );
    crate::click(&mut dom, *items.last().unwrap());
    assert_eq!(asked(), ["remove Incoming song-1"]);
    let html = dioxus_ssr::render(&dom);
    assert!(html.contains("The server is busy."), "{html}");
}

// The countdown needs a timer.
#[tokio::test]
async fn a_song_that_has_to_wait_can_be_imported_another_way_at_once() {
    let waits = || {
        let mut card = with_failed(0, 1);
        let song = (card.open.as_mut()).and_then(|open| open.song.as_mut());
        song.unwrap().ready_at = Some(40_000);
        view(vec![card])
    };
    let (mut dom, items) = menu_with(waits, "Remove from list");
    assert!(dioxus_ssr::render(&dom).contains("Try again in 40"));
    crate::click(&mut dom, items[items.len() - 4]);
    let html = dioxus_ssr::render(&dom);
    assert!(html.contains("Import with this link"), "{html}");
    assert!(texts(&html).contains(&"Hide matches"), "{html}");
}

#[test]
fn why_a_song_stays_stands_on_its_row_and_not_at_a_way_to_import_it() {
    let shows = || view(vec![with_failed(0, 1)]);
    let nth = |what: &str| {
        let count = crate::listeners(&mut page(shows()), "click").len();
        let nth = (0..count).find(|nth| {
            let mut dom = page(shows());
            let target = crate::listeners(&mut dom, "click")[*nth];
            crate::click(&mut dom, target);
            dioxus_ssr::render(&dom).contains(what)
        });
        nth.unwrap_or_else(|| panic!("nothing opens {what}"))
    };
    let menu = nth("Remove from list");
    let mut dom = page(shows());
    let menu = crate::listeners(&mut dom, "click")[menu];
    let items = crate::click_and_find(&mut dom, menu, "click");
    crate::click(&mut dom, items[items.len() - 4]);
    let refused = |draft: &mut MatchDraft| draft.asked = Some(ImportWay::Link);
    dom.in_scope(ScopeId::ROOT, || crate::edit_match_draft("song-1", refused));
    let items = crate::click_and_find(&mut dom, menu, "click");
    crate::click(&mut dom, *items.last().unwrap());
    assert_eq!(asked(), ["remove Incoming song-1"]);
    let html = dioxus_ssr::render(&dom);
    let at = |what: &str| {
        html.find(what)
            .unwrap_or_else(|| panic!("{what} in {html}"))
    };
    assert!(at("The server is busy.") < at("Import with this link"));
}

#[test]
fn what_is_left_of_an_import_is_cancelled_only_after_a_question() {
    let running = || view(vec![import(Status::Running)]);
    let (mut dom, items) = menu_with(running, "Cancel remaining import…");
    let answers = crate::click_and_find(&mut dom, *items.last().unwrap(), "click");
    assert_eq!(asked(), Vec::<String>::new());
    let html = dioxus_ssr::render(&dom);
    let question = &html[html.find("Cancel remaining import from Incoming?").unwrap()..];
    let (keep, stop) = (
        question.find(">Keep importing<").unwrap(),
        question.find(">Cancel remaining import<").unwrap(),
    );
    assert!(keep < stop, "{question}");
    assert!(question.contains("No files are deleted."), "{question}");
    crate::click(&mut dom, *answers.last().unwrap());
    assert_eq!(asked(), ["Cancel Incoming"]);

    let over = shown(view(vec![import(Status::Completed)]));
    assert!(!over.contains("aria-label=\"Pause"), "{over}");
}

#[test]
fn one_kind_is_a_heading_and_two_are_a_switch_with_their_numbers() {
    let html = shown(view(vec![with_failed(0, 3)]));
    assert!(!html.contains("role=\"tab\""), "{html}");
    assert!(texts(&html).contains(&"2 of 3"), "{html}");

    let html = shown(view(vec![with_failed(1, 3)]));
    let other = crate::opening_tag(&html, "Needs a match, 1, Incoming");
    assert!(other.contains("aria-selected=\"false\""), "{other}");
    let current = crate::opening_tag(&html, "Failed, 3, Incoming");
    assert!(current.contains("aria-selected=\"true\""), "{current}");
    assert!(current.contains("aria-controls"), "{current}");
}

#[test]
fn the_width_of_the_page_is_not_mistaken_for_the_size_of_what_is_in_it() {
    let imports = || view(vec![with_failed(1, 3)]);
    let count = crate::listeners(&mut page(imports()), "resize").len();
    assert!(count > 1);
    // The page is seen once it knows how wide it is.
    let is_seen_after = |nth: usize| {
        let mut dom = page(imports());
        let measured = crate::listeners(&mut dom, "resize")[nth];
        crate::resize(&mut dom, measured, 90.0);
        let html = dioxus_ssr::render(&dom);
        !crate::opening_tag(&html, "aria-label=\"Library imports\"").contains("invisible")
    };
    assert_eq!((0..count).filter(|&nth| is_seen_after(nth)).count(), 1);
}

#[test]
fn a_long_list_starts_with_the_newest_and_all_that_is_not_over() {
    let mut batches: Vec<_> = (0..40)
        .map(|nth| batch(&format!("import-{nth}"), Status::Completed))
        .collect();
    batches[30].status = Status::Paused;
    let cards = (batches.iter()).map(|batch| ImportCard::new(batch, &batches));
    let html = shown(view(cards.collect()));
    assert_eq!(html.matches("<article").count(), 6, "{html}");
    assert!(html.contains("import-30"), "{html}");
    assert!(html.contains("Show all 40 imports"), "{html}");
}

#[test]
fn a_list_that_is_not_there_says_why() {
    let of = |load| {
        shown(ImportsView {
            load,
            ..ImportsView::default()
        })
    };
    let loading = of(ImportsLoad::Loading);
    assert!(loading.contains("Loading library imports…"), "{loading}");
    let empty = of(ImportsLoad::Known);
    assert!(empty.contains("No library imports yet."), "{empty}");
    let failed = of(ImportsLoad::Failed(ImportRefusal::NoAnswer));
    assert!(failed.contains("role=\"alert\""), "{failed}");
    assert!(texts(&failed).contains(&"Try again"), "{failed}");
}
