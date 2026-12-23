use std::cell::{Cell, RefCell};

use dioxus::core::ElementId;
use shared::download::{MatchCandidate, MatchChoices, MatchKind};
use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};
use shared::import_card::{ImportRefusal, ImportSong, OpenSongs, Sent};
use shared::import_list::Solved;
use shared::library_import::{
    LibraryImportBatch, LibraryImportItem, LibraryImportItemStatus as ItemStatus,
    LibraryImportMode, LibraryImportOrigin,
};
use shared::matching::{ImportWay, MatchDraft, MatchKey};
use shared::transfers::{TransferAction, TransferOffer, TransferRefusal};

use super::*;

thread_local! {
    static ASKED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static SHOWN: RefCell<Option<Signal<ImportsView>>> = const { RefCell::new(None) };
    static NEVER_ANSWERS: Cell<bool> = const { Cell::new(false) };
}

/// Changes what the page shows, and runs what that starts.
fn change(dom: &mut VirtualDom, change: impl FnOnce(&mut ImportsView)) {
    let mut view = SHOWN.with(|shown| shown.borrow().expect("a page"));
    dom.in_scope(ScopeId::ROOT, || view.with_mut(change));
    crate::settle(dom);
}

fn ask(what: String) {
    ASKED.with(|asked| asked.borrow_mut().push(what));
}

fn asked() -> Vec<String> {
    ASKED.with(|asked| std::mem::take(&mut *asked.borrow_mut()))
}

/// The server refuses everything, unless it does not answer.
fn request(what: String) -> Answer {
    ask(what);
    match NEVER_ANSWERS.with(Cell::get) {
        true => Box::pin(std::future::pending()),
        false => Box::pin(async { Err("The server is busy.".to_string()) }),
    }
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
    ImportCard::new(&batch)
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
            job: None,
            files: None,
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
            turning: None,
            load_refused: None,
            is_stale: false,
            waits_for_another: false,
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
            SHOWN.with(|shown| shown.replace(Some(view)));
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
    let said = texts(&html);
    assert!(said.contains(&"Last update · 1,500 of 3,000"), "{said:?}");
    // Why stands beside the title of the page, and on what is held back.
    assert!(!said.contains(&"Reconnecting…"), "{said:?}");
    let held: Vec<_> = html
        .split('<')
        .filter(|tag| tag.contains("aria-disabled=true") || tag.contains("aria-disabled=\"true\""))
        .collect();
    assert!(!held.is_empty(), "{html}");
    for button in held {
        assert!(button.contains("title=\"Reconnecting…\""), "{button}");
    }
}

#[test]
fn the_state_of_an_import_has_the_room_of_what_it_says_without_a_connection() {
    let (now, last) = (
        "Running · 1,500 of 3,000 processed",
        "Last update · 1,500 of 3,000",
    );
    for is_held in [false, true] {
        let html = shown(ImportsView {
            is_held,
            is_offline: is_held,
            ..view(vec![import(Status::Running)])
        });
        let (said, hidden) = if is_held { (last, now) } else { (now, last) };
        assert!(texts(&html).contains(&said), "{html}");
        assert!(!texts(&html).contains(&hidden), "{html}");
        let room = |text: &str| crate::opening_tag(&html, &format!(">{text}")).to_string();
        for text in [said, hidden] {
            assert!(room(text).contains("col-start-1 row-start-1"), "{html}");
        }
        assert!(room(hidden).contains("invisible"), "{html}");
    }
    let over = shown(view(vec![import(Status::Completed)]));
    assert!(!over.contains("Last update"), "{over}");
}

#[test]
fn a_list_that_could_not_be_read_again_holds_the_songs_but_not_what_asks_for_it() {
    let old = || ImportsView {
        is_held: true,
        refresh_refused: Some(ImportRefusal::NoAnswer),
        ..view(vec![with_failed(1, 3)])
    };
    assert_eq!(
        everything_pressed(old),
        [
            "Failed",
            "NeedsMatch",
            "new",
            "refresh",
            "turn false",
            "turn true"
        ]
    );
    let html = shown(old());
    let why = "Could not refresh. This is what was known last.";
    assert!(texts(&html).contains(&why), "{html}");
    assert!(!html.contains("Reconnecting"), "{html}");
    let pause = crate::opening_tag(&html, &format!("title=\"{why}\""));
    assert!(pause.contains("aria-disabled=true"), "{pause}");
}

