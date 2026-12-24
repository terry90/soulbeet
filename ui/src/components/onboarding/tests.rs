use std::{
    cell::RefCell,
    rc::Rc,
    task::{Context, Poll},
};

use dioxus::core::{DynamicNode, ElementId, TemplateAttribute, TemplateNode};
use dioxus::document::{Document, Eval, EvalError, Evaluator};
use shared::freshness::Freshness;

use super::*;
use crate::components::downloads::list_that_is::use_list_that_is;
use crate::components::simple::{
    click, element_with, focus_in, focus_out, listeners, opening_tag, press_escape, settle,
    submit_form, type_words,
};

/// What the guide is given. `heard` collects what it asks for.
#[derive(Clone, Default)]
struct Given {
    place: GuidePlace,
    link: &'static str,
    state: NavidromeOnboardingState,
    is_admin: bool,
    folder: GuideFolder,
    first_way: StartingWay,
    folded: bool,
    arriving: Option<Arriving>,
    heard: Rc<RefCell<Vec<String>>>,
}

impl Given {
    fn dom(&self) -> VirtualDom {
        VirtualDom::new_with_props(guide, self.clone())
    }

    fn html(&self) -> String {
        let mut dom = self.dom();
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    fn heard(&self) -> Vec<String> {
        self.heard.borrow().clone()
    }
}

fn guide(given: Given) -> Element {
    let link = use_signal(|| given.link.to_string());
    let hold = GuideHold::use_new(link, || given.folded);
    let website = given.place == GuidePlace::Website;
    let heard = given.heard.clone();
    let say = use_callback(move |what: String| heard.borrow_mut().push(what));
    rsx! {
        FirstSongs {
            place: given.place,
            link,
            hold,
            navidrome_state: given.state,
            is_admin: given.is_admin,
            folder: given.folder.clone(),
            first_way: given.first_way,
            arriving: given.arriving,
            on_preview: move |link| say.call(format!("preview {link}")),
            on_find: move |()| say.call("find".into()),
            find_href: website.then(|| "/search".to_string()),
            on_activity: move |()| say.call("activity".into()),
            on_settings: move |page| say.call(format!("settings {page:?}")),
            on_fold: website.then(|| EventHandler::new(move |fold: bool| say.call(format!("fold {fold}")))),
            on_disk: website.then(|| EventHandler::new(move |request: DiskImportRequest| {
                say.call(format!("disk {:?} {:?}", request.mode, request.source_path))
            })),
            on_new_import: (!website).then(|| EventHandler::new(move |()| say.call("new import".into()))),
            on_assistant: (!website).then(|| EventHandler::new(move |()| say.call("website".into()))),
            on_taste: website.then(|| EventHandler::new(move |()| say.call("taste".into()))),
        }
    }
}

/// What a listener can see or hear: without the words that only hold their place.
fn shown(html: &str) -> String {
    let mut text = String::new();
    let mut hidden = Vec::new();
    for part in html.split('<').skip(1) {
        let (tag, words) = part.split_once('>').unwrap_or((part, ""));
        let name = tag.split([' ', '/']).next().unwrap_or("");
        if tag.starts_with('/') {
            hidden.pop();
        } else if !matches!(name, "input" | "circle" | "path" | "!--") && !tag.starts_with("!--") {
            let parent = hidden.last().copied().unwrap_or(false);
            let here = tag.contains("aria-hidden=\"true\"") || tag.contains(" hidden");
            hidden.push(parent || here);
        }
        if !hidden.last().copied().unwrap_or(false) && !words.trim().is_empty() {
            text.push_str(&words.split_whitespace().collect::<Vec<_>>().join(" "));
            text.push('\n');
        }
    }
    text.replace("&#38;", "&")
}

/// Everything that can be clicked in a freshly built `dom`, in the order of the page.
fn buttons(dom: &mut VirtualDom) -> Vec<ElementId> {
    dom.rebuild_in_place();
    listening(dom, "onclick")
}

/// The elements of `dom` as it is now that listen for `event`, in the order of the page.
fn listening(dom: &VirtualDom, event: &str) -> Vec<ElementId> {
    type Found<'a> = (&'a str, Vec<ElementId>);
    fn walk(dom: &VirtualDom, node: &VNode, parts: &[TemplateNode], found: &mut Found) {
        for part in parts {
            match part {
                TemplateNode::Element { attrs, children, .. } => {
                    for attr in *attrs {
                        let TemplateAttribute::Dynamic { id } = attr else { continue };
                        if node.dynamic_attrs[*id].iter().any(|attr| attr.name == found.0) {
                            found.1.extend(node.mounted_dynamic_attribute(*id, dom));
                        }
                    }
                    walk(dom, node, children, found);
                }
                TemplateNode::Dynamic { id } => match &node.dynamic_nodes[*id] {
                    DynamicNode::Component(part) => {
                        let part = part.mounted_scope(*id, node, dom).unwrap().root_node();
                        walk(dom, part, part.template.roots, found);
                    }
                    DynamicNode::Fragment(nodes) => {
                        for node in nodes {
                            walk(dom, node, node.template.roots, found);
                        }
                    }
                    _ => {}
                },
                TemplateNode::Text { .. } => {}
            }
        }
    }
    let page = dom.base_scope().root_node();
    let mut found = (event, Vec::new());
    walk(dom, page, page.template.roots, &mut found);
    found.1
}

