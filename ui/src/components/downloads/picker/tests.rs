use std::cell::RefCell;
use std::rc::Rc;

use dioxus::core::{AttributeValue, ElementId, Mutation};
use dioxus::document::{Document, Eval, NoOpDocument};
use shared::download::{MatchCandidate, TrackFit};

use super::*;
use crate::components::simple::ToggleDriver;

const LOAD_FAILED: &str = "Could not reach the server. Check your connection.";
const UNFIT: &str = "That release does not fit. Choose another match.";

thread_local! {
    static SENT: RefCell<Vec<ImportChoice>> = const { RefCell::new(Vec::new()) };
    static SHOWN: RefCell<Option<Signal<Shown>>> = const { RefCell::new(None) };
    static RAN: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// The picker as the row around it shows it.
#[derive(Clone, Default, PartialEq)]
struct Shown {
    busy: bool,
    held_back: bool,
    wide: bool,
    reload: Option<&'static str>,
    refusal: Option<&'static str>,
    opened_here: bool,
}

/// Writes down what is run in the page.
struct Page;

impl Document for Page {
    fn eval(&self, script: String) -> Eval {
        RAN.with_borrow_mut(|ran| ran.push(script.clone()));
        NoOpDocument.eval(script)
    }
}

fn edition(id: &str, year: u32, differs: &[&str]) -> MatchCandidate {
    MatchCandidate {
        data_source: "MusicBrainz".into(),
        id: id.into(),
        artist: "Hollow Pines".into(),
        title: "Night Garden".into(),
        album: None,
        year: Some(year),
        country: Some("US".into()),
        disambig: Some("Studio edition".into()),
        per_mille: 714,
        differs: differs.iter().map(|name| name.to_string()).collect(),
        length_secs: None,
        tracks: Some(TrackFit {
            matched: 4,
            total: 5,
            extra_files: 0,
        }),
    }
}

fn album(count: u32) -> MatchChoices {
    MatchChoices {
        kind: MatchKind::Album,
        candidates: (1..=count)
            .map(|n| edition(&format!("r{n}"), 2020 + n, &["missing tracks", "album"]))
            .collect(),
        missing_tags: false,
        job: None,
        files: None,
    }
}

fn untagged(count: u32) -> MatchChoices {
    MatchChoices {
        missing_tags: true,
        ..album(count)
    }
}

fn song() -> MatchChoices {
    MatchChoices {
        kind: MatchKind::Track,
        candidates: vec![MatchCandidate {
            title: "Vesper Bells".into(),
            artist: "Marrow Choir".into(),
            album: Some("Copper Season".into()),
            length_secs: Some(222),
            tracks: None,
            disambig: None,
            ..edition("s1", 2019, &["length"])
        }],
        missing_tags: false,
        job: None,
        files: None,
    }
}

/// The picker over these matches. It writes down what it would import.
fn picker(found: MatchChoices, shown: Shown) -> VirtualDom {
    SENT.take();
    VirtualDom::new_with_props(
        |(found, shown): (MatchChoices, Shown)| {
            let shown = use_signal(|| shown);
            use_hook(|| {
                edit_draft("a", |draft| {
                    draft.fill(found, "a", Some("Hollow Pines - Night Garden"));
                });
                SHOWN.set(Some(shown));
            });
            let Shown {
                busy,
                held_back,
                wide,
                reload,
                refusal,
                opened_here,
            } = shown();
            rsx! {
                PickerBody {
                    item: "a",
                    busy,
                    held_back,
                    wide,
                    reload: reload.map(|reason| Reload {
                        reason: reason.to_string().into(),
                        loading: false,
                        on_again: Callback::new(|()| ()),
                    }),
                    refusal: refusal.map(|reason| reason.to_string().into()),
                    autofocus: opened_here,
                    on_import: |choice: ImportChoice| {
                        edit_draft("a", |draft| draft.asked = ImportWay::of(&choice));
                        SENT.with_borrow_mut(|sent| sent.push(choice));
                    },
                    on_change: |()| {},
                }
            }
        },
        (found, shown),
    )
}

fn html(dom: &VirtualDom) -> String {
    dioxus_ssr::render(dom)
}

fn rendered(found: MatchChoices, shown: Shown) -> String {
    let mut dom = picker(found, shown);
    dom.rebuild_in_place();
    html(&dom)
}

/// Changes what the listener chose, typed or opened.
fn edit(dom: &mut VirtualDom, change: impl FnOnce(&mut MatchDraft)) {
    dom.in_scope(ScopeId::ROOT, || edit_draft("a", change));
    crate::settle_and_find(dom, "click");
}

/// Shows the picker the way the row does after something happened.
fn show(dom: &mut VirtualDom, now: Shown) {
    let mut shown = SHOWN.with_borrow(|shown| shown.unwrap());
    dom.in_scope(ScopeId::ROOT, || shown.set(now));
    crate::settle_and_find(dom, "click");
}

/// Every text that is seen, in its order.
fn texts(html: &str) -> Vec<String> {
    let mut seen: Vec<String> = Vec::new();
    let (mut depth, mut hidden_at) = (0, None);
    for part in html.split('<').skip(1) {
        let (tag, text) = part.split_once('>').unwrap();
        if tag.starts_with('/') {
            hidden_at = hidden_at.filter(|hidden| *hidden != depth);
            depth -= 1;
        } else if !tag.ends_with('/') {
            depth += 1;
            if hidden_at.is_none() && tag.contains("invisible") {
                hidden_at = Some(depth);
            }
        }
        if !text.trim().is_empty() && hidden_at.is_none() {
            seen.push(text.trim().to_string());
        }
    }
    seen
}

/// The button that has the room for `word`.
fn button<'a>(html: &'a str, word: &str) -> &'a str {
    let at = html
        .find(&format!("{word}</span>"))
        .unwrap_or_else(|| panic!("{word} in {html}"));
    let start = html[..at].rfind("<button").unwrap();
    &html[start..at + html[at..].find("</button>").unwrap()]
}