#[test]
fn the_buttons_of_a_song_say_why_they_wait_for_another_one() {
    let waits = || {
        let mut card = with_failed(0, 3);
        card.open.as_mut().unwrap().waits_for_another = true;
        view(vec![card])
    };
    assert_eq!(
        everything_pressed(waits),
        [
            "Pause Incoming",
            "new",
            "refresh",
            "turn false",
            "turn true"
        ]
    );
    let why = "Another song of this import is still on its way.";
    assert!(shown(waits()).contains(&format!("title=\"{why}\"")));

    let cancelled = shown(view(vec![ImportCard {
        asked: Some(ImportControl::Cancel),
        ..import(Status::Running)
    }]));
    let why = "title=\"This import is being cancelled.\"";
    assert!(cancelled.contains(why), "{cancelled}");
}

#[test]
fn songs_that_could_not_be_read_have_a_button_beside_the_song_that_is_there() {
    let of = |is_stale| {
        move || {
            let mut card = with_failed(0, 60);
            let open = card.open.as_mut().unwrap();
            (open.load_refused, open.is_stale) = (Some(ImportRefusal::NoAnswer), is_stale);
            view(vec![card])
        }
    };
    let pressed = everything_pressed(of(false));
    assert!(pressed.contains(&"read Incoming".into()), "{pressed:?}");
    assert!(pressed.contains(&"import Incoming song-1 Auto".into()));
    // One that could not be read again is not what the server has.
    let pressed = everything_pressed(of(true));
    assert!(pressed.contains(&"read Incoming".into()), "{pressed:?}");
    assert!(!pressed.iter().any(|asked| asked.contains("song-1")));
}

#[test]
fn an_arrow_has_one_colour() {
    let html = shown(view(vec![with_failed(0, 2)]));
    let next = crate::opening_tag(&html, "aria-label=\"Next song\"");
    assert!(next.contains("text-beet-text-disabled"), "{next}");
    assert!(!next.contains("text-beet-text-primary"), "{next}");
    let previous = crate::opening_tag(&html, "aria-label=\"Previous song\"");
    assert!(previous.contains("text-beet-text-primary"), "{previous}");
}

/// What is read out about a song that was dealt with.
fn said(dom: &VirtualDom) -> Vec<String> {
    let html = dioxus_ssr::render(dom);
    (texts(&html).into_iter())
        .filter(|text| text.contains(" was imported.") || text.contains(" is off the list."))
        .map(str::to_string)
        .collect()
}

fn solved(nth: u32, is_imported: bool) -> Option<Solved> {
    Some(Solved {
        nth,
        batch: "Incoming".into(),
        item: "song-1".into(),
        title: "Greenhouse Radio".into(),
        is_imported,
    })
}

#[test]
fn a_song_that_was_dealt_with_is_said_once_and_files_that_arrive_never() {
    let mut dom = page(ImportsView {
        solved: solved(3, true),
        ..view(vec![with_failed(0, 3)])
    });
    dom.rebuild_in_place();
    crate::settle(&mut dom);
    assert_eq!(said(&dom), Vec::<String>::new(), "that was told then");
    change(&mut dom, |view| view.solved = solved(4, true));
    assert_eq!(said(&dom), ["Greenhouse Radio was imported. 2 of 3"]);
    for imported in 1_205..1_208 {
        change(&mut dom, |view| view.cards[0].imported = imported);
        assert_eq!(said(&dom), ["Greenhouse Radio was imported. 2 of 3"]);
    }
    // It outlives the card.
    change(&mut dom, |view| {
        view.solved = solved(5, false);
        view.cards.clear();
    });
    assert_eq!(said(&dom), ["Greenhouse Radio is off the list."]);
}