const LINK: &str = "https://open.spotify.com/playlist/abc";
const SERVICES: &str = "Spotify, YouTube Music, Deezer or ListenBrainz. No sign-in needed.";
const LIMITS: &str = "Up to 500 tracks. Spotify previews show up to 100.";

#[test]
fn the_guide_leads_with_one_link_and_offers_three_other_ways() {
    let html = Given::default().html();
    let text = shown(&html);
    let order = [
        "Your first songs",
        "Skip for now",
        "Import a playlist",
        "Preview the songs before adding anything to your library.",
        "Public playlist link",
        "Preview tracks",
        SERVICES,
        LIMITS,
        "More ways to start",
        "New import",
        "Find a song",
        "Ask an AI assistant",
        "Configure Taste & Weather",
    ];
    let lines: Vec<_> = text.lines().collect();
    assert_eq!(lines, order, "{html}");
    assert!(html.contains("<h1"), "{html}");
    assert!(opening_tag(&html, "href=\"/search\"").starts_with("<a "));
    let field = opening_tag(&html, "id=\"first-songs-link\"");
    assert!(field.contains("type=\"url\""), "{field}");
    assert!(field.contains("aria-describedby=\"first-songs-notes\""), "{field}");
    assert!(html.contains("for=\"first-songs-link\""), "{html}");
    assert!(html.contains("novalidate"), "{html}");
}

#[test]
fn a_preview_asks_once_with_the_link_alone() {
    let given = Given { link: "  https://open.spotify.com/playlist/abc \n", ..Default::default() };
    let mut dom = given.dom();
    let form = listeners(&mut dom, "submit")[0];
    settle(&mut dom);
    let leaves_page = submit_form(&mut dom, form, &[]);
    assert!(!leaves_page);
    assert_eq!(given.heard(), [format!("preview {LINK}")]);
}

#[test]
fn an_empty_link_is_answered_in_the_line_of_the_services() {
    let given = Given { link: "  ", ..Default::default() };
    let mut dom = given.dom();
    let form = listeners(&mut dom, "submit")[0];
    settle(&mut dom);
    submit_form(&mut dom, form, &[]);
    let html = dioxus_ssr::render(&dom);
    let text = shown(&html);
    assert!(text.contains("Paste a public Spotify, YouTube Music, Deezer, or ListenBrainz playlist link first."), "{text}");
    assert!(!text.contains(SERVICES), "{text}");
    assert!(text.contains(LIMITS), "{text}");
    assert!(html.contains(SERVICES), "its room is kept: {html}");
    assert!(opening_tag(&html, "id=\"first-songs-link\"").contains("aria-invalid=\"true\""), "{html}");
    assert!(given.heard().is_empty());
}