/// Presses each of them, once the listener had the time to read what they are.
fn press_all(dom: &mut VirtualDom, clicks: &[ElementId]) {
    std::thread::sleep(std::time::Duration::from_millis(500));
    press_at_once(dom, clicks);
}

fn press_at_once(dom: &mut VirtualDom, clicks: &[ElementId]) {
    for target in clicks {
        crate::click(dom, *target);
    }
}

fn pick(id: &str) -> ImportChoice {
    ImportChoice::Candidate {
        data_source: "MusicBrainz".into(),
        id: id.into(),
    }
}

#[test]
fn an_album_asks_to_check_then_shows_its_editions_and_one_button() {
    let html = rendered(album(1), Shown::default());
    assert_eq!(
        texts(&html),
        [
            "Check the album and track list before importing.",
            "Night Garden",
            "Hollow Pines\u{a0}·",
            "2021\u{a0}·",
            "US",
            "Studio edition\u{a0}·",
            "4 of 5 tracks match",
            "Album and track list differ",
            "Import selected edition",
            "Other ways to import",
        ]
    );
    // The score is the importer's own business.
    assert!(!html.contains("71"), "{html}");
    let group = crate::opening_tag(&html, "role=\"radiogroup\"");
    assert!(group.contains("aria-label=\"Choose match\""), "{group}");
}

#[test]
fn a_song_has_words_of_its_own_and_no_tracks_to_separate() {
    let mut dom = picker(song(), Shown::default());
    dom.rebuild_in_place();
    edit(&mut dom, MatchDraft::toggle_ways);
    let html = html(&dom);
    assert_eq!(
        texts(&html),
        [
            "Check the artist and album before importing.",
            "Vesper Bells",
            "3:42",
            "Marrow Choir\u{a0}·",
            "Copper Season",
            "2019\u{a0}·",
            "US",
            "Length differs",
            "Import selected song",
            "Other ways to import",
            "Use a MusicBrainz link",
            "Paste the link of the right recording.",
            "Edit tags",
            "Type the artist and title yourself.",
        ]
    );
}