#[test]
fn what_is_read_about_a_song_stays_after_the_song_left() {
    let (mut dom, items) = menu_with(|| view(vec![with_failed(0, 1)]), "Remove from list");
    crate::click(&mut dom, items[items.len() - 2]);
    let details = "/music/Incoming/Greenhouse Radio.flac";
    assert!(dioxus_ssr::render(&dom).contains(details));
    change(&mut dom, |view| view.cards.clear());
    let html = dioxus_ssr::render(&dom);
    assert!(!html.contains("<article"), "{html}");
    assert!(html.contains(details), "{html}");
}

fn found(titles: &[&str]) -> MatchChoices {
    MatchChoices {
        kind: MatchKind::Track,
        candidates: (titles.iter())
            .map(|title| MatchCandidate {
                title: title.to_string(),
                id: format!("id-{title}"),
                data_source: "MusicBrainz".into(),
                artist: "Fern Hollow".into(),
                album: None,
                year: None,
                country: None,
                disambig: None,
                per_mille: 800,
                differs: vec![],
                length_secs: None,
                tracks: None,
            })
            .collect(),
        missing_tags: false,
        job: None,
        files: None,
    }
}

/// The matches of a song are open, and Birch is picked. Also what could be clicked before that.
fn picked() -> (VirtualDom, Vec<ElementId>, MatchKey) {
    let mut card = with_failed(0, 1);
    let first = card.open.as_mut().unwrap().song.as_mut().unwrap();
    first.choices = found(&["Alder", "Birch"]);
    first.offer = TransferOffer {
        main: Some(TransferAction::ChooseMatch),
        menu: vec![TransferAction::MatchAgain, TransferAction::RemoveFromList],
    };
    let shows = || view(vec![card.clone()]);
    let count = crate::listeners(&mut page(shows()), "click").len();
    let opened = (0..count).find_map(|nth| {
        let mut dom = page(shows());
        let targets = crate::listeners(&mut dom, "click");
        crate::click(&mut dom, targets[nth]);
        (dioxus_ssr::render(&dom).contains("Birch")).then_some((dom, targets))
    });
    let (dom, targets) = opened.expect("a picker");
    let key = found(&["Birch"]).candidates[0].key();
    dom.in_scope(ScopeId::ROOT, || {
        crate::edit_match_draft("song-1", |draft| draft.picked = Some(key.clone()));
    });
    (dom, targets, key)
}

/// Another look found these. Gives the page, and what is picked then.
fn looks_again(dom: &mut VirtualDom, titles: &[&str]) -> (String, Option<MatchKey>) {
    change(dom, |view| {
        let song = view.cards[0].open.as_mut().unwrap().song.as_mut().unwrap();
        song.choices = found(titles);
        song.sent = None;
    });
    let picked = dom.in_scope(ScopeId::ROOT, || {
        crate::edit_match_draft("song-1", |draft| draft.picked.clone())
    });
    (dioxus_ssr::render(dom), picked)
}

#[tokio::test]
async fn try_matching_again_leaves_an_open_picker_and_the_pick_in_it() {
    let again = "Try matching again";
    let menu = || {
        (0..picked().1.len())
            .find_map(|nth| {
                let (mut dom, targets, _) = picked();
                let items = crate::click_and_find(&mut dom, targets[nth], "click");
                let html = dioxus_ssr::render(&dom);
                (html.contains("role=\"menu\"") && html.contains(again)).then_some((dom, items))
            })
            .expect("a menu")
    };
    let mut dom = (0..menu().1.len())
        .find_map(|nth| {
            let (mut dom, items) = menu();
            asked();
            crate::click(&mut dom, items[nth]);
            (asked().iter().any(|asked| asked.contains("Auto"))).then_some(dom)
        })
        .expect("it asks for another look");
    // It is on its way.
    change(&mut dom, |view| {
        let song = view.cards[0].open.as_mut().unwrap().song.as_mut().unwrap();
        song.sent = Some(Sent::Import);
    });
    assert!(dioxus_ssr::render(&dom).contains("Birch"));
    let key = found(&["Birch"]).candidates[0].key();
    let (html, picked) = looks_again(&mut dom, &["Cedar", "Birch"]);
    assert!(html.contains("Cedar") && html.contains("Birch"), "{html}");
    assert_eq!(picked, Some(key));
}

