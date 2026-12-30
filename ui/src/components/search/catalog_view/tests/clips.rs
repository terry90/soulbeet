//! Where the button for a clip stands. What it does is tested beside it.

use dioxus_ssr::render;
use shared::catalog_search::ArtistPage;
use shared::clips::{ClipAddress, ClipAnswer, ClipAsk, ClipOf, ClipState};

use super::*;
use crate::components::search::use_catalog_search;
use crate::components::simple::testing::{come_into_view, listening_now, opening_tag};
use crate::{use_clip_host, ClipPlayer, PlayerContext, PlayerState};

thread_local! {
    static SOUGHT: RefCell<Vec<ClipAsk>> = const { RefCell::new(Vec::new()) };
}

fn use_clips_of_nobody() {
    let state = use_signal(PlayerState::default);
    let (pos, dur, offline) = (use_signal(|| 0.0), use_signal(|| 0.0), use_memo(|| false));
    let player = use_hook(|| PlayerContext::new(state, pos, dur, offline, Callback::new(|_| {})));
    let backend = ClipPlayer {
        start: use_callback(|_| {}),
        sound: use_callback(|_| {}),
        stop: use_callback(|_| {}),
    };
    let find = use_callback(|ask: ClipAsk| {
        let clips = ask.keys.iter().cloned().map(clip_of).collect();
        SOUGHT.with_borrow_mut(|sought| sought.push(ask));
        Box::pin(async { Some(ClipAnswer { clips }) }) as Pending<Option<ClipAnswer>>
    });
    use_clip_host(player, backend, || true, None, find);
}

/// Tidal Memory has only one of another edition.
fn clip_of(key: String) -> ClipOf {
    let address = ClipAddress::new("https://clips.example.test/1".into());
    let other_edition = key.ends_with("Tidal Memory").then(|| "Driftwood Codes (Live)".to_string());
    ClipOf { key, state: ClipState::Ready { address, seconds: 30, other_edition } }
}

fn songs() -> Vec<CatalogTrack> {
    let named = |title: &str| CatalogTrack { key: Some(format!("key of {title}")), ..track(title, None) };
    ["Tidal Memory", "Rust and Salt"].map(named).to_vec()
}

fn results() -> Element {
    use_app();
    use_clips_of_nobody();
    let search = use_catalog_search(use_callback(|_: (CatalogAsk, u32)| {
        let found = shared::metadata::UnifiedCatalogSearch {
            query: "tidal".into(),
            provider: CatalogProvider::Deezer,
            fallback_used: false,
            tracks: songs(),
            albums: vec![album("Driftwood Codes")],
            artists: vec![],
            unanswered: vec![],
            pending: vec![],
            stage: 0,
        };
        Box::pin(async move { Ok(found.into()) }) as Pending<Result<CatalogAnswer, _>>
    }));
    use_hook(|| search.search("tidal", None, 0));
    let has_answer = search.state().read().answer().is_some();
    rsx! {
        CatalogResults {
            filter: SearchFilter::All,
            search,
            waiting: false,
            songs: if has_answer { songs() } else { vec![] },
            albums: if has_answer { vec![album("Driftwood Codes")] } else { vec![] },
            on_try_sources: |()| {},
            on_settings: |()| {},
            on_show_all: |()| {},
        }
    }
}

fn artist_page() -> Element {
    use_app();
    use_clips_of_nobody();
    let artist = CatalogArtist {
        id: "deezer:artist:1".into(),
        name: "Static Harbor".into(),
        disambiguation: None,
        picture_url: None,
        fan_count: None,
        mbid: None,
        provider: CatalogProvider::Deezer,
    };
    let catalog = ArtistCatalog {
        artist,
        provider: CatalogProvider::Deezer,
        top_tracks: songs(),
        albums: vec![album("Driftwood Codes")],
        albums_complete: true,
        singles_complete: true,
        others: vec![],
        stage: 0,
        pending: vec![],
    };
    let mut page = ArtistPage::default();
    page.take(catalog);
    rsx! {
        CatalogArtistPage {
            name: "Static Harbor",
            page,
            miss: None,
            back: "Search",
            on_back: |()| {},
            on_retry: |()| {},
            on_settings: |()| {},
            releases: None,
            on_releases: |_| {},
            on_albums_seen: |()| {},
            on_late: |()| {},
        }
    }
}

