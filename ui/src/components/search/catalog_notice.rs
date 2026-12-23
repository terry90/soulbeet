//! One card for every way a question to the catalog or to the sources ends without rows.

use dioxus::prelude::*;
use shared::catalog_search::{
    CatalogEnd, CatalogOutcome, CatalogRows, CatalogSection, CatalogTrouble, CatalogWhy,
};
use soulbeet_i18n::{use_i18n, Translator};

use super::download_options::focus;
use crate::{
    button_classes, ButtonShape, ButtonSize, ButtonVariant, IconLoader, IconRadio, IconRefreshCw,
    FOCUS_RING,
};

/// The one thing to do about it.
#[derive(Clone, Copy, PartialEq)]
pub enum NoticeButton {
    TryAgain { working: bool, onclick: Callback },
    OpenSettings(Callback),
}

/// Another way to go on.
#[derive(Clone, Copy, PartialEq)]
pub struct NoticeLink {
    pub word: &'static str,
    pub onclick: Callback,
    /// It asks what the button asks, so only one of them works at a time.
    pub asks: bool,
    pub working: bool,
}

impl NoticeLink {
    pub fn new(word: &'static str, onclick: Callback) -> Self {
        Self {
            word,
            onclick,
            asks: false,
            working: false,
        }
    }

    pub fn asking(word: &'static str, onclick: Callback, working: bool) -> Self {
        Self {
            asks: true,
            working,
            ..Self::new(word, onclick)
        }
    }
}

