//! Search of the desktop app. The library on this device answers at once, the catalog of the server
//! a moment later.

mod library;

use client_core::catalog::catalog_miss;
use client_core::models::{LocalAlbum, RemoteCatalogTrack};
use client_core::SoulbeetCore;
use dioxus::prelude::*;
use shared::catalog_search::{CatalogAnswer, CatalogAsk, CatalogMiss, CatalogTrouble};
use shared::download::DownloadQuery;
use shared::metadata::{
    ArtistCatalog, CatalogAlbum, CatalogAlbumDetail, CatalogProvider, CatalogTrack,
};
use shared::search_norm::album_dedup_key;
use soulbeet_i18n::{use_i18n, Translator};
use ui::{
    catalog_page, use_catalog_search, use_player, CatalogActions, CatalogAlbumPage,
    CatalogArtistPage, CatalogResults, CatalogSlot, CatalogSongPage, DirectSearchPage,
    DownloadOptions, FolderCheck, IconSearch, NoticeCard, PageMiss, Pending, SearchBack,
    SearchCommandSet, SearchField, SearchFilter, SearchHead, SearchTabs, StudioNavSection,
};

use crate::desktop_state::{
    load_cached_track_ids, load_pending_discovery_map, load_tracks_for_album,
    local_track_to_player_track, remote_track_acquire_key, use_desktop_studio,
};
use crate::local_album::LocalAlbumDetail;
use crate::source_picks::SourcePicks;
use library::{LibraryArtistPage, LibraryResults};

/// A page over the results.
#[derive(Debug, Clone, PartialEq)]
struct Page {
    request: u64,
    miss: Option<PageMiss>,
    shows: PageOf,
}

#[derive(Debug, Clone, PartialEq)]
enum PageOf {
    LibraryArtist {
        id: String,
        name: String,
    },
    LibraryAlbum {
        id: String,
        name: String,
    },
    Artist {
        id: String,
        name: String,
        catalog: Option<ArtistCatalog>,
    },
    Album {
        album: CatalogAlbum,
        tracks: Option<Vec<CatalogTrack>>,
    },
    Song(CatalogTrack),
}

impl PageOf {
    fn name(&self, t: Translator) -> String {
        let (name, else_name) = match self {
            Self::LibraryArtist { name, .. } | Self::Artist { name, .. } => {
                (name, t.library_sort_artist())
            }
            Self::LibraryAlbum { name, .. } => (name, t.library_sort_album()),
            Self::Album { album, .. } => (&album.title, t.library_sort_album()),
            Self::Song(track) => (&track.title, t.nav_search()),
        };
        if name.trim().is_empty() {
            else_name.to_string()
        } else {
            name.clone()
        }
    }

    /// It is on this device, so it needs no server.
    fn is_local(&self) -> bool {
        matches!(self, Self::LibraryArtist { .. } | Self::LibraryAlbum { .. })
    }
}

/// Where Search was left, so that Download options can go back to its album.
#[derive(Clone, Copy, PartialEq)]
struct SearchPlace {
    query: Signal<String>,
    /// The page of Direct search is shown.
    is_direct: Signal<bool>,
    pages: Signal<Vec<Page>>,
    requests: CopyValue<u64>,
    /// The row that opened the first page, and once that page is left the row to go back to.
    opened_by: CopyValue<Option<String>>,
    returned: Signal<Option<String>>,
    ask: Callback<u64>,
}

impl SearchPlace {
    /// Shows a page over the one that is open. `row` is what was pressed, `known` that nothing has
    /// to be asked for it.
    fn open(self, shows: PageOf, row: Option<String>, known: bool) {
        let (mut pages, mut requests, mut opened_by) = (self.pages, self.requests, self.opened_by);
        self.set_direct(false);
        let request = *requests.peek() + 1;
        requests.set(request);
        if pages.peek().is_empty() {
            opened_by.set(row);
        }
        pages.write().push(Page {
            request,
            miss: None,
            shows,
        });
        if !known {
            self.ask.call(request);
        }
    }

    fn back(self) {
        let (mut pages, mut returned) = (self.pages, self.returned);
        if pages.peek().len() == 1 {
            returned.set(self.opened_by.peek().clone());
        }
        pages.write().pop();
    }

    /// Back to the results.
    fn close(self) {
        let mut pages = self.pages;
        if !pages.peek().is_empty() {
            pages.write().clear();
        }
    }

    fn forget(self) {
        let mut query = self.query;
        self.close();
        self.set_direct(false);
        query.set(String::new());
    }