#[test]
fn what_is_missing_is_said_before_the_listener_tries() {
    use NavidromeOnboardingState::*;
    for (state, is_admin, folder, sentence, page) in [
        (Unconfigured, false, GuideFolder::Unknown, "Ask the person who runs it to set it up.", None),
        (Unconfigured, true, GuideFolder::Unknown, "set the Navidrome address in the server configuration", None),
        (NotLinked, false, GuideFolder::Missing, "Link your Navidrome account in Settings", Some("settings Account")),
        (Offline, false, GuideFolder::Unknown, "Navidrome is offline.", None),
        (Connected, false, GuideFolder::Missing, "or ask the person who runs the server.", Some("settings Library")),
        (Connected, true, GuideFolder::Missing, "Choose one before you add songs.", Some("settings Library")),
    ] {
        let given = Given { state, is_admin, folder, ..Default::default() };
        let mut dom = given.dom();
        let targets = buttons(&mut dom);
        settle(&mut dom);
        let text = shown(&dioxus_ssr::render(&dom));
        assert!(text.contains(sentence), "{sentence}: {text}");
        assert!(text.contains(LIMITS) && !text.contains(SERVICES), "{text}");
        assert_eq!(text.contains("Open Settings"), page.is_some(), "{text}");
        assert!(text.contains("Preview tracks"), "looking is always allowed: {text}");
        if let Some(page) = page {
            // Skip stands before it.
            click(&mut dom, targets[1]);
            assert_eq!(given.heard(), [page]);
        }
    }
    let text = shown(&Given { folder: GuideFolder::Set("/music/jamie".into()), ..Default::default() }.html());
    assert!(text.contains(SERVICES), "{text}");
    let text = shown(&Given::default().html());
    assert!(!text.contains("No music folder"), "nobody has looked for it yet: {text}");
    let html = Given::default().html();
    assert!(html.contains("No music folder"), "its room is kept: {html}");
}

#[test]
fn the_title_row_says_what_goes_on_and_keeps_every_word_in_its_place() {
    let one = Arriving { songs: 1, folder: false };
    for (folded, arriving, title, action, asked) in [
        (false, None, "Your first songs", "Skip for now", "fold true"),
        (true, None, "Your first songs", "Show getting started", "fold false"),
        (false, Some(one), "1 song is being added", "View Activity", "activity"),
        (true, Some(one), "1 song is being added", "View Activity", "activity"),
        (false, Some(Arriving { songs: 3, folder: true }), "3 songs are being added", "View Activity", "activity"),
        (false, Some(Arriving { songs: 0, folder: true }), "Your folder is being added", "View Activity", "activity"),
    ] {
        let given = Given { folded, arriving, ..Default::default() };
        let mut dom = given.dom();
        let button = buttons(&mut dom)[0];
        settle(&mut dom);
        let html = dioxus_ssr::render(&dom);
        let text = shown(&html);
        assert!(text.starts_with(&format!("{title}\n{action}\n")), "{text}");
        for word in ["Your first songs", "Skip\nfor now", "Show getting\nstarted", "View\nActivity"] {
            assert!(html.contains(word), "{word} holds its room: {html}");
        }
        let rows = if folded { 1 } else { 3 };
        assert_eq!(html.matches("<li").count(), rows, "a hidden row leaves a line: {html}");
        assert_eq!(html.contains("grid-cols-[minmax"), !folded, "one column: {html}");
        assert_eq!(text.contains("Import a playlist"), !folded, "{text}");
        assert!(text.contains("Find a song"), "{text}");
        click(&mut dom, button);
        assert_eq!(given.heard(), [asked]);
    }
}

#[test]
fn nothing_turns_while_nobody_knows_whether_songs_still_arrive() {
    for (freshness, turns) in [(Freshness::Live, true), (Freshness::Stale, false)] {
        let mut dom = VirtualDom::new_with_props(
            |freshness: Freshness| {
                use_list_that_is(freshness);
                let arriving = Some(Arriving { songs: 3, folder: false });
                guide(Given { arriving, ..Default::default() })
            },
            freshness,
        );
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(shown(&html).contains("3 songs are being added"), "{html}");
        assert_eq!(html.contains("animate-spin"), turns, "{freshness:?} {html}");
    }
}