fn album_page() -> Element {
    use_app();
    use_clips_of_nobody();
    rsx! { CatalogAlbumPage { album: album("Driftwood Codes"), tracks: songs() } }
}

#[tokio::test(start_paused = true)]
async fn every_list_of_songs_has_the_button_and_albums_have_none() {
    type Page = fn() -> Element;
    let pages: [(Page, Option<&str>); 3] =
        [(results, Some("tidal")), (artist_page, None), (album_page, None)];
    for (page, words) in pages {
        SOUGHT.take();
        crate::monotonic_ms();
        let mut dom = VirtualDom::new(page);
        dom.rebuild_in_place();
        settle(&mut dom);
        let html = render(&dom);
        for (title, buttons) in [("Tidal Memory", 1), ("Rust and Salt", 1), ("Driftwood Codes", 0)] {
            assert_eq!(html.matches(&format!("aria-label=\"Preview {title}\"")).count(), buttons, "{html}");
        }
        for element in listening_now(&dom, "visible") {
            come_into_view(&mut dom, element);
        }
        tokio::time::advance(std::time::Duration::from_millis(401)).await;
        settle(&mut dom);
        let sought = SOUGHT.take();
        assert_eq!(sought.len(), 1, "one question for the page");
        assert_eq!(sought[0].keys, ["key of Tidal Memory", "key of Rust and Salt"]);
        assert_eq!(sought[0].words.as_deref(), words);
    }
}

#[tokio::test(start_paused = true)]
async fn the_second_line_names_another_edition_from_the_press_until_the_clip_is_over() {
    const NOTICE: &str = "Preview from another edition: Driftwood Codes (Live)";
    for page in [results as fn() -> Element, artist_page, album_page] {
        crate::monotonic_ms();
        let mut dom = VirtualDom::new(page);
        dom.rebuild_in_place();
        settle(&mut dom);
        for element in listening_now(&dom, "visible") {
            come_into_view(&mut dom, element);
        }
        tokio::time::advance(std::time::Duration::from_millis(401)).await;
        settle(&mut dom);
        let press = |dom: &mut VirtualDom, row: usize| {
            let seen = listening_now(dom, "visible");
            let buttons: Vec<_> = listening_now(dom, "click").into_iter().filter(|it| seen.contains(it)).collect();
            click(dom, buttons[row]);
            render(dom)
        };
        let html = render(&dom);
        assert_eq!(html.matches(NOTICE).count(), 1);
        let id = opening_tag(&html, "aria-describedby").split("aria-describedby=\"").nth(1).unwrap().split('"').next().unwrap();
        assert!(html.contains(&format!("id=\"{id}\" hidden=true>{NOTICE}<")), "read out before the press");

        let html = press(&mut dom, 0);
        assert_eq!(html.matches(NOTICE).count(), 2);
        assert!(opening_tag(&html, "absolute inset-x-0 top-0").contains("aria-hidden=\"true\""), "the button says it already");
        // What was there keeps the height of the line and cannot be reached.
        assert_eq!(html.matches("class=\"invisible\"").count(), 1);
        let html = press(&mut dom, 0);
        assert_eq!(html.matches(NOTICE).count(), 1);
        assert!(!html.contains("class=\"invisible\""));

        let html = press(&mut dom, 1);
        assert!(!html.contains("class=\"invisible\"") && html.contains("Stop preview of Rust and Salt"), "it is of this edition");
    }
}