    fn set_direct(self, now: bool) {
        let mut is_direct = self.is_direct;
        if *is_direct.peek() != now {
            is_direct.set(now);
        }
    }
}

/// An answer belongs to the page that asked, whatever was opened over it since.
fn answer_page(pages: &mut [Page], request: u64, answer: Result<PageOf, CatalogTrouble>) {
    if let Some(page) = pages.iter_mut().find(|page| page.request == request) {
        page.miss = answer
            .as_ref()
            .err()
            .map(|trouble| PageMiss::from(*trouble));
        if let Ok(shows) = answer {
            page.shows = shows;
        }
    }
}

async fn ask_catalog(core: &SoulbeetCore, shows: PageOf) -> Result<PageOf, CatalogTrouble> {
    match shows {
        PageOf::Album { album, .. } => {
            let answer = core.get_remote_album(&album.id);
            let detail = catalog_page(async { answer.await.map_err(|error| catalog_miss(&error)) });
            let CatalogAlbumDetail { album, tracks } = detail.await?.into();
            let tracks = Some(tracks);
            Ok(PageOf::Album { album, tracks })
        }
        PageOf::Artist { id, name, .. } => {
            let named = Some(name.as_str()).filter(|name| !name.trim().is_empty());
            let answer = core.get_remote_artist(&id, named);
            let detail = catalog_page(async { answer.await.map_err(|error| catalog_miss(&error)) });
            let catalog: ArtistCatalog = detail.await?.ok_or(CatalogTrouble::NotThere)?.into();
            Ok(PageOf::Artist {
                id,
                name: catalog.artist.name.clone(),
                catalog: Some(catalog),
            })
        }
        known => Ok(known),
    }
}

/// The album in the library that the catalog calls `album`.
async fn owned_album(core: &SoulbeetCore, album: &CatalogAlbum) -> Option<LocalAlbum> {
    let wanted = album_dedup_key(&album.artist, &album.title);
    let found = core.search_local(&album.title, 100).await.ok()?;
    (found.local_albums.into_iter())
        .find(|owned| album_dedup_key(&owned.artist_name, &owned.name) == wanted)
}