#[test]
fn a_chosen_way_gives_its_row_to_the_playlist_and_nothing_typed_is_lost() {
    let given = Given { link: LINK, folder: GuideFolder::Set("/music/jamie".into()), ..Default::default() };
    let mut dom = given.dom();
    let rows = buttons(&mut dom);
    settle(&mut dom);
    let [.., disk, _find, assistant, _taste] = rows[..] else { panic!("{rows:?}") };
    let ways = |dom: &VirtualDom| {
        let text = shown(&dioxus_ssr::render(dom));
        let (_, below) = text.split_once("More ways to start\n").unwrap();
        below.lines().take(3).map(str::to_string).collect::<Vec<_>>()
    };

    click(&mut dom, disk);
    let html = dioxus_ssr::render(&dom);
    assert!(opening_tag(&html, "id=\"first-songs-way\"").contains("tabindex=\"-1\""), "{html}");
    assert!(shown(&html).contains("Skip for now\nNew import\n"), "{html}");
    assert!(html.contains("/music/jamie"), "{html}");
    assert_eq!(ways(&dom), ["Import a playlist", "Find a song", "Ask an AI assistant"]);

    click(&mut dom, assistant);
    let html = dioxus_ssr::render(&dom);
    assert!(shown(&html).contains("Skip for now\nAsk an AI assistant\n"), "{html}");
    assert_eq!(ways(&dom), ["New import", "Find a song", "Import a playlist"]);

    click(&mut dom, assistant);
    let html = dioxus_ssr::render(&dom);
    assert!(opening_tag(&html, "id=\"first-songs-link\"").contains(LINK), "{html}");
    assert_eq!(ways(&dom), ["New import", "Find a song", "Ask an AI assistant"]);
    assert!(given.heard().is_empty(), "{:?}", given.heard());
}

#[test]
fn the_desktop_app_has_no_skip_and_opens_the_website_only_for_the_assistant() {
    let given = Given { place: GuidePlace::DesktopApp, ..Default::default() };
    let mut dom = given.dom();
    let rows = buttons(&mut dom);
    settle(&mut dom);
    let html = dioxus_ssr::render(&dom);
    assert!(!html.contains("Skip for now") && !html.contains("Configure Taste"), "{html}");
    assert!(html.contains("<h3") && !html.contains("<h1"), "{html}");
    let leaves = "Ask an AI assistant (opens the website)";
    let row = opening_tag(&html, &format!("title=\"{leaves}\""));
    assert!(row.contains(&format!("aria-label=\"{leaves}\"")), "{row}");
    assert_eq!(html.matches("(opens the website)").count(), 2, "{html}");
    assert!(shown(&html).contains("\nNew import\n"), "{html}");
    for row in &rows {
        click(&mut dom, *row);
    }
    assert_eq!(given.heard(), ["new import", "find", "website"]);
    assert!(shown(&dioxus_ssr::render(&dom)).starts_with("Your first songs\nImport a playlist\n"));

    let arriving = Given { arriving: Some(Arriving { songs: 2, folder: false }), ..given };
    assert!(shown(&arriving.html()).starts_with("2 songs are being added\nView Activity\n"));
}

#[test]
fn nothing_is_promised_that_the_import_cannot_keep() {
    for first_way in [StartingWay::Playlist, StartingWay::Disk] {
        let html = Given { first_way, ..Default::default() }.html();
        for word in ["ossless", "Fastest", "warming", "acquir", "Acquire", ">MCP<", "Local files"] {
            assert!(!html.contains(word), "{word}: {html}");
        }
    }
}

#[test]
fn a_folder_import_starts_with_untouched_files_and_one_tab_stop() {
    let given = Given {
        first_way: StartingWay::Disk,
        folder: GuideFolder::Set("/music/jamie".into()),
        ..Default::default()
    };
    let mut dom = given.dom();
    let targets = buttons(&mut dom);
    settle(&mut dom);
    let html = dioxus_ssr::render(&dom);
    for (id, chosen) in [("asis", true), ("inplace", false), ("organize", false)] {
        let radio = opening_tag(&html, &format!("id=\"onboarding-disk-mode-{id}\""));
        assert!(radio.contains(&format!("aria-checked=\"{chosen}\"")), "{radio}");
        assert!(radio.contains(if chosen { "tabindex=\"0\"" } else { "tabindex=\"-1\"" }), "{radio}");
    }
    // Skip, scan, another folder.
    click(&mut dom, targets[1]);
    assert_eq!(given.heard(), ["disk RegisterAsIs None"]);

    click(&mut dom, targets[2]);
    click(&mut dom, targets[1]);
    let html = dioxus_ssr::render(&dom);
    assert!(shown(&html).contains("Enter a folder path first."), "{html}");
    assert!(opening_tag(&html, "id=\"first-songs-folder-path\"").contains("aria-invalid=\"true\""), "{html}");
    assert_eq!(given.heard().len(), 1);
}