#[test]
fn nothing_is_sent_before_something_is_chosen_and_then_only_that() {
    let mut dom = picker(album(2), Shown::default());
    let clicks = crate::listeners(&mut dom, "click");
    let page = html(&dom);
    let waits = button(&page, "Import selected edition");
    assert!(waits.contains("aria-disabled=true"), "{waits}");
    assert!(!waits.contains(" disabled=true"), "can be reached: {waits}");
    assert!(waits.contains("text-beet-text-tertiary"), "{waits}");
    press_all(&mut dom, &clicks);
    assert_eq!(SENT.take(), []);

    let mut dom = picker(album(2), Shown::default());
    let edits = dom.rebuild_to_vec().edits;
    let of = |name: &str| crate::listening_to(&edits, name);
    // The later of two boxes is built first.
    crate::change(&mut dom, of("change")[0]);
    let page = html(&dom);
    let ready = button(&page, "Import selected edition");
    assert!(ready.contains("aria-disabled=false"), "{ready}");
    assert!(ready.contains("bg-beet-gold"), "{ready}");
    assert_eq!(page.matches("border-beet-leaf-solid grid").count(), 0);
    assert_eq!(page.matches("checked=true").count(), 1, "{page}");
    press_all(&mut dom, &of("click"));
    let sent = SENT.take();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!([pick("r1"), pick("r2")].contains(&sent[0]), "{sent:?}");
}

/// Changes the draft and returns what can be clicked since.
fn edit_and_find(dom: &mut VirtualDom, change: impl FnOnce(&mut MatchDraft)) -> Vec<ElementId> {
    dom.in_scope(ScopeId::ROOT, || edit_draft("a", change));
    crate::settle_and_find(dom, "click")
}

#[test]
fn nothing_is_sent_right_after_the_matches_opened_or_moved_its_button() {
    let picked = |draft: &mut MatchDraft| draft.picked = Some(edition("r1", 2021, &[]).key());
    let mut dom = picker(album(7), Shown::default());
    let clicks = crate::listeners(&mut dom, "click");
    edit(&mut dom, picked);
    press_at_once(&mut dom, &clicks);
    assert_eq!(SENT.take(), [], "right after they opened");
    press_all(&mut dom, &clicks);
    assert_eq!(SENT.take(), [pick("r1")], "a meant press");

    for moves in ["all matches", "the reason above"] {
        std::thread::sleep(std::time::Duration::from_millis(500));
        match moves {
            "all matches" => edit(&mut dom, |draft| draft.shows_all = !draft.shows_all),
            _ => show(
                &mut dom,
                Shown {
                    reload: Some(LOAD_FAILED),
                    ..Default::default()
                },
            ),
        }
        press_at_once(&mut dom, &clicks);
        assert_eq!(SENT.take(), [], "{moves}");
        press_all(&mut dom, &clicks);
        assert_eq!(SENT.take(), [pick("r1")], "{moves}");
    }

    // Its own reason comes under it, so the next press there is meant for it.
    std::thread::sleep(std::time::Duration::from_millis(500));
    show(
        &mut dom,
        Shown {
            refusal: Some(UNFIT),
            reload: Some(LOAD_FAILED),
            ..Default::default()
        },
    );
    press_at_once(&mut dom, &clicks);
    assert_eq!(SENT.take(), [pick("r1")]);
}

#[test]
fn no_other_way_is_sent_right_after_it_came() {
    let link = "https://musicbrainz.org/release/5f8c";
    for (open_way, sent) in [
        (None, ImportChoice::AsSingletons),
        (
            Some(ImportWay::Link),
            ImportChoice::MusicBrainz(link.into()),
        ),
    ] {
        let mut dom = picker(album(2), Shown::default());
        dom.rebuild_in_place();
        // The last of the ways, or the button under the field.
        let came = edit_and_find(&mut dom, |draft| {
            draft.link = link.into();
            draft.toggle_ways();
        });
        let came = match open_way {
            Some(way) => edit_and_find(&mut dom, |draft| draft.toggle_way(way)),
            None => came,
        };
        let import = *came.last().unwrap();
        crate::click(&mut dom, import);
        assert_eq!(SENT.take(), [], "{open_way:?}");
        crate::click_later(&mut dom, import);
        assert_eq!(SENT.take(), [sent], "{open_way:?}");
    }
}

#[test]
fn a_wide_list_has_room_for_all_facts_on_one_line() {
    let lines = |wide| {
        let html = rendered(
            album(1),
            Shown {
                wide,
                ..Default::default()
            },
        );
        html.matches("<span class=\"block\"").count()
    };
    assert_eq!([lines(false), lines(true)], [2, 1]);
}