/// Stays as it is while one of its buttons works.
#[component]
pub fn NoticeCard(
    title: &'static str,
    #[props(into)] detail: String,
    /// Something could not be reached.
    #[props(default)]
    away: bool,
    #[props(default)] button: Option<NoticeButton>,
    #[props(default)] links: Vec<NoticeLink>,
    /// Why nothing can be asked now.
    #[props(default)]
    held: Option<&'static str>,
) -> Element {
    let t = use_i18n();
    let busy = matches!(button, Some(NoticeButton::TryAgain { working: true, .. }))
        || links.iter().any(|link| link.working);
    let is_held = held.is_some();
    let is_locked = busy || is_held;
    let button_class = format!(
        "{} !px-[16px] !gap-[8px] col-span-2 row-start-2 justify-self-start mt-[14px] \
         @[560px]:col-span-1 @[560px]:col-start-3 @[560px]:row-start-1 @[560px]:self-center \
         @[560px]:mt-0 @[560px]:ml-[16px] {FOCUS_RING}",
        button_classes(ButtonVariant::Primary, ButtonSize::Lg, ButtonShape::Pill),
    );
    rsx! {
        section { class: "@container", "data-notice-card": "true",
            div { class: "grid grid-cols-[auto_minmax(0,1fr)] @[560px]:grid-cols-[auto_minmax(0,1fr)_auto] p-[14px] @[560px]:p-[16px] rounded-[16px] bg-beet-surface-low border border-beet-border-subtle",
                if away {
                    span { class: "col-start-1 row-start-1 mr-[12px] text-beet-gold",
                        IconRadio { size: 24 }
                    }
                }
                div { class: "col-start-2 row-start-1 min-w-0 [overflow-wrap:anywhere]",
                    h2 { class: "text-[16px] leading-[24px] font-semibold text-beet-text-primary",
                        "{title}"
                    }
                    p { class: "text-[13px] leading-[20px] text-beet-text-secondary line-clamp-3",
                        "{detail}"
                    }
                    if let Some(held) = held {
                        p { class: "text-[13px] leading-[20px] text-beet-text-secondary", "{held}" }
                    }
                }
                match button {
                    Some(NoticeButton::TryAgain { working, onclick }) => rsx! {
                        button {
                            r#type: "button",
                            class: "{button_class}",
                            class: if is_held { "opacity-50 !cursor-default" },
                            aria_busy: working,
                            // It keeps the keyboard focus while it waits.
                            aria_disabled: is_locked,
                            onclick: move |_| {
                                if !is_locked {
                                    onclick.call(());
                                }
                            },
                            span { class: "grid size-[16px] place-items-center",
                                span {
                                    class: "col-start-1 row-start-1",
                                    class: if working { "invisible" },
                                    IconRefreshCw { size: 16 }
                                }
                                if working {
                                    span { class: "col-start-1 row-start-1", IconLoader { size: 16 } }
                                }
                            }
                            "{t.downloads_try_again()}"
                        }
                    },
                    Some(NoticeButton::OpenSettings(onclick)) => rsx! {
                        button {
                            r#type: "button",
                            class: "{button_class}",
                            onclick: move |_| onclick.call(()),
                            "{t.search_open_settings()}"
                        }
                    },
                    None => rsx! {},
                }
                if !links.is_empty() {
                    div { class: "col-span-2 row-start-3 mt-[2px] -mb-[12px] flex flex-wrap gap-x-[24px] @[560px]:col-start-2 @[560px]:row-start-2",
                        for link in links {
                            button {
                                key: "{link.word}",
                                r#type: "button",
                                class: "relative inline-flex items-center min-h-[44px] rounded-[4px] text-[14px] leading-[20px] font-semibold text-beet-leaf-text hover:underline cursor-pointer {FOCUS_RING}",
                                aria_busy: link.working,
                                aria_disabled: link.asks && is_locked,
                                onclick: move |_| {
                                    if !(link.asks && is_locked) {
                                        link.onclick.call(());
                                    }
                                },
                                "{link.word}"
                                if link.working {
                                    span { class: "absolute left-full ml-[4px]", IconLoader { size: 16 } }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Title and sentence of the card, and what a screen reader hears.
pub fn catalog_words(
    why: CatalogWhy,
    tab: Option<CatalogSection>,
    query: &str,
    t: Translator,
) -> (&'static str, String) {
    match why {
        CatalogWhy::Missed(CatalogTrouble::TimedOut) => (
            t.search_catalog_too_long(),
            t.search_catalog_retry_or_other(query),
        ),
        CatalogWhy::Missed(CatalogTrouble::Failed | CatalogTrouble::Offline) => (
            t.search_catalog_failed(),
            t.search_catalog_retry_or_other(query),
        ),
        CatalogWhy::Missed(CatalogTrouble::NotConnected) => (
            t.player_failed_no_server(),
            t.search_catalog_connect().to_string(),
        ),
        CatalogWhy::Missed(CatalogTrouble::NotThere) => (
            t.search_catalog_not_there(),
            t.search_catalog_not_there_detail(query),
        ),
        CatalogWhy::Empty(CatalogOutcome::AllOwned) => (
            t.search_catalog_owned(),
            t.search_catalog_owned_detail(query),
        ),
        CatalogWhy::Empty(CatalogOutcome::OtherTab) => {
            let title = match tab {
                Some(CatalogSection::Tracks) => t.search_catalog_none_tracks(),
                Some(CatalogSection::Albums) => t.search_catalog_none_albums(),
                Some(CatalogSection::Artists) => t.search_catalog_none_artists(),
                None => t.search_catalog_none(),
            };
            (title, t.search_catalog_other_tab(query))
        }
        CatalogWhy::Empty(_) => (t.search_catalog_none(), t.search_catalog_none_detail(query)),
    }
}

/// Stands where the catalog's rows would, below what the library has.
#[component]
pub fn CatalogNotice(
    end: CatalogEnd,
    tab: Option<CatalogSection>,
    query: String,
    on_try_again: Callback,
    on_musicbrainz: Callback,
    /// Asks the usual catalog again after MusicBrainz alone was asked.
    on_default: Callback,
    /// Opens Direct search with the words, without searching.
    on_choose_source: Callback,
    on_settings: Callback,
    on_show_all: Callback,
) -> Element {
    let t = use_i18n();
    let (title, detail) = catalog_words(end.why, tab, &query, t);
    let choose = NoticeLink::new(t.search_choose_a_source(), on_choose_source);
    let (button, links) = match end.why {
        CatalogWhy::Missed(CatalogTrouble::NotConnected) => {
            (Some(NoticeButton::OpenSettings(on_settings)), vec![])
        }
        CatalogWhy::Missed(_) => {
            let again = NoticeButton::TryAgain {
                working: end.asking && !end.asking_musicbrainz,
                onclick: on_try_again,
            };
            let working = end.asking_musicbrainz;
            let musicbrainz = NoticeLink::asking(t.search_musicbrainz(), on_musicbrainz, working);
            let links = (end.offers_musicbrainz.then_some(musicbrainz)).into_iter();
            (Some(again), links.chain([choose]).collect())
        }
        CatalogWhy::Empty(CatalogOutcome::OtherTab) => {
            let show_all = NoticeLink::new(t.search_catalog_show_all(), on_show_all);
            (None, vec![show_all])
        }
        CatalogWhy::Empty(_) => {
            let word = t.search_desktop_return_default();
            let back = NoticeLink::asking(word, on_default, false);
            let links = (end.was_musicbrainz.then_some(back)).into_iter();
            (None, links.chain([choose]).collect())
        }
    };
    let away = matches!(end.why, CatalogWhy::Missed(_));
    rsx! {
        NoticeCard { title, detail, away, button, links }
    }
}

/// The same words for an album or artist of the catalog that did not open.
pub fn catalog_page_words(
    trouble: CatalogTrouble,
    name: &str,
    t: Translator,
) -> (&'static str, String) {
    let (title, detail) = catalog_words(CatalogWhy::Missed(trouble), None, name, t);
    match trouble {
        CatalogTrouble::NotThere | CatalogTrouble::NotConnected => (title, detail),
        _ => (title, t.search_catalog_retry(name)),
    }
}

/// Why a page of the catalog is empty. It stays while the page is asked for again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageMiss {
    pub trouble: CatalogTrouble,
    pub asking: bool,
}

impl From<CatalogTrouble> for PageMiss {
    fn from(trouble: CatalogTrouble) -> Self {
        Self {
            trouble,
            asking: false,
        }
    }
}

/// Stands where the songs of such a page would. Always on the page, for `SpokenEnd`.
#[component]
pub fn CatalogPageNotice(
    miss: Option<PageMiss>,
    name: String,
    on_try_again: Callback,
    on_settings: Callback,
) -> Element {
    let t = use_i18n();
    let words = miss.map(|miss| catalog_page_words(miss.trouble, &name, t));
    let button = miss.and_then(|miss| match miss.trouble {
        CatalogTrouble::NotThere => None,
        CatalogTrouble::NotConnected => Some(NoticeButton::OpenSettings(on_settings)),
        _ => Some(NoticeButton::TryAgain {
            working: miss.asking,
            onclick: on_try_again,
        }),
    });
    let away = miss.is_some_and(|miss| miss.trouble != CatalogTrouble::NotThere);
    let spoken = words
        .clone()
        .filter(|_| miss.is_some_and(|miss| !miss.asking));
    rsx! {
        SpokenEnd { words: spoken }
        if let Some((title, detail)) = words {
            NoticeCard { title, detail, away, button }
        }
    }
}

/// How a search ended, for `SpokenEnd`. None while the listener still waits for it.
pub fn catalog_spoken(
    is_waiting: bool,
    end: Option<CatalogEnd>,
    rows: Option<&CatalogRows>,
    tab: Option<CatalogSection>,
    query: &str,
    t: Translator,
) -> Option<(&'static str, String)> {
    if is_waiting {
        return None;
    }
    if let Some(end) = end {
        return Some(catalog_words(end.why, tab, query, t));
    }
    let found = rows?.of(tab);
    Some((
        t.search_catalog_heading(),
        t.search_catalog_matches(found as u64),
    ))
}

/// The first words about an answer stay until another question or another tab. A song that comes
/// into the library changes the rows below them, which is no news.
pub fn use_said_once<Q: PartialEq + 'static, W: Clone + 'static>(
    question: Q,
    words: Option<W>,
) -> Option<W> {
    let mut said = use_hook(|| CopyValue::new(None::<(Q, W)>));
    let before = (said.peek().as_ref())
        .filter(|(of, _)| *of == question)
        .map(|(_, words)| words.clone());
    if let (None, Some(words)) = (&before, &words) {
        said.set(Some((question, words.clone())));
    }
    before.or(words)
}

/// Says once what `words` are. Always on the page, since a reader hears only what changes in it, and
/// empty while something is asked, so that the same words are heard again.
#[component]
pub fn SpokenEnd(words: Option<(&'static str, String)>) -> Element {
    let says = words.map(|(title, detail)| format!("{title}. {detail}"));
    rsx! {
        div { role: "status", class: "sr-only", {says} }
    }
}

/// The heading above the rows of the catalog, which can take the focus.
pub const CATALOG_HEADING_ID: &str = "catalog-heading";

/// The focus goes away with the card it was in. It goes on above the rows, or in the search field.
pub fn use_focus_after_notice(is_shown: bool) {
    let mut was_shown = use_hook(|| CopyValue::new(false));
    use_effect(use_reactive!(|is_shown| {
        let before = was_shown.replace(is_shown);
        if before && !is_shown {
            focus::on_id_if_lost(CATALOG_HEADING_ID);
        }
    }));
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use shared::catalog_search::{CatalogAsk, CatalogMiss, CatalogSearch};

    use super::*;
    use crate::{click, listeners, opening_tag};

    thread_local! {
        static PRESSED: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
    }

    #[component]
    fn Page(end: CatalogEnd, tab: Option<CatalogSection>) -> Element {
        let note = |name: &'static str| {
            use_callback(move |()| PRESSED.with(|pressed| pressed.borrow_mut().push(name)))
        };
        rsx! {
            CatalogNotice {
                end,
                tab,
                query: "driftwood",
                on_try_again: note("again"),
                on_musicbrainz: note("musicbrainz"),
                on_default: note("default"),
                on_choose_source: note("choose"),
                on_settings: note("settings"),
                on_show_all: note("all"),
            }
        }
    }

    fn page(end: CatalogEnd, tab: Option<CatalogSection>) -> VirtualDom {
        PRESSED.with(|pressed| pressed.borrow_mut().clear());
        VirtualDom::new_with_props(Page, PageProps { end, tab })
    }

    fn missed(trouble: CatalogTrouble) -> CatalogEnd {
        CatalogEnd {
            why: CatalogWhy::Missed(trouble),
            offers_musicbrainz: true,
            was_musicbrainz: false,
            asking: false,
            asking_musicbrainz: false,
        }
    }

    fn empty(outcome: CatalogOutcome) -> CatalogEnd {
        CatalogEnd {
            why: CatalogWhy::Empty(outcome),
            offers_musicbrainz: false,
            ..missed(CatalogTrouble::Failed)
        }
    }

    /// Everything written on the card, in its order.
    fn texts(end: CatalogEnd, tab: Option<CatalogSection>) -> Vec<String> {
        let mut dom = page(end, tab);
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        let pieces = html.split('<').filter_map(|part| part.split_once('>'));
        let texts = pieces.map(|(_, text)| text.trim().to_string());
        texts.filter(|text| !text.is_empty()).collect()
    }

    /// Presses every button. The tests get them in the order they were made, which is no order.
    fn pressed(end: CatalogEnd) -> Vec<&'static str> {
        let mut dom = page(end, None);
        for button in listeners(&mut dom, "click") {
            click(&mut dom, button);
        }
        let mut pressed = PRESSED.with(|pressed| pressed.borrow().clone());
        pressed.sort_unstable();
        pressed
    }

    #[test]
    fn a_catalog_that_could_not_be_asked_is_never_told_as_nothing_found() {
        assert_eq!(
            texts(missed(CatalogTrouble::Failed), None),
            [
                "Couldn’t reach the catalog",
                "Try “driftwood” again or search another source.",
                "Try again",
                "Search MusicBrainz",
                "Choose a source",
            ]
        );
        let slow = texts(missed(CatalogTrouble::TimedOut), None);
        assert_eq!(slow[0], "Catalog took too long");
        assert_eq!(
            texts(missed(CatalogTrouble::NotConnected), None),
            [
                "No server connected",
                "Connect your server in Settings to search the catalog.",
                "Open Settings",
            ]
        );
    }

    #[test]
    fn an_answer_without_rows_says_which_one_it_is() {
        use CatalogOutcome::*;
        let nothing = [
            "No catalog matches",
            "Check “driftwood” or search another source.",
            "Choose a source",
        ];
        assert_eq!(texts(empty(Nothing), None), nothing);
        let owned = texts(empty(AllOwned), None);
        assert_eq!(owned[0], "Already in your library");
        let albums = Some(CatalogSection::Albums);
        assert_eq!(
            texts(empty(OtherTab), albums),
            [
                "No albums in the catalog",
                "There are other matches for “driftwood”.",
                "Show all",
            ]
        );
    }

    #[test]
    fn musicbrainz_is_offered_only_while_it_was_not_asked() {
        let asked = CatalogEnd {
            offers_musicbrainz: false,
            ..missed(CatalogTrouble::Failed)
        };
        assert_eq!(
            texts(asked, None)[2..],
            ["Try again", "Choose a source"].map(String::from)
        );
    }

    #[test]
    fn each_button_does_its_one_thing() {
        assert_eq!(
            pressed(missed(CatalogTrouble::Failed)),
            ["again", "choose", "musicbrainz"]
        );
        assert_eq!(pressed(missed(CatalogTrouble::NotConnected)), ["settings"]);
        assert_eq!(pressed(empty(CatalogOutcome::Nothing)), ["choose"]);
        let deeper = CatalogEnd {
            was_musicbrainz: true,
            ..empty(CatalogOutcome::Nothing)
        };
        assert_eq!(pressed(deeper), ["choose", "default"]);
        assert_eq!(pressed(empty(CatalogOutcome::OtherTab)), ["all"]);
    }

    #[test]
    fn a_second_press_while_it_is_asked_does_nothing() {
        let end = CatalogEnd {
            asking: true,
            ..missed(CatalogTrouble::Failed)
        };
        assert_eq!(pressed(end), ["choose"], "it asks nobody");
        let mut dom = page(end, None);
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        let again = opening_tag(&html, "aria-busy=true");
        assert!(again.contains("aria-disabled=true"), "{again}");
        assert!(!again.contains(" disabled="), "it keeps the focus: {again}");
        assert_eq!(
            texts(end, None),
            texts(missed(CatalogTrouble::Failed), None),
            "not a word changes"
        );
    }

    #[test]
    fn the_link_that_works_is_the_one_that_was_pressed() {
        let end = CatalogEnd {
            asking: true,
            asking_musicbrainz: true,
            ..missed(CatalogTrouble::TimedOut)
        };
        let mut dom = page(end, None);
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        let (before, after) = html.split_once("aria-busy=true").unwrap();
        assert!(before.contains("Try again"), "{html}");
        assert!(after.contains("Search MusicBrainz"), "{html}");
        assert!(!after.contains("aria-busy=true"), "{html}");
    }

    #[test]
    fn the_same_words_are_asked_again_and_never_another_catalog_by_itself() {
        let mut search = CatalogSearch::<CatalogRows>::default();
        let words = CatalogAsk {
            query: "driftwood".into(),
            provider: None,
        };
        let round = search.begin(words.clone());
        search.settle(round, Err(CatalogMiss::new(CatalogTrouble::Failed)));
        let end = search.end(None, None).unwrap();
        assert_eq!(texts(end, None)[2], "Try again");
        assert_eq!(search.again().unwrap().1, words);
        assert!(search.again().is_none(), "one question for one press");
    }

    /// What a page of the catalog says when it did not open, and what its buttons do.
    fn page_of(trouble: CatalogTrouble, asking: bool) -> (Vec<String>, Vec<&'static str>) {
        #[component]
        fn Album(miss: PageMiss) -> Element {
            let note = |name: &'static str| {
                use_callback(move |()| PRESSED.with(|pressed| pressed.borrow_mut().push(name)))
            };
            rsx! {
                CatalogPageNotice {
                    miss,
                    name: "Driftwood Codes",
                    on_try_again: note("again"),
                    on_settings: note("settings"),
                }
            }
        }
        PRESSED.with(|pressed| pressed.borrow_mut().clear());
        let miss = PageMiss { trouble, asking };
        let mut dom = VirtualDom::new_with_props(Album, AlbumProps { miss });
        for button in listeners(&mut dom, "click") {
            click(&mut dom, button);
        }
        let html = dioxus_ssr::render(&dom);
        let pieces = html.split('<').filter_map(|part| part.split_once('>'));
        let texts = pieces.map(|(_, text)| text.trim().to_string());
        let mut texts: Vec<String> = texts.filter(|text| !text.is_empty()).collect();
        if !asking {
            let spoken = texts.remove(0);
            assert_eq!(spoken, format!("{}. {}", texts[0], texts[1]));
        }
        let pressed = PRESSED.with(|pressed| pressed.borrow().clone());
        (texts, pressed)
    }

    #[test]
    fn an_album_that_did_not_open_says_the_same_as_a_search() {
        let words = [
            "Couldn’t reach the catalog",
            "Try “Driftwood Codes” again.",
            "Try again",
        ];
        let words = words.map(String::from).to_vec();
        let (said, pressed) = page_of(CatalogTrouble::Failed, false);
        assert_eq!((&said, pressed), (&words, vec!["again"]));
        assert_eq!(page_of(CatalogTrouble::Failed, true), (words, vec![]));

        let (said, pressed) = page_of(CatalogTrouble::NotConnected, false);
        assert_eq!(
            (said[0].as_str(), pressed),
            ("No server connected", vec!["settings"])
        );
        let (said, pressed) = page_of(CatalogTrouble::NotThere, false);
        assert_eq!(
            (said.len(), pressed),
            (2, vec![]),
            "asking again would not find it: {said:?}"
        );
    }

    #[test]
    fn a_held_card_says_why_and_asks_nobody() {
        fn app() -> Element {
            let onclick =
                use_callback(|()| PRESSED.with(|pressed| pressed.borrow_mut().push("again")));
            rsx! {
                NoticeCard {
                    title: "Couldn’t reach the sources",
                    detail: "",
                    button: NoticeButton::TryAgain { working: false, onclick },
                    links: vec![NoticeLink::asking("Search MusicBrainz", onclick, false)],
                    held: "Offline Only is on.",
                }
            }
        }
        PRESSED.with(|pressed| pressed.borrow_mut().clear());
        let mut dom = VirtualDom::new(app);
        for button in listeners(&mut dom, "click") {
            click(&mut dom, button);
        }
        assert!(dioxus_ssr::render(&dom).contains("Offline Only is on."));
        assert_eq!(PRESSED.with(|pressed| pressed.borrow().len()), 0);
    }

    #[test]
    fn a_reader_hears_the_end_of_a_search_and_nothing_before_it() {
        let t = Translator(soulbeet_i18n::Locale::ALL[0]);
        let rows = CatalogRows {
            tracks: 2,
            albums: 1,
            artists: 0,
            ..Default::default()
        };
        let says = |is_waiting, end, rows, tab| {
            let words = catalog_spoken(is_waiting, end, rows, tab, "driftwood", t);
            words.map(|(title, detail)| format!("{title}. {detail}"))
        };
        let failed = Some(missed(CatalogTrouble::Failed));
        assert_eq!(says(true, failed, Some(&rows), None), None);
        let heard = says(false, failed, Some(&rows), None).unwrap();
        assert!(heard.starts_with(t.search_catalog_failed()), "{heard}");
        assert_eq!(
            says(false, None, Some(&rows), None),
            Some(format!(
                "{}. {}",
                t.search_catalog_heading(),
                t.search_catalog_matches(3)
            ))
        );
        let albums = Some(CatalogSection::Albums);
        assert!(says(false, None, Some(&rows), albums)
            .unwrap()
            .ends_with(&t.search_catalog_matches(1)));
        assert_eq!(says(false, None, None, None), None, "nothing was asked");
    }

    #[test]
    fn every_end_has_its_own_words_in_every_language() {
        use CatalogOutcome::*;
        use CatalogTrouble::*;
        let ends = [
            CatalogWhy::Missed(TimedOut),
            CatalogWhy::Missed(Failed),
            CatalogWhy::Missed(NotConnected),
            CatalogWhy::Missed(NotThere),
            CatalogWhy::Empty(Nothing),
            CatalogWhy::Empty(AllOwned),
            CatalogWhy::Empty(OtherTab),
        ];
        for locale in soulbeet_i18n::Locale::ALL {
            let t = Translator(*locale);
            let tab = Some(CatalogSection::Artists);
            let said: Vec<_> = (ends.iter())
                .map(|why| catalog_words(*why, tab, "driftwood", t))
                .collect();
            for (n, (title, detail)) in said.iter().enumerate() {
                assert!(!title.is_empty() && !detail.is_empty());
                let others = said[..n].iter().map(|other| other.0);
                assert!(!others.into_iter().any(|other| other == *title), "{title}");
            }
        }
    }
}