#[test]
fn without_a_folder_the_scan_leads_to_settings() {
    let given = Given { first_way: StartingWay::Disk, folder: GuideFolder::Missing, ..Default::default() };
    let mut dom = given.dom();
    let targets = buttons(&mut dom);
    settle(&mut dom);
    let text = shown(&dioxus_ssr::render(&dom));
    assert!(text.contains("No personal music folder set yet\nChoose folder in Settings"), "{text}");
    assert!(!text.contains("Scan & review files"), "{text}");
    click(&mut dom, targets[1]);
    assert_eq!(given.heard(), ["settings Library"]);
}

#[test]
fn an_assistant_gets_no_guessed_address() {
    let html = Given { first_way: StartingWay::Assistant, ..Default::default() }.html();
    assert!(!html.contains("/mcp"), "{html}");
    assert!(!html.contains("Copy prompt"), "{html}");
    assert!(html.contains("id=\"onboarding-mcp-client-claude\""), "{html}");
    assert!(html.contains("aria-controls=\"onboarding-mcp-step2-panel\""), "{html}");
    assert!(html.contains("aria-labelledby=\"onboarding-mcp-client-claude\""), "{html}");
}

fn waiting(unread: Option<Unread>, trying: bool) -> (VirtualDom, Rc<RefCell<u32>>) {
    let tried = Rc::new(RefCell::new(0));
    let count = tried.clone();
    let dom = VirtualDom::new_with_props(
        |(unread, trying, count): (Option<Unread>, bool, Rc<RefCell<u32>>)| {
            rsx! { FirstSongsWaiting { unread, trying, on_retry: move |()| *count.borrow_mut() += 1 } }
        },
        (unread, trying, count),
    );
    (dom, tried)
}

#[test]
fn a_library_nobody_has_read_is_never_called_empty() {
    let (mut dom, _) = waiting(None, false);
    dom.rebuild_in_place();
    let html = dioxus_ssr::render(&dom);
    assert!(html.contains("aria-busy=\"true\"") && !html.contains("<button"), "{html}");
    for unread in [None, Some(Unread::Failed), Some(Unread::OfflineOnly)] {
        let (mut dom, _) = waiting(unread, false);
        dom.rebuild_in_place();
        let text = shown(&dioxus_ssr::render(&dom));
        assert!(!text.contains("first songs") && !text.contains("Import"), "{text}");
    }
}

#[test]
fn the_button_beside_the_link_has_room_for_all_it_can_say() {
    let mut pages = vec![Given::default().html()];
    for unread in [None, Some(Unread::Failed), Some(Unread::OfflineOnly)] {
        let (mut dom, _) = waiting(unread, false);
        dom.rebuild_in_place();
        pages.push(dioxus_ssr::render(&dom));
    }
    for html in &pages {
        for word in ["Preview tracks</span>", "Retry</span>", "Go online</span>"] {
            assert!(html.contains(word), "{word} in {html}");
        }
    }
    assert!(pages[0].contains("Preview tracks<svg"), "the arrow stays with its word: {}", pages[0]);
}

#[test]
fn a_failed_read_says_why_and_can_be_tried_again() {
    for (unread, reason, action) in [
        (Unread::Failed, "Your songs could not be loaded. Check the connection and try again.", "Retry"),
        (Unread::OfflineOnly, "Offline only is on. Go online to see your songs.", "Go online"),
    ] {
        let (mut dom, tried) = waiting(Some(unread), false);
        let button = element_with(&mut dom, "class", "bg-beet-leaf-solid");
        let text = shown(&dioxus_ssr::render(&dom));
        assert!(text.contains(reason) && text.contains(action), "{text}");
        click(&mut dom, button);
        assert_eq!(*tried.borrow(), 1);

        let (mut dom, tried) = waiting(Some(unread), true);
        let button = element_with(&mut dom, "class", "bg-beet-leaf-solid");
        click(&mut dom, button);
        assert_eq!(*tried.borrow(), 0, "it is already trying");
    }
}