#[test]
fn a_long_list_says_how_many_more_there_are_and_shows_them_all() {
    let row = "Show all 7 matches";
    assert!(!rendered(album(6), Shown::default()).contains("Show all"));
    let mut dom = picker(album(7), Shown::default());
    dom.rebuild_in_place();
    let page = html(&dom);
    assert_eq!(page.matches("type=\"radio\"").count(), 5, "{page}");
    assert!(page.contains(row), "{page}");
    // Its own height is the room above the button.
    assert!(!button(&page, "Import selected edition").contains("mt-["));
    edit(&mut dom, |draft| draft.shows_all = true);
    let page = html(&dom);
    assert_eq!(page.matches("type=\"radio\"").count(), 7, "{page}");
    assert!(!page.contains(row), "{page}");
}

#[test]
fn a_second_press_on_show_all_leaves_the_choice_made_before() {
    let mut dom = picker(album(7), Shown::default());
    let edits = dom.rebuild_to_vec().edits;
    edit(&mut dom, |draft| {
        draft.picked = Some(edition("r1", 2021, &[]).key());
    });
    let clicks = crate::listening_to(&edits, "click");
    let shows_all = clicks.iter().any(|target| {
        crate::click(&mut dom, *target);
        html(&dom).matches("type=\"radio\"").count() == 7
    });
    assert!(shows_all, "{}", html(&dom));
    // The browser lets go of a radio whose click is stopped.
    let matches = (clicks.iter().copied()).find(|target| !crate::click(&mut dom, *target));
    let matches = matches.expect("the second press chose the sixth match");
    assert!(crate::click_later(&mut dom, matches));
    // A click on the box is followed by one on its radio.
    assert!(crate::click(&mut dom, matches));
}

#[test]
fn while_it_imports_the_choice_stays_in_sight_and_nothing_is_sent_twice() {
    let mut dom = picker(album(2), Shown::default());
    let clicks = crate::listeners(&mut dom, "click");
    edit(&mut dom, |draft| {
        draft.picked = Some(edition("r2", 2022, &[]).key());
        draft.asked = Some(ImportWay::Match);
    });
    show(
        &mut dom,
        Shown {
            busy: true,
            ..Default::default()
        },
    );
    let page = html(&dom);
    let works = button(&page, "Import selected edition");
    assert_eq!(texts(works), ["Importing…"], "{works}");
    assert!(works.contains("bg-beet-gold"), "full strength: {works}");
    assert!(works.contains("aria-busy=true"), "{works}");
    assert_eq!(page.matches("checked=true").count(), 1, "{page}");
    assert!(page.matches("disabled=true").count() > 2, "{page}");
    press_all(&mut dom, &clicks);
    assert_eq!(SENT.take(), []);
    // Also the other ways stay as they are.
    assert_eq!(html(&dom), page);
}

#[test]
fn a_refusal_stands_under_the_button_and_takes_nothing_away() {
    let mut dom = picker(album(2), Shown::default());
    dom.rebuild_in_place();
    edit(&mut dom, |draft| {
        draft.picked = Some(edition("r2", 2022, &[]).key());
        draft.asked = Some(ImportWay::Match);
    });
    show(
        &mut dom,
        Shown {
            refusal: Some(UNFIT),
            ..Default::default()
        },
    );
    let page = html(&dom);
    assert_eq!(page.matches("checked=true").count(), 1, "{page}");
    let seen = texts(&page);
    let at = |text: &str| seen.iter().position(|seen| seen == text).unwrap();
    assert_eq!(at(UNFIT), at("Import selected edition") + 1, "{seen:?}");
    let again = button(&page, "Import selected edition");
    assert!(again.contains("aria-disabled=false"), "{again}");
}

#[test]
fn a_choice_that_is_gone_with_every_match_is_said_under_the_first_line() {
    let refused = Shown {
        refusal: Some(UNFIT),
        ..Default::default()
    };
    for (left, first) in [
        (album(0), "No automatic matches found."),
        (untagged(0), "Some files have no tags."),
    ] {
        let mut dom = picker(album(2), refused.clone());
        dom.rebuild_in_place();
        edit(&mut dom, |draft| {
            draft.picked = Some(edition("r2", 2022, &[]).key());
            assert!(draft.fill(left, "a", None));
        });
        let page = html(&dom);
        let seen = texts(&page);
        assert_eq!(seen[1], UNFIT, "{seen:?}");
        assert!(seen[0].starts_with(first), "{seen:?}");
        assert_eq!(page.matches(UNFIT).count(), 1, "{page}");
    }
}