#[tokio::test]
async fn an_open_picker_shows_the_matches_of_the_next_look_and_keeps_the_one_picked() {
    let (mut dom, _, key) = picked();
    let (html, picked) = looks_again(&mut dom, &["Cedar", "Birch"]);
    assert!(html.contains("Cedar") && !html.contains("Alder"), "{html}");
    assert_eq!(picked, Some(key));

    let gone = "That release does not fit. Choose another match.";
    assert!(!html.contains(gone), "{html}");
    let (html, picked) = looks_again(&mut dom, &["Cedar"]);
    assert_eq!(picked, None);
    assert!(html.contains(gone), "{html}");

    // Nothing of it is left once the import needs nothing more.
    change(&mut dom, |view| view.cards[0].open = None);
    let is_filled = dom.in_scope(ScopeId::ROOT, || {
        crate::edit_match_draft("song-1", |draft| draft.found.is_some())
    });
    assert!(!is_filled);
}

#[test]
fn the_reason_of_the_last_refusal_goes_when_the_next_thing_is_asked() {
    let (mut dom, items) = menu_with(|| view(vec![with_failed(0, 1)]), "Remove from list");
    let last = *items.last().unwrap();
    crate::click(&mut dom, last);
    assert!(dioxus_ssr::render(&dom).contains("The server is busy."));
    let menus = (crate::listeners(&mut page(view(vec![with_failed(0, 1)])), "click")).len();
    NEVER_ANSWERS.with(|never| never.set(true));
    let again = (0..menus).any(|nth| {
        let target = crate::listeners(&mut page(view(vec![with_failed(0, 1)])), "click")[nth];
        let items = crate::click_and_find(&mut dom, target, "click");
        let opens = dioxus_ssr::render(&dom).contains("Remove from list</");
        if let Some(remove) = items.last().filter(|_| opens) {
            asked();
            crate::click(&mut dom, *remove);
        }
        asked() == ["remove Incoming song-1"]
    });
    NEVER_ANSWERS.with(|never| never.set(false));
    assert!(again);
    let html = dioxus_ssr::render(&dom);
    assert!(!html.contains("The server is busy."), "{html}");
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
    assert_eq!(of(ImportsLoad::Loading, false), ["new", "refresh"]);
    assert_eq!(of(ImportsLoad::Loading, true), Vec::<String>::new());
    assert_eq!(of(ImportsLoad::Known, true), Vec::<String>::new());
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
    // The second press of a double one on the menu is not an answer.
    crate::click(&mut dom, *answers.last().unwrap());
    assert_eq!(asked(), Vec::<String>::new());
    std::thread::sleep(std::time::Duration::from_millis(510));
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
    let cards = batches.iter().map(ImportCard::new);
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

#[test]
fn an_answer_of_a_proxy_leaves_open_what_became_of_a_song() {
    use dioxus::fullstack::RequestError;
    use dioxus::prelude::ServerFnError;
    let told = |code| {
        let message = "<html>Bad gateway</html>".to_string();
        library_import_refusal(&ServerFnError::ServerError {
            message,
            code,
            details: None,
        })
    };
    let bare = |code| {
        let error = RequestError::Status("<html>".into(), code);
        library_import_refusal(&ServerFnError::Request(error))
    };
    for code in [408, 502, 503, 504, 520, 521, 522, 523, 524] {
        assert_eq!(told(code), ImportRefusal::NoAnswer, "{code}");
        assert_eq!(bare(code), ImportRefusal::NoAnswer, "{code}");
    }
    let refused = ImportRefusal::Said(TransferRefusal::Other);
    for code in [404, 500] {
        assert_eq!(told(code), refused, "{code}");
        assert_eq!(bare(code), refused, "{code}");
    }
    for silent in [
        RequestError::Decode("a page instead of data".into()),
        RequestError::Timeout("60 s".into()),
    ] {
        let refusal = library_import_refusal(&ServerFnError::Request(silent));
        assert_eq!(refusal, ImportRefusal::NoAnswer);
    }
}