#[test]
fn a_known_reason_stands_in_place_of_the_general_one_but_not_of_offline_only() {
    let says = |unread| {
        let mut dom = VirtualDom::new_with_props(
            |unread: Unread| {
                rsx! { FirstSongsWaiting { unread, why: "Your sign-in ended.", on_retry: |()| {} } }
            },
            unread,
        );
        dom.rebuild_in_place();
        shown(&dioxus_ssr::render(&dom))
    };
    let failed = says(Unread::Failed);
    assert!(failed.contains("Your sign-in ended.") && !failed.contains("could not be loaded"), "{failed}");
    let offline = says(Unread::OfflineOnly);
    assert!(offline.contains("Offline only is on.") && !offline.contains("sign-in"), "{offline}");
}

#[test]
fn an_empty_library_list_offers_the_same_ways_in_the_same_order() {
    let mut dom = VirtualDom::new(|| {
        rsx! {
            LibraryEmptyActions {
                on_import_playlist: EventHandler::new(|()| {}),
                on_import_disk: |_| {},
                on_find: |_| {},
                find_href: "/search",
            }
        }
    });
    dom.rebuild_in_place();
    let web = dioxus_ssr::render(&dom);
    assert_eq!(
        shown(&web).lines().collect::<Vec<_>>(),
        ["Import a playlist", "New import", "Find a song"]
    );
    assert!(opening_tag(&web, "href=\"/search\"").starts_with("<a "), "{web}");
}

#[test]
fn a_link_is_trimmed_and_blank_is_none() {
    assert_eq!(normalize_playlist_url(" \t\n "), None);
    assert_eq!(normalize_playlist_url(&format!("  {LINK} ")), Some(LINK.into()));
}

/// Home while the library changes under the guide.
#[derive(Clone, Copy)]
struct Library {
    has_songs: Signal<Option<bool>>,
    arriving: Signal<bool>,
    offline_only: Signal<bool>,
    link: Signal<String>,
    hold: GuideHold,
}

struct Home {
    dom: VirtualDom,
    library: Library,
    guide: ElementId,
}

impl Home {
    fn new(link: &'static str, first_way: StartingWay) -> Self {
        type Place = Rc<RefCell<Option<Library>>>;
        let place = Place::default();
        let mut dom = VirtualDom::new_with_props(
            |(link, first_way, place): (&'static str, StartingWay, Place)| {
                let link = use_signal(|| link.to_string());
                let hold = GuideHold::use_new(link, || false);
                let has_songs = use_signal(|| Some(false));
                let arriving = use_signal(|| false);
                let offline_only = use_signal(|| false);
                place.replace(Some(Library { has_songs, arriving, offline_only, link, hold }));
                let stands = hold.stands(has_songs());
                rsx! {
                    if offline_only() {
                        "downloads"
                    } else if stands && hold.settles(arriving()) {
                        GuideSettling { hold, "bars" }
                    } else if stands {
                        FirstSongs {
                            link,
                            hold,
                            first_way,
                            arriving: arriving().then_some(Arriving { songs: 3, folder: false }),
                            folder: GuideFolder::Set("/music/jamie".into()),
                            on_preview: |_| {},
                            on_find: |_| {},
                            on_activity: |_| {},
                            on_settings: |_| {},
                        }
                    } else {
                        "shelves"
                    }
                }
            },
            (link, first_way, place.clone()),
        );
        dom.rebuild_in_place();
        settle(&mut dom);
        let guide = listening(&dom, "onfocusin")[0];
        let library = place.borrow().unwrap();
        Self { dom, library, guide }
    }

    fn tell(&mut self, change: impl FnOnce(Library)) {
        let library = self.library;
        self.dom.in_scope(ScopeId::APP, || change(library));
        settle(&mut self.dom);
    }