#[test]
fn a_refused_link_says_so_at_its_own_button_and_stays_typed() {
    let mut dom = picker(album(2), Shown::default());
    dom.rebuild_in_place();
    edit(&mut dom, |draft| {
        draft.show_way(ImportWay::Link);
        draft.link = "typed".into();
        draft.asked = Some(ImportWay::Link);
    });
    show(
        &mut dom,
        Shown {
            refusal: Some("That link does not fit."),
            ..Default::default()
        },
    );
    let page = html(&dom);
    let seen = texts(&page);
    let at = |text: &str| seen.iter().position(|seen| seen == text).unwrap();
    assert_eq!(
        at("That link does not fit."),
        at("Import with this link") + 1,
        "{seen:?}"
    );
    assert_eq!(page.matches("That link does not fit.").count(), 1);
    assert!(page.contains("value=\"typed\""), "{page}");
    // The one that stands out belongs to the matches.
    assert!(!button(&page, "Import with this link").contains("bg-beet-gold"));
}

#[test]
fn without_a_match_the_link_leads_and_is_not_offered_twice() {
    let mut dom = picker(album(0), Shown::default());
    dom.rebuild_in_place();
    edit(&mut dom, MatchDraft::toggle_ways);
    let page = html(&dom);
    assert_eq!(
        texts(&page),
        [
            "No automatic matches found.",
            "MusicBrainz release link or ID",
            "Import with this link",
            "Other ways to import",
            "Edit tags",
            "Type the artist, album and year yourself.",
            "Import tracks separately",
            "Looks up each track by itself.",
        ]
    );
    edit(&mut dom, |draft| draft.link = "x".into());
    assert!(button(&html(&dom), "Import with this link").contains("bg-beet-gold"));
}

#[test]
fn files_without_tags_start_with_the_fields_to_fill_in() {
    let page = rendered(untagged(0), Shown::default());
    assert_eq!(
        texts(&page),
        [
            "Some files have no tags. Fill in the album. Missing track titles come from the file names.",
            "Artist / Album Artist (required)",
            "Album title (required)",
            "Year (optional)",
            "Import with these tags",
            "Other ways to import",
        ]
    );
    assert!(page.contains("value=\"Hollow Pines\""), "{page}");
    assert!(page.contains("value=\"Night Garden\""), "{page}");
    assert!(button(&page, "Import with these tags").contains("bg-beet-gold"));
}

#[test]
fn a_form_that_was_just_opened_is_shown_whole_with_its_button() {
    let no_match = || album(0);
    for (found, opened_here, word) in [
        (no_match(), true, Some("Import with this link")),
        (untagged(0), true, Some("Import with these tags")),
        (untagged(0), false, None),
        (album(2), true, None),
    ] {
        RAN.take();
        let shown = Shown {
            opened_here,
            ..Shown::default()
        };
        let mut dom = picker(found, shown);
        dom.provide_root_context(Rc::new(Page) as Rc<dyn Document>);
        for field in crate::listeners(&mut dom, "mounted") {
            crate::mount(&mut dom, field);
        }

        let mut ran = RAN.take();
        ran.retain(|script| script.contains("scrollIntoView"));
        assert_eq!(ran.len(), usize::from(word.is_some()), "{ran:?}");
        if let Some(word) = word {
            assert!(
                ran[0].contains("scrollIntoView({ block: \"nearest\" })"),
                "{ran:?}"
            );
            let id = ran[0].split('"').nth(1).unwrap();
            let page = html(&dom);
            let form = page.split_once(&format!("id=\"{id}\"")).unwrap().1;
            assert!(form.contains(word), "{page}");
        }
    }
}

/// What `edits` put into fields. No text at all empties one.
fn written(edits: &[Mutation]) -> Vec<&str> {
    (edits.iter())
        .filter_map(|edit| match edit {
            Mutation::SetAttribute {
                name: "value" | "initial_value",
                value,
                ..
            } => Some(match value {
                AttributeValue::Text(text) => text.as_str(),
                _ => "",
            }),
            _ => None,
        })
        .collect()
}