/// The place in Search, and what the rows of the catalog do. Belongs to the shell, as Download
/// options does: a download goes on when Search is left, and the library shows the catalog too.
pub fn use_catalog(on_open_settings: Callback<()>) {
    let t = use_i18n();
    let mut studio = use_desktop_studio();
    let player = use_player();
    let picks: SourcePicks = use_context();
    let folder = ui::use_folder_answer();
    let albums = ui::use_album_asks();

    let query = use_signal(String::new);
    let is_direct = use_signal(|| false);
    let pages = use_signal(Vec::<Page>::new);
    let returned = use_signal(|| None::<String>);
    let requests = use_hook(|| CopyValue::new(0));
    let opened_by = use_hook(|| CopyValue::new(None));
    let ask = use_callback(move |request: u64| {
        let mut pages = pages;
        let shows = (pages.write().iter_mut())
            .find(|page| page.request == request)
            .map(|page| {
                if let Some(miss) = &mut page.miss {
                    miss.asking = true;
                }
                page.shows.clone()
            });
        let Some(shows) = shows else {
            return;
        };
        let core = studio.core.peek().clone();
        spawn(async move {
            let answer = match core {
                Some(core) => ask_catalog(&core, shows).await,
                None => Err(CatalogTrouble::NotConnected),
            };
            answer_page(&mut pages.write(), request, answer);
        });
    });
    let place = use_context_provider(|| SearchPlace {
        query,
        is_direct,
        pages,
        requests,
        opened_by,
        returned,
        ask,
    });

    // The pages are part of Search, wherever they are asked for.
    let mut pressed = use_hook(|| CopyValue::new(None::<String>));
    let mut show = move |shows: PageOf, row: Option<String>, known: bool| {
        let row = pressed.take().or(row);
        if player.offline_only() && !shows.is_local() {
            studio.notices.show(t.search_held_offline().into());
            return;
        }
        if *studio.active_section.peek() != StudioNavSection::Search {
            place.forget();
            studio.active_section.set(StudioNavSection::Search);
        }
        place.open(shows, row, known);
    };
    let play_album = use_callback(move |album: CatalogAlbum| {
        let Some(core) = studio.core.peek().clone() else {
            return;
        };
        let choice = player.music_choice();
        spawn(async move {
            let mut owned = owned_album(&core, &album).await;
            if owned.is_none() {
                // It has just come, and this device does not know of it yet.
                let _ = core.sync_now(false).await;
                owned = owned_album(&core, &album).await;
            }
            let Some(owned) = owned else {
                studio.notices.show(t.downloads_problem_not_listed().into());
                return;
            };
            let tracks = load_tracks_for_album(&core, &owned.id).await;
            if player.music_choice() == choice {
                studio.play_collection(player, tracks, 0, &owned.name);
            }
        });
    });

    let song_key = |track: &CatalogTrack| remote_track_acquire_key(&track.clone().into());
    let song_state = move |track: &CatalogTrack| {
        let key = song_key(track);
        let stages = studio.acquiring_tracks.read();
        let asked = stages.get(&key);
        if asked.is_none() && studio.acquired_tracks.read().contains_key(&key) {
            return (CatalogSlot::Ready, None);
        }
        let snapshot = studio.transfers_snapshot.read();
        let rows = snapshot.cards.iter().flat_map(|card| card.rows.iter());
        ui::song_state(asked.map(|badge| (badge, None)), rows, &track.artist, &track.title)
    };
    let album_state = move |album: &CatalogAlbum| {
        let snapshot = studio.transfers_snapshot.read();
        albums.state(album, snapshot.cards.iter().flat_map(|card| card.rows.iter()))
    };
    let get_song = use_callback(move |(track, play): (CatalogTrack, bool)| {
        studio.acquire_remote(player, RemoteCatalogTrack::from(track), play);
    });
    let get_album = use_callback(move |album: CatalogAlbum| {
        if player.offline_only() {
            studio.notices.show(t.search_held_offline().into());
            return;
        }
        // It may be on its way without having been asked for here.
        let running = matches!(album_state(&album).0, CatalogSlot::Getting { .. });
        if !running && folder.peek() == FolderCheck::Ready {
            albums.get(album);
        }
    });
    // Download options is a page of Search as well.
    let mut to_search = move || {
        if *studio.active_section.peek() != StudioNavSection::Search {
            studio.active_section.set(StudioNavSection::Search);
        }
    };
    let sources = use_callback(move |query: DownloadQuery| {
        if player.offline_only() {
            studio.notices.show(t.search_held_offline().into());
            return;
        }
        picks.pick.open(query, Vec::new());
        to_search();
    });

    let actions = CatalogActions {
        song_state: use_callback(move |track| song_state(&track)),
        album_state: use_callback(move |album| album_state(&album)),
        press_song: use_callback(move |track: CatalogTrack| {
            let key = song_key(&track);
            match song_state(&track).0 {
                CatalogSlot::Ready => {
                    let song = studio.acquired_tracks.peek().get(&key).cloned();
                    if let Some(song) = song {
                        player.play_track(song);
                    }
                }
                CatalogSlot::Choose => {
                    let query = DownloadQuery::from(track.to_track());
                    match studio.acquire_choices.peek().get(&key).cloned() {
                        Some((search_id, found)) => picks.pick.open_found(&search_id, found, query),
                        None => picks.pick.open(query, Vec::new()),
                    }
                    to_search();
                }
                _ => {
                    let plays = !studio.downloads_only.peek().contains(&key);
                    get_song.call((track, plays));
                }
            }
        }),
        press_album: use_callback(move |album: CatalogAlbum| {
            match (album_state(&album).0, albums.found(&album.id)) {
                (CatalogSlot::Ready, _) => play_album.call(album),
                (CatalogSlot::Choose, Some((search_id, found))) => {
                    let query = DownloadQuery::new(Vec::new()).album(album.to_album());
                    picks.pick.open_found(&search_id, found, query);
                    to_search();
                }
                _ => get_album.call(album),
            }
        }),
        get_song,
        get_album,
        open_song: use_callback(move |track: CatalogTrack| {
            let row = Some(track.id.clone());
            show(PageOf::Song(track), row, true);
        }),
        open_album: use_callback(move |album: CatalogAlbum| {
            let row = Some(album.id.clone());
            show(PageOf::Album { album, tracks: None }, row, false);
        }),
        open_artist: use_callback(move |(id, name): (String, String)| {
            let row = Some(id.clone()).filter(|id| !id.is_empty());
            show(PageOf::Artist { id, name, catalog: None }, row, false);
        }),
        editions: None,
        sources,
        view_transfers: use_callback(move |()| picks.view_transfers()),
        open_settings: on_open_settings,
        pressed,
        returned,
    };
    use_context_provider(|| actions);
}