    fn says(&mut self, has_songs: Option<bool>) -> &'static str {
        self.tell(|mut library| library.has_songs.set(has_songs));
        self.shows()
    }

    fn shows(&self) -> &'static str {
        let html = dioxus_ssr::render(&self.dom);
        ["bars", "shelves", "downloads", "guide"]
            .into_iter()
            .find(|part| html.contains(if *part == "guide" { "id=\"first-songs\"" } else { part }))
            .unwrap()
    }

    async fn wait(&mut self, ms: u64) {
        let end = tokio::time::Instant::now() + std::time::Duration::from_millis(ms);
        while tokio::time::timeout_at(end, self.dom.wait_for_work()).await.is_ok() {
            self.dom.render_immediate(&mut dioxus::core::NoOpMutations);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_guide_nobody_uses_makes_way_for_whatever_comes() {
    for has_songs in [Some(true), None] {
        let mut home = Home::new("", StartingWay::Playlist);
        assert_eq!(home.shows(), "guide");
        assert_eq!(home.says(has_songs), "shelves");
    }
}

#[tokio::test(start_paused = true)]
async fn a_link_or_a_path_in_its_field_keeps_the_guide_whatever_the_library_does() {
    let mut home = Home::new(LINK, StartingWay::Playlist);
    for has_songs in [None, Some(true), None, Some(false), Some(true)] {
        assert_eq!(home.says(has_songs), "guide", "{has_songs:?}");
        home.wait(10_000).await;
        assert_eq!(home.shows(), "guide", "{has_songs:?}");
    }
    home.tell(|mut library| library.link.set("  ".into()));
    assert_eq!(home.shows(), "shelves");

    let mut home = Home::new("", StartingWay::Disk);
    // Without Skip the button for another folder comes after the scan.
    let another = listening(&home.dom, "onclick")[1];
    click(&mut home.dom, another);
    let field = listening(&home.dom, "oninput")[1];
    type_words(&mut home.dom, field, "/srv/music");
    home.wait(10_000).await;
    assert_eq!(home.says(Some(true)), "guide");
    type_words(&mut home.dom, field, "");
    home.wait(1_000).await;
    assert_eq!(home.shows(), "guide", "a key was pressed just now");
    home.wait(1_000).await;
    assert_eq!(home.shows(), "shelves", "nothing is left in the field");
}

#[tokio::test(start_paused = true)]
async fn a_touch_or_the_focus_in_the_guide_keeps_it_too() {
    let mut home = Home::new("", StartingWay::Playlist);
    let guide = home.guide;
    press_escape(&mut home.dom, guide);
    home.wait(1_000).await;
    press_escape(&mut home.dom, guide);
    assert_eq!(home.says(None), "guide");
    home.wait(1_000).await;
    assert_eq!(home.shows(), "guide", "touched a second ago");
    home.wait(1_000).await;
    assert_eq!(home.shows(), "shelves");

    let mut home = Home::new("", StartingWay::Playlist);
    let guide = home.guide;
    focus_in(&mut home.dom, guide);
    assert_eq!(home.says(Some(true)), "guide");
    home.wait(60_000).await;
    assert_eq!(home.shows(), "guide", "a listener rests on a button");
    focus_out(&mut home.dom, guide);
    assert_eq!(home.shows(), "guide", "on the way to the next button");
    home.wait(2_000).await;
    assert_eq!(home.shows(), "shelves");
}

#[tokio::test(start_paused = true)]
async fn a_skipped_guide_stays_for_the_focus_and_not_for_a_link_nobody_sees() {
    let mut home = Home::new(LINK, StartingWay::Playlist);
    home.tell(|library| library.hold.fold(true));
    let guide = home.guide;
    focus_in(&mut home.dom, guide);
    assert_eq!(home.says(Some(true)), "guide");
    focus_out(&mut home.dom, guide);
    home.wait(2_000).await;
    assert_eq!(home.shows(), "shelves");
}

#[tokio::test(start_paused = true)]
async fn a_guide_sent_away_from_above_the_music_goes_with_all_that_is_in_it() {
    let mut home = Home::new(LINK, StartingWay::Playlist);
    let guide = home.guide;
    focus_in(&mut home.dom, guide);
    assert_eq!(home.says(Some(true)), "guide");
    home.tell(|library| library.hold.leave());
    assert_eq!(home.shows(), "shelves");
    home.wait(5_000).await;
    assert_eq!(home.shows(), "shelves");
}

#[tokio::test(start_paused = true)]
async fn grey_bars_take_the_place_of_music_for_three_seconds_at_most() {
    let mut home = Home::new("", StartingWay::Playlist);
    assert_eq!(home.says(Some(true)), "shelves");
    home.tell(|mut library| library.arriving.set(true));
    assert_eq!(home.says(Some(false)), "bars");
    home.wait(2_500).await;
    assert_eq!(home.shows(), "bars");
    home.wait(1_000).await;
    assert_eq!(home.shows(), "guide", "the import still runs");

    assert_eq!(home.says(Some(true)), "shelves");
    assert_eq!(home.says(Some(false)), "bars");
    assert_eq!(home.says(Some(true)), "shelves", "the songs are back");
}

#[tokio::test(start_paused = true)]
async fn a_guide_that_was_shown_since_the_music_went_never_becomes_grey_bars() {
    let mut home = Home::new("", StartingWay::Playlist);
    assert_eq!(home.says(Some(true)), "shelves");
    assert_eq!(home.says(Some(false)), "guide");
    home.tell(|mut library| library.arriving.set(true));
    assert_eq!(home.shows(), "guide");

    let mut home = Home::new(LINK, StartingWay::Playlist);
    assert_eq!(home.says(Some(true)), "guide", "above the music");
    home.tell(|mut library| library.arriving.set(true));
    assert_eq!(home.says(Some(false)), "guide");
}

#[tokio::test(start_paused = true)]
async fn the_focus_a_closed_window_gives_back_does_not_keep_the_guide() {
    let mut home = Home::new(LINK, StartingWay::Playlist);
    let guide = home.guide;
    focus_in(&mut home.dom, guide);
    home.tell(|library| library.hold.imported("https://example.com/another"));
    assert_eq!(*home.library.link.peek(), LINK, "that link is still to be sent");
    home.tell(|library| library.hold.imported(LINK));
    assert_eq!(*home.library.link.peek(), "");
    focus_in(&mut home.dom, guide);
    assert_eq!(home.says(Some(true)), "shelves");
}

#[tokio::test(start_paused = true)]
async fn offline_only_takes_the_focus_out_of_the_guide_and_leaves_the_link() {
    for (link, after) in [("", "shelves"), (LINK, "guide")] {
        let mut home = Home::new(link, StartingWay::Playlist);
        let guide = home.guide;
        focus_in(&mut home.dom, guide);
        home.tell(|mut library| library.offline_only.set(true));
        assert_eq!(home.says(Some(true)), "downloads");
        home.tell(|mut library| library.offline_only.set(false));
        assert_eq!(home.shows(), after);
    }
}

#[test]
fn a_late_answer_needs_no_page() {
    let Home { dom, library, .. } = Home::new(LINK, StartingWay::Playlist);
    drop(dom);
    library.hold.imported(LINK);
}

/// A page that took the focused button away and said nothing: the focus is not in the guide.
struct FocusElsewhere(dioxus::signals::Owner);

struct Answer(bool);

impl Evaluator for Answer {
    fn send(&self, _: serde_json::Value) -> Result<(), EvalError> {
        Ok(())
    }

    fn poll_recv(&mut self, _: &mut Context<'_>) -> Poll<Result<serde_json::Value, EvalError>> {
        Poll::Pending
    }

    fn poll_join(&mut self, _: &mut Context<'_>) -> Poll<Result<serde_json::Value, EvalError>> {
        Poll::Ready(Ok(self.0.into()))
    }
}

impl Document for FocusElsewhere {
    fn eval(&self, _: String) -> Eval {
        Eval::new(self.0.insert(Box::new(Answer(false)) as Box<dyn Evaluator>))
    }
}

#[tokio::test(start_paused = true)]
async fn a_focus_the_page_has_lost_does_not_keep_the_guide_above_the_music() {
    // View Activity of the desktop app goes with the last song on its way.
    let mut home = Home::new("", StartingWay::Playlist);
    home.dom.in_scope(ScopeId::ROOT, || {
        provide_context(Rc::new(FocusElsewhere(Default::default())) as Rc<dyn Document>)
    });
    home.tell(|mut library| library.arriving.set(true));
    let guide = home.guide;
    focus_in(&mut home.dom, guide);
    home.wait(5_000).await;
    home.tell(|mut library| {
        library.arriving.set(false);
        library.has_songs.set(Some(true));
    });
    assert_eq!(home.shows(), "guide", "the usual moment first");
    home.wait(2_000).await;
    assert_eq!(home.shows(), "shelves");
}

#[test]
fn the_main_button_of_a_panel_comes_first_for_tab_and_screen_readers() {
    let folder = GuideFolder::Set("/music/jamie".into());
    let html = Given { first_way: StartingWay::Disk, folder, ..Given::default() }.html();
    let at = |words: &str| html.find(words).unwrap_or_else(|| panic!("{words} in {html}"));
    assert!(at("Scan &#38; review files") < at("Use another folder"));
}