#[test]
fn a_field_is_not_written_to_while_the_listener_types() {
    let mut dom = picker(untagged(0), Shown::default());
    let fields = crate::listeners(&mut dom, "input");
    for text in ["N", "Ni", "Nig"] {
        let edits = crate::type_text(&mut dom, fields[1], text);
        assert!(written(&edits).is_empty(), "{edits:?}");
    }
    let mut shown = SHOWN.with_borrow(|shown| shown.unwrap());
    dom.in_scope(ScopeId::ROOT, || shown.write().busy = true);
    let edits = crate::settle_to_vec(&mut dom);
    assert!(written(&edits).is_empty(), "{edits:?}");
    let album = dom.in_scope(ScopeId::ROOT, || {
        peek_draft("a", |draft| draft.tags.album.clone())
    });
    assert_eq!(album.flatten().as_deref(), Some("Nig"));
}

#[test]
fn a_text_that_changed_in_another_list_is_shown_here_too() {
    let mut dom = picker(untagged(0), Shown::default());
    let fields = crate::listeners(&mut dom, "input");
    crate::type_text(&mut dom, fields[1], "Night");
    dom.in_scope(ScopeId::ROOT, || {
        edit_draft("a", |draft| draft.tags.album = Some("Night Garden".into()))
    });
    let edits = crate::settle_to_vec(&mut dom);
    assert_eq!(written(&edits), ["Night Garden"]);
    let fields = crate::listening_to(&edits, "input");
    assert_eq!(fields.len(), 1, "a field of its own: {edits:?}");
    let edits = crate::type_text(&mut dom, fields[0], "Night Garde");
    assert!(written(&edits).is_empty(), "{edits:?}");
}

#[test]
fn files_without_tags_that_have_matches_show_both() {
    let page = rendered(untagged(1), Shown::default());
    let seen = texts(&page);
    let at = |text: &str| {
        let is_it = |seen: &String| seen.starts_with(text);
        (seen.iter().position(is_it)).unwrap_or_else(|| panic!("{text} in {seen:?}"))
    };
    let order = [
        "Check the album and track list",
        "Import selected edition",
        "Other ways to import",
        "Use a MusicBrainz link",
        "Edit tags",
        "Some files have no tags.",
        "Artist / Album Artist (required)",
        "Import with these tags",
        "Import tracks separately",
    ];
    assert!(
        order.windows(2).all(|two| at(two[0]) < at(two[1])),
        "{seen:?}"
    );
}

#[test]
fn a_failed_reload_keeps_the_matches_and_can_be_repeated() {
    let mut dom = picker(album(2), Shown::default());
    dom.rebuild_in_place();
    edit(&mut dom, |draft| {
        draft.picked = Some(edition("r1", 2021, &[]).key());
    });
    show(
        &mut dom,
        Shown {
            reload: Some(LOAD_FAILED),
            ..Default::default()
        },
    );
    let page = html(&dom);
    let seen = texts(&page);
    assert_eq!(seen[..2], [LOAD_FAILED, "Try again"], "{seen:?}");
    assert!(!page.contains("Check the album"), "{page}");
    assert_eq!(page.matches("type=\"radio\"").count(), 2, "{page}");
    assert_eq!(page.matches("checked=true").count(), 1, "{page}");
}

#[test]
fn what_stands_there_takes_the_focus_of_try_again_also_without_a_match() {
    let failed = Shown {
        reload: Some(LOAD_FAILED),
        ..Default::default()
    };
    for found in [album(0), untagged(0)] {
        for had_focus in [true, false] {
            let mut dom = picker(found.clone(), failed.clone());
            dom.provide_root_context(Rc::new(Page) as Rc<dyn Document>);
            let edits = dom.rebuild_to_vec().edits;
            for field in crate::listening_to(&edits, "mounted") {
                crate::mount(&mut dom, field);
            }
            if had_focus {
                for button in crate::listening_to(&edits, "focusin") {
                    crate::focus_into(&mut dom, button);
                }
            }
            RAN.take();
            // The same form stands there before and after.
            edit(&mut dom, |draft| {
                draft.fill(found.clone(), "a", None);
            });
            show(&mut dom, Shown::default());
            let ran = RAN.take();
            assert_eq!(ran.len(), usize::from(had_focus), "{ran:?}");
            show(&mut dom, Shown::default());
            assert_eq!(RAN.take(), [] as [&str; 0], "only once");
        }
    }
}