#[component]
pub fn SearchView() -> Element {
    let t = use_i18n();
    let mut studio = use_desktop_studio();
    let player = use_player();
    let offline_only = player.offline_only();
    let picks: SourcePicks = use_context();
    let SourcePicks {
        pick, direct, held, ..
    } = picks;
    let place: SearchPlace = use_context();
    let SearchPlace {
        mut query,
        is_direct,
        mut pages,
        mut returned,
        ..
    } = place;
    let folder = ui::use_folder_answer();
    // Asked on every visit, because the way back from Settings leads here.
    use_hook(|| folder.check());
    // Search starts anew, unless its Download options or what Direct search found are still open.
    use_drop(move || {
        let has_found = *is_direct.peek() && direct.pick().is_open_now();
        if !pick.is_open_now() && !has_found {
            place.forget();
        }
    });
    let mut filter = use_signal(SearchFilter::default);

    let catalog = use_catalog_search::<CatalogAnswer>(use_callback(move |ask: CatalogAsk| {
        let core = studio.core.peek().clone();
        Box::pin(async move {
            let core = core.ok_or(CatalogMiss::new(CatalogTrouble::NotConnected))?;
            let provider = ask.provider.map(|provider| provider.as_str());
            match core.search_remote(&ask.query, provider, 20).await {
                Ok(answer) => Ok(answer.into()),
                Err(error) => {
                    tracing::warn!("asking the catalog failed: {error}");
                    Err(catalog_miss(&error))
                }
            }
        }) as Pending<_>
    }));

    // Taken from the command palette or a link to an artist.
    use_effect(move || {
        let seeded = studio.search_seed_query.read().clone();
        if !seeded.is_empty() {
            if seeded != *query.peek() {
                query.set(seeded);
            }
            place.close();
            place.set_direct(false);
            pick.close();
            studio.search_seed_query.set(String::new());
        }
    });
    use_effect(move || {
        if pages.read().is_empty() && returned.peek().is_some() {
            returned.set(None);
        }
    });

    let local = use_resource(move || {
        let text = query();
        let core = studio.core.read().clone();
        let _offline = player.offline_only();
        let _rev = (studio.library_revision)();
        async move {
            let Some(core) = core.filter(|_| !text.trim().is_empty()) else {
                return (text, None);
            };
            let cached = load_cached_track_ids(&core).await;
            let pending = load_pending_discovery_map(&core).await;
            let found = match core.search_local(&text, 40).await {
                Ok(found) => Some((found, cached, pending)),
                Err(err) => {
                    tracing::warn!("local search failed: {err}");
                    None
                }
            };
            (text, found)
        }
    });

    // The page of Direct search has them from the start then.
    use_effect(move || {
        if studio.core.read().is_some() && !player.offline_only() {
            spawn(direct.look_for_services());
        }
    });

    let mut was_direct = use_hook(|| CopyValue::new(false));
    use_effect(move || {
        let words = query();
        let has_core = studio.core.read().is_some();
        let offline_only = player.offline_only();
        if offline_only {
            if pages.peek().iter().any(|page| !page.shows.is_local()) {
                pages.write().retain(|page| page.shows.is_local());
            }
            place.set_direct(false);
            direct.close();
        }
        // What is typed on the page of Direct search is not for the catalog.
        let came_back = was_direct.replace(is_direct());
        if is_direct() {
            return;
        }
        if offline_only || !has_core {
            return catalog.clear();
        }
        // Back with the same words the page still has what the catalog said to them.
        let state = catalog.state();
        let is_asked = (state.peek().ask()).is_some_and(|ask| ask.query == words.trim());
        if !(came_back && is_asked) {
            catalog.search(&words, None, 250);
        }
    });
    // Without waiting for another key.
    let search_now = use_callback(move |provider: Option<CatalogProvider>| {
        place.close();
        if !player.offline_only() && studio.core.peek().is_some() {
            catalog.search(&query.peek(), provider, 0);
        }
    });
    let search_musicbrainz =
        use_callback(move |()| search_now.call(Some(CatalogProvider::Musicbrainz)));
    let open_settings = use_callback(move |()| {
        studio.active_section.set(StudioNavSection::Settings);
    });
    // Direct search opens with the same words, and searches only when it is told to.
    let choose_source = use_callback(move |()| {
        place.close();
        direct.close();
        place.set_direct(true);
    });

    let text = query.read().trim().to_string();
    let shows_results = !is_direct() && !pick.is_open();
    ui::use_search_commands(shows_results.then(|| SearchCommandSet {
        direct: choose_source,
        musicbrainz: (!text.is_empty()).then_some(search_musicbrainz),
    }));

    if pick.is_open() {
        return rsx! {
            div { class: "min-h-full flex flex-col max-w-6xl mx-auto px-6 pt-6 [--page-side:1.5rem]",
                DownloadOptions {
                    pick,
                    held: held(),
                    on_view_transfers: move |_| picks.view_transfers(),
                }
            }
        };
    }

    if is_direct() {
        return rsx! {
            div { class: "min-h-full flex flex-col gap-6 max-w-6xl mx-auto px-6 pt-6 [--page-side:1.5rem]",
                DirectSearchPage {
                    direct,
                    words: query,
                    held: held(),
                    on_back: move |()| place.set_direct(false),
                    on_view_transfers: move |_| picks.view_transfers(),
                }
            }
        };
    }

    let local = local.read();
    let library_waits = (local.as_ref()).is_none_or(|(words, _)| *words != *query.read());
    let local_found = local.as_ref().and_then(|(_, found)| found.as_ref());
    let (songs, albums, artists) = match local_found {
        Some((found, cached, pending)) => {
            let songs = found.local_tracks.iter();
            let songs = songs.map(|song| local_track_to_player_track(song, cached, pending));
            (
                studio.without_leaving(songs.collect()),
                found.local_albums.clone(),
                found.local_artists.clone(),
            )
        }
        None => Default::default(),
    };
    let page = pages.read().last().cloned();
    let from = pages.read().iter().rev().nth(1).map(|page| page.shows.name(t));
    let back = match from {
        Some(name) => t.search_back_to_name(&name),
        None => t.search_back_to_results().to_string(),
    };
    let on_back = move |()| place.back();
    let (catalog_songs, catalog_albums) = (catalog.state().read().answer())
        .map(|answer| (answer.found.tracks.clone(), answer.found.albums.clone()))
        .unwrap_or_default();

    rsx! {
        div { class: "p-6 max-w-6xl mx-auto",
            // On a narrow window the field lies in the header and the tabs follow it at once.
            div { class: "max-sm:-mt-6",
                SearchHead { offline_only, on_direct: choose_source,
                    SearchField {
                        text: query,
                        busy: catalog.state().read().is_running(),
                        label: t.search_bar_aria(),
                        placeholder: if offline_only {
                            t.search_placeholder_offline()
                        } else {
                            t.search_bar_aria()
                        },
                        on_input: move |text: String| {
                            query.set(text);
                            place.close();
                        },
                        on_submit: move |()| search_now.call(None),
                        on_clear: move |()| place.forget(),
                    }
                }
                SearchTabs {
                    selected: filter(),
                    on_select: move |tab| {
                        filter.set(tab);
                        place.close();
                    },
                }
            }
            div {
                id: "search-{filter().as_slug()}-panel",
                role: "tabpanel",
                aria_labelledby: "search-{filter().as_slug()}-tab",
                class: "pt-[20px] sm:pt-[24px] space-y-[24px] sm:space-y-[32px]",
                match page {
                    Some(Page { request, miss, shows }) => match shows {
                        PageOf::LibraryArtist { id, name } => rsx! {
                            LibraryArtistPage {
                                key: "{request}",
                                id,
                                name,
                                back,
                                on_back,
                                on_name: move |name: String| {
                                    if let Some(Page { shows: PageOf::LibraryArtist { name: known, .. }, .. }) =
                                        pages.write().iter_mut().find(|page| page.request == request)
                                    {
                                        *known = name;
                                    }
                                },
                                on_open_album: move |album: LocalAlbum| {
                                    let shows = PageOf::LibraryAlbum { id: album.id, name: album.name };
                                    place.open(shows, None, true);
                                },
                            }
                        },
                        PageOf::LibraryAlbum { id, .. } => rsx! {
                            div { key: "{request}", class: "space-y-[20px] sm:space-y-[24px]",
                                SearchBack { label: back, on_back }
                                LocalAlbumDetail {
                                    album_id: id,
                                    on_open_artist: move |(id, name): (String, String)| {
                                        place.open(PageOf::LibraryArtist { id, name }, None, true);
                                    },
                                    on_gone: on_back,
                                }
                            }
                        },
                        PageOf::Artist { name, catalog, .. } => rsx! {
                            CatalogArtistPage {
                                key: "{request}",
                                name: if name.trim().is_empty() { t.library_sort_artist().to_string() } else { name },
                                catalog,
                                miss,
                                back,
                                on_back,
                                on_retry: move |()| place.ask.call(request),
                                on_settings: open_settings,
                            }
                        },
                        PageOf::Album { album, tracks } => rsx! {
                            CatalogAlbumPage {
                                key: "{request}",
                                album,
                                tracks,
                                miss,
                                back,
                                on_back,
                                on_retry: move |()| place.ask.call(request),
                                on_settings: open_settings,
                            }
                        },
                        PageOf::Song(track) => rsx! {
                            CatalogSongPage { key: "{request}", track, back, on_back }
                        },
                    },
                    None if text.is_empty() => rsx! { SearchIdle { offline_only } },
                    // Neither the library nor the catalog can be asked without the files here.
                    None if (studio.local_files_failed)() && studio.core.read().is_none() => rsx! {
                        NoticeCard { title: t.library_load_tracks_failed(), detail: t.auth_local_files_failed() }
                    },
                    None => rsx! {
                        LibraryResults {
                            filter: filter(),
                            offline_only,
                            songs,
                            albums,
                            artists,
                            on_open_artist: move |(id, name): (String, String)| {
                                let row = Some(id.clone());
                                place.open(PageOf::LibraryArtist { id, name }, row, true);
                            },
                            on_open_album: move |album: LocalAlbum| {
                                let row = Some(album.id.clone());
                                let shows = PageOf::LibraryAlbum { id: album.id, name: album.name };
                                place.open(shows, row, true);
                            },
                        }
                        if !offline_only {
                            CatalogResults {
                                filter: filter(),
                                search: catalog,
                                waiting: library_waits,
                                songs: catalog_songs,
                                albums: catalog_albums,
                                on_choose_source: choose_source,
                                on_settings: open_settings,
                                on_show_all: move |()| filter.set(SearchFilter::All),
                            }
                        }
                    },
                }
            }
        }
    }
}

