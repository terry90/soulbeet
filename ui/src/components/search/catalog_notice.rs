//! One card for every way a question to the catalog or to the sources ends without rows.

use dioxus::prelude::*;
use shared::catalog_search::{
    short_words, CatalogCard, CatalogEnd, CatalogGap, CatalogOutcome, CatalogRows, CatalogSection,
    CatalogTrouble, CatalogWhy,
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
    OtherEditions(Callback),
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

/// The title of the card, which can take the focus.
pub const NOTICE_TITLE_ID: &str = "notice-title";

/// Stays as it is while one of its buttons works.
#[component]
pub fn NoticeCard(
    title: &'static str,
    #[props(default, into)] detail: Option<String>,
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
                    h2 {
                        id: NOTICE_TITLE_ID,
                        tabindex: "-1",
                        class: "outline-none text-[16px] leading-[24px] font-semibold text-beet-text-primary",
                        "{title}"
                    }
                    if let Some(detail) = detail {
                        p { class: "text-[13px] leading-[20px] text-beet-text-secondary", "{detail}" }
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
                    Some(NoticeButton::OpenSettings(onclick) | NoticeButton::OtherEditions(onclick)) => rsx! {
                        button {
                            r#type: "button",
                            class: "{button_class}",
                            onclick: move |_| onclick.call(()),
                            if matches!(button, Some(NoticeButton::OtherEditions(_))) {
                                "{t.search_other_editions()}"
                            } else {
                                "{t.search_open_settings()}"
                            }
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

/// Below the rows, or in the place of some, when a part of the page could not be asked for.
#[component]
pub fn MissedLine(
    id: &'static str,
    /// What is missing.
    words: &'static str,
    /// It is asked for again, and this stays until the answer is there.
    working: bool,
    on_try_again: Callback,
) -> Element {
    let t = use_i18n();
    rsx! {
        div { class: "flex flex-wrap items-center gap-x-[12px] text-[14px] leading-[20px]",
            p { id, class: "font-medium text-beet-text-secondary", "{words}" }
            button {
                r#type: "button",
                class: "relative inline-flex items-center min-h-[44px] rounded-[4px] font-semibold text-beet-leaf-text hover:underline cursor-pointer {FOCUS_RING}",
                aria_describedby: id,
                aria_busy: working,
                aria_disabled: working,
                onclick: move |_| {
                    if !working {
                        on_try_again.call(());
                    }
                },
                "{t.downloads_try_again()}"
                if working {
                    span { class: "absolute left-full ml-[4px]", IconLoader { size: 16 } }
                }
            }
        }
    }
}

pub fn gap_words(gap: CatalogGap, t: Translator) -> &'static str {
    match gap {
        CatalogGap::Tracks => t.search_gap_tracks(),
        CatalogGap::Albums => t.search_gap_albums(),
        CatalogGap::Artists => t.search_gap_artists(),
        CatalogGap::TracksAlbums => t.search_gap_tracks_albums(),
        CatalogGap::TracksArtists => t.search_gap_tracks_artists(),
        CatalogGap::AlbumsArtists => t.search_gap_albums_artists(),
    }
}

/// The title of a card, and the sentence under it.
type Words = (&'static str, Option<String>);

fn says((title, detail): Words) -> String {
    match detail {
        Some(detail) => format!("{title}. {detail}"),
        None => title.to_string(),
    }
}

fn missed_words(trouble: CatalogTrouble, words: &str, t: Translator) -> Words {
    let retry = || Some(t.search_catalog_retry_or_other(words));
    match trouble {
        CatalogTrouble::TimedOut => (t.search_catalog_too_long(), retry()),
        CatalogTrouble::Failed | CatalogTrouble::Offline => (t.search_catalog_failed(), retry()),
        CatalogTrouble::SignedOut => (t.errors_session_expired(), None),
        CatalogTrouble::NotConnected => (
            t.player_failed_no_server(),
            Some(t.search_catalog_connect().to_string()),
        ),
        CatalogTrouble::NotThere => (
            t.search_catalog_not_there(),
            Some(t.search_catalog_not_there_detail(words)),
        ),
    }
}

/// What the card says and a screen reader hears.
pub fn catalog_words(
    end: CatalogEnd,
    tab: Option<CatalogSection>,
    query: &str,
    t: Translator,
) -> Words {
    let words = &short_words(query);
    match end.why {
        CatalogWhy::Missed(trouble) => missed_words(trouble, words, t),
        CatalogWhy::Empty(CatalogOutcome::AllOwned) => (
            t.search_catalog_owned(),
            (!end.offers_all).then(|| t.search_catalog_owned_detail(words)),
        ),
        CatalogWhy::Empty(CatalogOutcome::OtherTab) => {
            let title = match tab {
                Some(CatalogSection::Tracks) => t.search_catalog_none_tracks(),
                Some(CatalogSection::Albums) => t.search_catalog_none_albums(),
                Some(CatalogSection::Artists) => t.search_catalog_none_artists(),
                None => t.search_catalog_none(),
            };
            (title, Some(t.search_catalog_other_tab(words)))
        }
        CatalogWhy::Empty(_) => (
            t.search_catalog_none(),
            Some(t.search_catalog_none_detail(words)),
        ),
    }
}

/// Stands where the catalog's rows would, below what the library has.
#[component]
pub fn CatalogNotice(
    card: CatalogCard,
    tab: Option<CatalogSection>,
    query: String,
    on_try_again: Callback,
    on_musicbrainz: Callback,
    /// Asks the usual catalog again after MusicBrainz alone was asked.
    on_default: Callback,
    /// Turns to Sources with the words, without searching.
    on_try_sources: Callback,
    on_settings: Callback,
    on_show_all: Callback,
) -> Element {
    let t = use_i18n();
    let CatalogCard {
        end,
        asking,
        asking_musicbrainz,
    } = card;
    let (title, detail) = catalog_words(end, tab, &query, t);
    let sources = NoticeLink::new(t.search_try_sources(), on_try_sources);
    let show_all = NoticeLink::new(t.search_catalog_show_all(), on_show_all);
    let (button, links) = match end.why {
        CatalogWhy::Missed(CatalogTrouble::NotConnected | CatalogTrouble::SignedOut) => {
            (Some(NoticeButton::OpenSettings(on_settings)), vec![])
        }
        CatalogWhy::Missed(_) => {
            let again = NoticeButton::TryAgain {
                working: asking && !asking_musicbrainz,
                onclick: on_try_again,
            };
            let word = t.search_musicbrainz();
            let musicbrainz = NoticeLink::asking(word, on_musicbrainz, asking_musicbrainz);
            let links = [
                end.offers_all.then_some(show_all),
                end.offers_musicbrainz.then_some(musicbrainz),
                Some(sources),
            ];
            (Some(again), links.into_iter().flatten().collect())
        }
        CatalogWhy::Empty(CatalogOutcome::OtherTab) => (None, vec![show_all, sources]),
        CatalogWhy::Empty(_) => {
            let word = t.search_desktop_return_default();
            let back = NoticeLink::asking(word, on_default, false);
            let links = [
                end.offers_all.then_some(show_all),
                end.was_musicbrainz.then_some(back),
                Some(sources),
            ];
            (None, links.into_iter().flatten().collect())
        }
    };
    let away = matches!(end.why, CatalogWhy::Missed(_));
    rsx! {
        NoticeCard { title, detail, away, button, links }
    }
}

/// The same for an album or artist of the catalog that did not open. Its page has its whole name.
fn catalog_page_words(trouble: CatalogTrouble, name: &str, t: Translator) -> Words {
    let (title, detail) = missed_words(trouble, name, t);
    match trouble {
        CatalogTrouble::TimedOut | CatalogTrouble::Failed | CatalogTrouble::Offline => {
            (title, Some(t.search_catalog_retry(name)))
        }
        _ => (title, detail),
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
    /// Leads to the other editions of an album that is not there any more.
    #[props(default)]
    on_editions: Option<Callback>,
) -> Element {
    let t = use_i18n();
    let words = miss.map(|miss| catalog_page_words(miss.trouble, &name, t));
    let trouble = miss.map(|miss| miss.trouble);
    let title = match trouble {
        Some(_) => NOTICE_TITLE_ID,
        None => CATALOG_PAGE_TITLE_ID,
    };
    let pressed = use_focus_after_press(name, trouble, title);
    let try_again = use_callback(move |()| {
        pressed.call(());
        on_try_again.call(());
    });
    let button = miss.and_then(|miss| match miss.trouble {
        CatalogTrouble::NotThere => on_editions.map(NoticeButton::OtherEditions),
        CatalogTrouble::NotConnected | CatalogTrouble::SignedOut => {
            Some(NoticeButton::OpenSettings(on_settings))
        }
        _ => Some(NoticeButton::TryAgain {
            working: miss.asking,
            onclick: try_again,
        }),
    });
    let away = miss.is_some_and(|miss| miss.trouble != CatalogTrouble::NotThere);
    let spoken = (words.clone())
        .filter(|_| miss.is_some_and(|miss| !miss.asking))
        .map(says);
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
    library_missed: bool,
    end: Option<CatalogEnd>,
    rows: Option<&CatalogRows>,
    tab: Option<CatalogSection>,
    query: &str,
    t: Translator,
) -> Option<String> {
    if is_waiting {
        return None;
    }
    let mut said = match (end, rows) {
        (Some(end), _) => says(catalog_words(end, tab, query, t)),
        (None, Some(rows)) => {
            let matches = t.search_catalog_matches(rows.of(tab) as u64);
            let mut said = format!("{}. {matches}", t.search_catalog_heading());
            if let Some(gap) = rows.gap().filter(|_| tab.is_none()) {
                said = format!("{said}. {}", gap_words(gap, t));
            }
            said
        }
        (None, None) => return None,
    };
    if library_missed {
        said = format!("{} {said}", t.search_library_failed());
    }
    Some(said)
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
pub fn SpokenEnd(words: Option<String>) -> Element {
    rsx! {
        div { role: "status", class: "sr-only", "data-says": "search", {words} }
    }
}

/// The heading above the rows of the catalog, which can take the focus.
pub const CATALOG_HEADING_ID: &str = "catalog-heading";
/// The name on the page of an album or artist, which can take it too.
pub const CATALOG_PAGE_TITLE_ID: &str = "catalog-page-title";

/// The focus goes away with the button that was pressed. It goes on at `title`, which is what stands
/// there now. Only for the same question `of` the press, so never while the listener types.
/// `buttons` is another one when the buttons are. Gives what a press has to call.
pub fn use_focus_after_press<Q, B>(of: Q, buttons: B, title: &'static str) -> Callback
where
    Q: PartialEq + Clone + 'static,
    B: PartialEq + Clone + 'static,
{
    let mut pressed = use_hook(|| CopyValue::new(None::<Q>));
    let now = of.clone();
    let press = use_callback(move |()| pressed.set(Some(now.clone())));
    use_effect(use_reactive!(|(of, buttons, title)| {
        let _ = buttons;
        if pressed.peek().as_ref() == Some(&of) {
            focus::on_id_if_lost(&[title]);
        } else {
            pressed.set(None);
        }
    }));
    press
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
    fn Page(card: CatalogCard, tab: Option<CatalogSection>) -> Element {
        let note = |name: &'static str| {
            use_callback(move |()| PRESSED.with(|pressed| pressed.borrow_mut().push(name)))
        };
        rsx! {
            CatalogNotice {
                card,
                tab,
                query: "driftwood",
                on_try_again: note("again"),
                on_musicbrainz: note("musicbrainz"),
                on_default: note("default"),
                on_try_sources: note("sources"),
                on_settings: note("settings"),
                on_show_all: note("all"),
            }
        }
    }

    fn page(card: CatalogCard, tab: Option<CatalogSection>) -> VirtualDom {
        PRESSED.with(|pressed| pressed.borrow_mut().clear());
        VirtualDom::new_with_props(Page, PageProps { card, tab })
    }

    fn still(end: CatalogEnd) -> CatalogCard {
        CatalogCard {
            end,
            asking: false,
            asking_musicbrainz: false,
        }
    }

    fn missed(trouble: CatalogTrouble) -> CatalogEnd {
        CatalogEnd {
            why: CatalogWhy::Missed(trouble),
            offers_musicbrainz: true,
            was_musicbrainz: false,
            offers_all: false,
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
        texts_of(still(end), tab)
    }

    fn texts_of(card: CatalogCard, tab: Option<CatalogSection>) -> Vec<String> {
        let mut dom = page(card, tab);
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        let pieces = html.split('<').filter_map(|part| part.split_once('>'));
        let texts = pieces.map(|(_, text)| text.trim().to_string());
        texts.filter(|text| !text.is_empty()).collect()
    }

    /// Presses every button. The tests get them in the order they were made, which is no order.
    fn pressed(card: CatalogCard) -> Vec<&'static str> {
        let mut dom = page(card, None);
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
                "Try sources",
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
        let signed_out = ["Session expired. Please log in again.", "Open Settings"];
        assert_eq!(texts(missed(CatalogTrouble::SignedOut), None), signed_out);
    }

    #[test]
    fn an_answer_without_rows_says_which_one_it_is() {
        use CatalogOutcome::*;
        let nothing = [
            "No catalog matches",
            "Check “driftwood” or search another source.",
            "Try sources",
        ];
        assert_eq!(texts(empty(Nothing), None), nothing);
        let owned = [
            "Already in your library",
            "The catalog has nothing else for “driftwood”.",
            "Try sources",
        ];
        assert_eq!(texts(empty(AllOwned), None), owned);
        let more_elsewhere = CatalogEnd {
            offers_all: true,
            ..empty(AllOwned)
        };
        assert_eq!(
            texts(more_elsewhere, Some(CatalogSection::Tracks)),
            ["Already in your library", "Show all", "Try sources"]
        );
        let albums = Some(CatalogSection::Albums);
        assert_eq!(
            texts(empty(OtherTab), albums),
            [
                "No albums in the catalog",
                "There are other matches for “driftwood”.",
                "Show all",
                "Try sources",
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
            ["Try again", "Try sources"].map(String::from)
        );
    }

    #[test]
    fn each_button_does_its_one_thing() {
        let pressed = |end| pressed(still(end));
        assert_eq!(
            pressed(missed(CatalogTrouble::Failed)),
            ["again", "musicbrainz", "sources"]
        );
        assert_eq!(pressed(missed(CatalogTrouble::NotConnected)), ["settings"]);
        assert_eq!(pressed(missed(CatalogTrouble::SignedOut)), ["settings"]);
        assert_eq!(pressed(empty(CatalogOutcome::Nothing)), ["sources"]);
        let deeper = CatalogEnd {
            was_musicbrainz: true,
            ..empty(CatalogOutcome::Nothing)
        };
        assert_eq!(pressed(deeper), ["default", "sources"]);
        assert_eq!(pressed(empty(CatalogOutcome::OtherTab)), ["all", "sources"]);
    }

    #[test]
    fn a_second_press_while_it_is_asked_does_nothing() {
        let card = CatalogCard {
            asking: true,
            ..still(missed(CatalogTrouble::Failed))
        };
        assert_eq!(pressed(card), ["sources"], "it asks nobody");
        let mut dom = page(card, None);
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        let again = opening_tag(&html, "aria-busy=true");
        assert!(again.contains("aria-disabled=true"), "{again}");
        assert!(!again.contains(" disabled="), "it keeps the focus: {again}");
        assert_eq!(
            texts_of(card, None),
            texts(missed(CatalogTrouble::Failed), None),
            "not a word changes"
        );
    }

    #[test]
    fn the_link_that_works_is_the_one_that_was_pressed() {
        let card = CatalogCard {
            asking: true,
            asking_musicbrainz: true,
            ..still(missed(CatalogTrouble::TimedOut))
        };
        let mut dom = page(card, None);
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
        let card = search.end(None, None).unwrap();
        assert_eq!(texts_of(card, None)[2], "Try again");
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
            catalog_spoken(is_waiting, false, end, rows, tab, "driftwood", t)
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
        let partly = CatalogRows {
            unanswered: vec![CatalogSection::Artists],
            ..rows.clone()
        };
        let heard = says(false, None, Some(&partly), None).unwrap();
        assert_eq!(heard, "Catalog. 3 matches. Artists couldn’t be loaded.");
        let heard = says(false, None, Some(&partly), albums).unwrap();
        assert!(heard.ends_with(&t.search_catalog_matches(1)), "{heard}");
    }

    #[test]
    fn a_line_says_what_is_missing_and_asks_once() {
        #[component]
        fn Line(working: bool) -> Element {
            let on_try_again =
                use_callback(|()| PRESSED.with(|pressed| pressed.borrow_mut().push("again")));
            let t = use_i18n();
            rsx! {
                MissedLine {
                    id: "missed-line",
                    words: gap_words(CatalogGap::Albums, t),
                    working,
                    on_try_again,
                }
            }
        }
        for (working, expected) in [(false, 1), (true, 0)] {
            PRESSED.with(|pressed| pressed.borrow_mut().clear());
            let mut dom = VirtualDom::new_with_props(Line, LineProps { working });
            for button in listeners(&mut dom, "click") {
                click(&mut dom, button);
            }
            let html = dioxus_ssr::render(&dom);
            assert!(html.contains("Albums couldn’t be loaded."), "{html}");
            let button = opening_tag(&html, &format!("aria-busy={working}"));
            assert!(
                button.contains("aria-describedby=\"missed-line\""),
                "{button}"
            );
            assert_eq!(PRESSED.with(|pressed| pressed.borrow().len()), expected);
        }
    }

    #[test]
    fn long_words_stand_shortened_in_a_sentence_and_never_cut_it() {
        let t = Translator(soulbeet_i18n::Locale::ALL[0]);
        let typed = "driftwood ".repeat(20);
        for end in [
            missed(CatalogTrouble::Failed),
            empty(CatalogOutcome::Nothing),
            empty(CatalogOutcome::AllOwned),
        ] {
            let (_, detail) = catalog_words(end, None, typed.trim(), t);
            let detail = detail.unwrap();
            assert!(detail.contains(&short_words(typed.trim())), "{detail}");
            assert!(detail.chars().count() < 120, "{detail}");
        }
        let (_, detail) = catalog_page_words(CatalogTrouble::Failed, &typed, t);
        assert!(detail.unwrap().contains(&typed), "a name is whole");
    }

    #[test]
    fn every_end_has_its_own_words_in_every_language() {
        use CatalogOutcome::*;
        use CatalogTrouble::*;
        let ends = [
            CatalogWhy::Missed(TimedOut),
            CatalogWhy::Missed(Failed),
            CatalogWhy::Missed(SignedOut),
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
                .map(|why| CatalogEnd {
                    why: *why,
                    ..empty(Nothing)
                })
                .map(|end| catalog_words(end, tab, "driftwood", t))
                .collect();
            for (n, (title, detail)) in said.iter().enumerate() {
                assert!(
                    !title.is_empty() && detail.as_ref().is_none_or(|detail| !detail.is_empty())
                );
                let others = said[..n].iter().map(|other| other.0);
                assert!(!others.into_iter().any(|other| other == *title), "{title}");
            }
        }
    }
}