#[test]
fn without_a_connection_what_sends_waits_and_what_chooses_works() {
    let held_back = Shown {
        held_back: true,
        reload: Some(LOAD_FAILED),
        ..Default::default()
    };
    let mut dom = picker(album(2), held_back);
    let edits = dom.rebuild_to_vec().edits;
    crate::change(&mut dom, crate::listening_to(&edits, "change")[0]);
    edit(&mut dom, |draft| draft.show_way(ImportWay::Link));
    let page = html(&dom);
    assert_eq!(page.matches("checked=true").count(), 1, "{page}");
    let waits = |word: &str| {
        let button = button(&page, word);
        button.contains("aria-disabled=true") && button.contains("aria-disabled:opacity-50")
    };
    assert!(waits("Import selected edition"), "{page}");
    assert!(waits("Import tracks separately"), "{page}");
    assert!(!waits("Edit tags"), "{page}");
    // Nothing is typed in the form yet.
    assert!(!waits("Import with this link"), "{page}");
    let again = &page[..page.find("Try again</button>").unwrap()];
    let again = &again[again.rfind("<button").unwrap()..];
    assert!(again.contains("aria-disabled=true"), "{again}");
    press_all(&mut dom, &crate::listening_to(&edits, "click"));
    assert_eq!(SENT.take(), []);
}

/// The picker behind its own toggle, whose first `good_loads` loads find one match.
fn toggled(notice: Option<&'static str>, good_loads: u32) -> VirtualDom {
    VirtualDom::new_with_props(
        |(notice, good_loads): (Option<&'static str>, u32)| {
            let notice = use_signal(|| notice.map(str::to_string));
            let loads = use_hook(|| std::rc::Rc::new(std::cell::Cell::new(0)));
            let on_load: ChoicesLoader = Callback::new(move |_: String| {
                loads.set(loads.get() + 1);
                let result = match loads.get() <= good_loads {
                    true => Ok(song()),
                    false => Err(LOAD_FAILED.to_string()),
                };
                Box::pin(async move { result })
                    as Pin<Box<dyn Future<Output = Result<MatchChoices, String>>>>
            });
            rsx! {
                MatchPicker { item: "a", busy: false, on_load, on_choose: |_| {}, notice }
            }
        },
        (notice, good_loads),
    )
}

#[test]
fn a_failed_first_load_stays_closed_and_says_why() {
    let mut picker = ToggleDriver::new(toggled(None, 0));
    picker.click();
    let html = picker.html();
    assert!(html.contains(LOAD_FAILED), "{html}");
    assert!(html.contains("Show matches<"), "{html}");
    assert!(!html.contains("Import selected song"), "{html}");
}

#[test]
fn a_failed_reload_opens_with_the_list_loaded_before_and_says_why() {
    let mut picker = ToggleDriver::new(toggled(None, 1));
    picker.click();
    let html = picker.html();
    assert!(html.contains("Hide matches (1)"), "{html}");
    assert!(!html.contains(LOAD_FAILED), "{html}");
    picker.click();
    assert!(picker.html().contains("Show matches (1)"));
    picker.click();
    let html = picker.html();
    assert!(html.contains(LOAD_FAILED), "{html}");
    assert!(html.contains("Hide matches (1)"), "{html}");
    assert!(html.contains("Vesper Bells"), "{html}");
}

#[test]
fn the_notice_is_a_live_region_present_before_it_has_text() {
    for notice in [None, Some(LOAD_FAILED)] {
        let mut dom = toggled(notice, 0);
        dom.rebuild_in_place();
        let html = html(&dom);
        assert!(html.contains("role=\"status\""), "{html}");
        assert!(html.contains("aria-live=\"polite\""), "{html}");
        assert_eq!(html.contains(LOAD_FAILED), notice.is_some(), "{html}");
        // Closed, the picker shows only its toggle and the notice.
        assert!(!html.contains("Import selected song"), "{html}");
    }
}