/// Before anything is written.
#[component]
fn SearchIdle(offline_only: bool) -> Element {
    let t = use_i18n();
    rsx! {
        div { class: "py-[32px] text-center space-y-2",
            IconSearch { size: 28, class: "mx-auto text-beet-text-disabled".to_string() }
            p { class: "text-[15px] font-medium text-beet-text-secondary",
                "{t.search_desktop_empty_title()}"
            }
            p { class: "text-[13px] text-beet-text-tertiary max-w-md mx-auto",
                if offline_only {
                    "{t.search_desktop_empty_offline()}"
                } else {
                    "{t.search_desktop_empty_online()}"
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn artist(name: &str) -> PageOf {
        PageOf::Artist {
            id: name.into(),
            name: name.into(),
            catalog: None,
        }
    }

    #[test]
    fn a_late_answer_fills_only_the_page_that_asked() {
        let dom = VirtualDom::new(|| rsx! {});
        dom.in_scope(ScopeId::ROOT, || {
            let asked = CopyValue::new(Vec::new());
            let mut pages = Signal::new(Vec::new());
            let place = SearchPlace {
                query: Signal::new("tidal".to_string()),
                is_direct: Signal::new(false),
                pages,
                requests: CopyValue::new(0),
                opened_by: CopyValue::new(None),
                returned: Signal::new(None),
                ask: Callback::new(move |request| {
                    let mut asked = asked;
                    asked.write().push(request);
                }),
            };
            let shown = move || -> Vec<PageOf> {
                (pages.peek().iter())
                    .map(|page: &Page| page.shows.clone())
                    .collect()
            };

            place.open(artist("Static Harbor"), Some("row 1".into()), false);
            place.open(artist("Mira Vale"), Some("row 2".into()), false);
            assert_eq!(*asked.peek(), [1, 2]);
            answer_page(&mut pages.write(), 1, Ok(artist("Static Harbor, all")));
            assert_eq!(shown(), [artist("Static Harbor, all"), artist("Mira Vale")]);

            place.back();
            answer_page(&mut pages.write(), 2, Err(CatalogTrouble::TimedOut));
            assert_eq!(shown(), [artist("Static Harbor, all")]);
            assert_eq!(pages.peek()[0].miss, None);
            assert_eq!(*place.returned.peek(), None, "a page is still open");
            place.back();
            assert!(pages.peek().is_empty());
            assert_eq!(place.returned.peek().as_deref(), Some("row 1"));
        });
    }
}
