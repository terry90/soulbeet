use std::{cell::RefCell, rc::Rc};

use dioxus::core::{DynamicNode, ElementId, TemplateAttribute, TemplateNode};

use super::*;
use crate::components::simple::{click, element_with, listeners, opening_tag, settle, submit_form};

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
    let hold = GuideHold::use_new(link);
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
            folded: given.folded,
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
            on_website: (!website).then(|| EventHandler::new(move |way: StartingWay| say.call(format!("website {way:?}")))),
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
            text.push_str(words.trim());
            text.push('\n');
        }
    }
    text.replace("&#38;", "&")
}

/// Everything that can be clicked in a freshly built `dom`, in the order of the page.
fn buttons(dom: &mut VirtualDom) -> Vec<ElementId> {
    fn walk(dom: &VirtualDom, node: &VNode, parts: &[TemplateNode], found: &mut Vec<ElementId>) {
        for part in parts {
            match part {
                TemplateNode::Element { attrs, children, .. } => {
                    for attr in *attrs {
                        let TemplateAttribute::Dynamic { id } = attr else { continue };
                        if node.dynamic_attrs[*id].iter().any(|attr| attr.name == "onclick") {
                            found.extend(node.mounted_dynamic_attribute(*id, dom));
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
    dom.rebuild_in_place();
    let page = dom.base_scope().root_node();
    let mut found = Vec::new();
    walk(dom, page, page.template.roots, &mut found);
    found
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
        "Import from disk",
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
        for word in ["Your first songs", "Skip for now", "Show getting started", "View Activity"] {
            assert!(html.contains(word), "{word} holds its room: {html}");
        }
        assert_eq!(text.contains("Import a playlist"), !folded, "{text}");
        assert!(text.contains("Find a song"), "{text}");
        click(&mut dom, button);
        assert_eq!(given.heard(), [asked]);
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
    assert!(shown(&html).contains("Skip for now\nImport from disk\n"), "{html}");
    assert!(html.contains("/music/jamie"), "{html}");
    assert_eq!(ways(&dom), ["Import a playlist", "Find a song", "Ask an AI assistant"]);

    click(&mut dom, assistant);
    let html = dioxus_ssr::render(&dom);
    assert!(shown(&html).contains("Skip for now\nAsk an AI assistant\n"), "{html}");
    assert_eq!(ways(&dom), ["Import from disk", "Find a song", "Import a playlist"]);

    click(&mut dom, assistant);
    let html = dioxus_ssr::render(&dom);
    assert!(opening_tag(&html, "id=\"first-songs-link\"").contains(LINK), "{html}");
    assert_eq!(ways(&dom), ["Import from disk", "Find a song", "Ask an AI assistant"]);
    assert!(given.heard().is_empty(), "{:?}", given.heard());
}

#[test]
fn the_desktop_app_has_no_skip_and_opens_the_website_for_the_other_ways() {
    let given = Given { place: GuidePlace::DesktopApp, ..Default::default() };
    let mut dom = given.dom();
    let rows = buttons(&mut dom);
    settle(&mut dom);
    let html = dioxus_ssr::render(&dom);
    assert!(!html.contains("Skip for now") && !html.contains("Configure Taste"), "{html}");
    assert!(html.contains("<h3") && !html.contains("<h1"), "{html}");
    for name in ["Import from disk (opens the website)", "Ask an AI assistant (opens the website)"] {
        let row = opening_tag(&html, &format!("title=\"{name}\""));
        assert!(row.contains(&format!("aria-label=\"{name}\"")), "{row}");
    }
    for row in &rows {
        click(&mut dom, *row);
    }
    assert_eq!(given.heard(), ["website Disk", "find", "website Assistant"]);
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
    // Skip, another folder, scan.
    click(&mut dom, targets[2]);
    assert_eq!(given.heard(), ["disk RegisterAsIs None"]);

    click(&mut dom, targets[1]);
    click(&mut dom, targets[2]);
    let html = dioxus_ssr::render(&dom);
    assert!(shown(&html).contains("Enter a folder path on your server before scanning."), "{html}");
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
fn a_failed_read_says_why_and_can_be_tried_again() {
    for (unread, reason, action) in [
        (Unread::Failed, "Your songs could not be loaded. Check the connection and try again.", "Retry"),
        (Unread::OfflineOnly, "Offline Only is on. Go online to see your songs.", "Go online"),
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
fn an_empty_library_list_offers_the_same_ways_in_the_same_order() {
    let draw = |disk_leaves| {
        let mut dom = VirtualDom::new_with_props(
            |disk_leaves: bool| {
                rsx! {
                    LibraryEmptyActions {
                        on_import_playlist: |_| {},
                        on_import_disk: |_| {},
                        disk_leaves,
                        on_find: |_| {},
                        find_href: (!disk_leaves).then(|| "/search".to_string()),
                    }
                }
            },
            disk_leaves,
        );
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    };
    let web = draw(false);
    assert_eq!(
        shown(&web).lines().collect::<Vec<_>>(),
        ["Import a playlist", "Import from disk", "Find a song"]
    );
    assert!(opening_tag(&web, "href=\"/search\"").starts_with("<a "), "{web}");
    assert!(draw(true).contains("title=\"Import from disk (opens the website)\""));
}

#[test]
fn a_link_is_trimmed_and_blank_is_none() {
    assert_eq!(normalize_playlist_url(" \t\n "), None);
    assert_eq!(normalize_playlist_url(&format!("  {LINK} ")), Some(LINK.into()));
}

#[test]
fn a_guide_with_something_typed_in_it_keeps_its_place_until_it_is_done() {
    #[component]
    fn Page() -> Element {
        let mut link = use_signal(|| LINK.to_string());
        let hold = GuideHold::use_new(link);
        rsx! {
            p { if hold.holds() { "held" } else { "free" } }
            button { onclick: move |_| hold.release() }
            button { onclick: move |_| hold.typing() }
            button { onclick: move |_| link.set("  ".into()) }
        }
    }
    let mut dom = VirtualDom::new(Page);
    let [done, typing, cleared] = buttons(&mut dom)[..] else { panic!() };
    settle(&mut dom);
    let says = |dom: &VirtualDom| dioxus_ssr::render(dom).contains("held");
    assert!(says(&dom), "the link came from an earlier visit");
    click(&mut dom, done);
    assert!(!says(&dom));
    click(&mut dom, typing);
    assert!(says(&dom));
    click(&mut dom, cleared);
    settle(&mut dom);
    assert!(!says(&dom));
}

#[test]
fn a_guide_that_leaves_under_the_pointer_is_not_in_use_for_ever() {
    #[component]
    fn Touched(hold: GuideHold) -> Element {
        use_future(move || async move { hold.touch() });
        rsx! {}
    }
    #[component]
    fn Page() -> Element {
        let hold = GuideHold::use_new(use_signal(String::new));
        let mut there = use_signal(|| true);
        use_future(move || async move {
            crate::sleep_ms(500).await;
            there.set(false);
        });
        rsx! {
            p { if hold.holds() { "held" } else { "free" } }
            if there() { Touched { hold } }
        }
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .start_paused(true)
        .build()
        .unwrap();
    runtime.block_on(async {
        let mut dom = VirtualDom::new(Page);
        dom.rebuild_in_place();
        for (ms, says) in [(400, "held"), (4_000, "free")] {
            let end = tokio::time::Instant::now() + std::time::Duration::from_millis(ms);
            while tokio::time::timeout_at(end, dom.wait_for_work()).await.is_ok() {
                dom.render_immediate(&mut dioxus::core::NoOpMutations);
            }
            let html = dioxus_ssr::render(&dom);
            assert!(html.contains(says), "after {ms} ms: {html}");
        }
    });
}

#[test]
fn a_late_answer_takes_only_its_own_link_and_needs_no_page() {
    type Place = Rc<RefCell<Option<Signal<String>>>>;
    let place = Place::default();
    let mut dom = VirtualDom::new_with_props(
        |place: Place| {
            place.replace(Some(use_signal(|| format!(" {LINK} "))));
            rsx! {}
        },
        place.clone(),
    );
    dom.rebuild_in_place();
    let link = place.borrow().unwrap();
    dom.in_scope(ScopeId::ROOT, || {
        forget_link(link, "https://example.com/another");
        assert_eq!(link.peek().trim(), LINK);
        forget_link(link, LINK);
        assert_eq!(*link.peek(), "");
    });
    drop(dom);
    forget_link(link, LINK);
}
