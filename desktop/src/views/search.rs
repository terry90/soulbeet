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
    AlbumEdition, ArtistCatalog, CatalogAlbum, CatalogAlbumDetail, CatalogProvider, CatalogTrack,
};
use shared::recommendation::ContextualMixSummary;
use shared::search_norm::album_dedup_key;
use shared::standing::OnItsWay;
use soulbeet_i18n::{use_i18n, Translator};
use ui::{
    bare_album, catalog_page, use_catalog_search, use_player, AcquireStageBadge, AskedSong,
    CatalogActions, CatalogAlbumPage, CatalogArtistPage, CatalogResults, CatalogSlot,
    CatalogSongPage, CatalogState, DirectSearchPage, DownloadOptions, FolderCheck, IconSearch,
    NoticeCard, PageMiss, Pending, ReleaseKind, SearchBack, SearchCommandSet, SearchField,
    SearchFilter, SearchHead, SearchMixes, SearchTabs, StudioNavSection,
};

use crate::desktop_state::{
    load_cached_track_ids, load_pending_discovery_map, load_tracks_for_album,
    local_track_to_player_track, remote_track_acquire_key, use_desktop_studio,
};
use crate::album_editions::EditionsPicker;
use crate::local_album::LocalAlbumDetail;
use crate::source_picks::SourcePicks;
use library::{LibraryArtistPage, LibraryResults};

/// A page over the results.
#[derive(Debug, Clone, PartialEq)]
struct Page {
    request: u64,
    /// The row that gets the focus back.
    opened_by: Option<String>,
    miss: Option<PageMiss>,
    /// The tab chosen on the page of an artist.
    releases: Option<ReleaseKind>,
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
    /// The row to go back to, right after its page was left.
    returned: Signal<Option<String>>,
    ask: Callback<u64>,
}

impl SearchPlace {
    /// Shows a page over the one that is open. `row` is what was pressed, `known` that nothing has
    /// to be asked for it.
    fn open(self, shows: PageOf, row: Option<String>, known: bool) {
        let (mut pages, mut requests) = (self.pages, self.requests);
        self.set_direct(false);
        let request = *requests.peek() + 1;
        requests.set(request);
        pages.write().push(Page {
            request,
            opened_by: row,
            miss: None,
            releases: None,
            shows,
        });
        if !known {
            self.ask.call(request);
        }
    }

    fn back(self) {
        let (mut pages, mut returned) = (self.pages, self.returned);
        let left = pages.write().pop();
        returned.set(left.and_then(|page| page.opened_by));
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

/// The album in the library that the catalog calls `album`, with the most songs when there are more
/// editions of it.
async fn owned_album(core: &SoulbeetCore, album: &CatalogAlbum) -> Option<LocalAlbum> {
    let wanted = album_dedup_key(&album.artist, &album.title);
    let found = core.search_local(&wanted.1, 100).await.ok()?;
    (found.local_albums.into_iter())
        .filter(|owned| album_dedup_key(&owned.artist_name, &owned.name) == wanted)
        .max_by_key(|owned| owned.song_count)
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
    let mut editions = use_signal(|| None::<CatalogAlbum>);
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
        returned,
        ask,
    });
    use_context_provider(|| EditionsOf(editions));

    // The pages are part of Search, wherever they are asked for.
    let mut pressed = use_hook(|| CopyValue::new(None::<String>));
    let mut show = move |shows: PageOf, row: Option<String>, known: bool| {
        let row = pressed.take().or(row);
        if player.offline_only() && !shows.is_local() {
            studio.notices.show(t.modal_offline_refused().into());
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
                studio.notices.show(t.downloads_still_not_listed().into());
                return;
            };
            let tracks = load_tracks_for_album(&core, &owned.id).await;
            if player.music_choice() == choice {
                studio.play_collection(player, tracks, 0, &owned.name);
            }
        });
    });

    let on_its_way = use_memo(move || {
        let snapshot = studio.transfers_snapshot.read();
        OnItsWay::of(snapshot.cards.iter().flat_map(|card| card.rows.iter()))
    });
    let song_key = |track: &CatalogTrack| remote_track_acquire_key(&track.clone().into());
    let song_state = move |track: &CatalogTrack| {
        let key = song_key(track);
        let asked = studio.asked_in_search(&key).or_else(|| {
            let waiting = studio.waiting_for(&DownloadQuery::from(track.to_track()))?;
            let waits = AcquireStageBadge::NeedsManualChoice { message: None };
            Some((waits, Some(waiting.job_id), false))
        });
        let asked = (asked.as_ref()).map(|(badge, job, is_unconfirmed)| AskedSong {
            badge,
            job: job.as_deref(),
            is_unconfirmed: *is_unconfirmed,
        });
        let has_come = studio.acquired_tracks.read().contains_key(&key);
        ui::song_state(&on_its_way.read(), asked, has_come, track)
    };
    let album_state = move |album: &CatalogAlbum| {
        let pages = pages.read();
        let songs = (pages.iter()).find_map(|page| match &page.shows {
            PageOf::Album { album: shown, tracks } if shown.id == album.id => tracks.as_deref(),
            _ => None,
        });
        let state = albums.state(album, songs.unwrap_or_default(), &on_its_way.read());
        let query = DownloadQuery::new(Vec::new()).album(album.to_album());
        match state.slot {
            // The server still knows what was asked before this page was there.
            CatalogSlot::Get if studio.waiting_for(&query).is_some() => CatalogState {
                slot: CatalogSlot::Choose,
                ..state
            },
            _ => state,
        }
    };
    let get_song = use_callback(move |(track, play): (CatalogTrack, bool)| {
        match song_state(&track).slot {
            CatalogSlot::InTransfers { .. } => picks.view_transfers(),
            _ => studio.acquire_remote(player, RemoteCatalogTrack::from(track), play),
        }
    });
    let get_album = use_callback(move |album: CatalogAlbum| {
        match album_state(&album).slot {
            // It may be on its way without having been asked for here.
            CatalogSlot::Getting { .. } => {}
            CatalogSlot::InTransfers { .. } => picks.view_transfers(),
            _ if studio.holds_request(player) || folder.peek() != FolderCheck::Ready => {}
            _ => albums.get(album),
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
            studio.notices.show(t.modal_offline_refused().into());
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
            match song_state(&track).slot {
                CatalogSlot::Ready => {
                    let song = studio.acquired_tracks.peek().get(&key).cloned();
                    if let Some(song) = song {
                        player.play_track(song);
                    }
                }
                CatalogSlot::Choose => {
                    picks
                        .pick_source
                        .call(DownloadQuery::from(track.to_track()));
                }
                _ => {
                    let plays = !studio.downloads_only.peek().contains(&key);
                    get_song.call((track, plays));
                }
            }
        }),
        press_album: use_callback(move |album: CatalogAlbum| match album_state(&album).slot {
            CatalogSlot::Ready => play_album.call(album),
            CatalogSlot::Choose => {
                let query = DownloadQuery::new(Vec::new()).album(album.to_album());
                picks.pick_source.call(query);
            }
            _ => get_album.call(album),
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
        editions: Some(use_callback(move |album: CatalogAlbum| {
            if player.offline_only() {
                studio.notices.show(t.modal_offline_refused().into());
                return;
            }
            editions.set(Some(album));
        })),
        sources,
        look_up: use_callback(move |(artist, title)| albums.look_up(artist, title)),
        view_transfers: use_callback(move |()| picks.view_transfers()),
        open_settings: on_open_settings,
        pressed,
        returned,
    };
    use_context_provider(|| actions);
}

/// The album whose editions are shown.
#[derive(Clone, Copy)]
struct EditionsOf(Signal<Option<CatalogAlbum>>);

/// The editions of an album of the catalog, wherever it was asked. The one picked opens as a page.
#[component]
pub fn CatalogEditions() -> Element {
    let EditionsOf(mut album) = use_context();
    let actions = use_context::<CatalogActions>();
    let shown = album.read().clone();
    rsx! {
        for shown in shown {
            EditionsPicker {
                key: "{shown.id}",
                artist: shown.artist.clone(),
                title: shown.title.clone(),
                active: shown.id.clone(),
                on_select: move |edition: AlbumEdition| {
                    album.set(None);
                    let mut pressed = actions.pressed;
                    pressed.set(Some(shown.id.clone()));
                    actions.open_album.call(bare_album(
                        edition.id,
                        edition.title,
                        shown.artist.clone(),
                        CatalogProvider::Musicbrainz,
                    ));
                },
                on_close: move |()| album.set(None),
            }
        }
    }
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

    let catalog = use_catalog_search::<CatalogAnswer>(use_callback(move |(ask, seen): (CatalogAsk, u32)| {
        let core = studio.core.peek().clone();
        Box::pin(async move {
            let core = core.ok_or(CatalogMiss::new(CatalogTrouble::NotConnected))?;
            let provider = ask.provider.map(|provider| provider.as_str());
            match core.search_remote(&ask.query, provider, 20, Some(seen)).await {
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
        // It has the focus once the page below is drawn, and no row takes it later.
        pages.read();
        if returned.peek().is_some() {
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

    // The words Direct search was opened with.
    let mut left_with = use_hook(|| CopyValue::new(None::<String>));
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
        if is_direct() {
            left_with.write().get_or_insert(words);
            return;
        }
        let left_with = left_with.take();
        let came_back = left_with.is_some();
        if left_with.is_some_and(|left_with| left_with != words) {
            place.close();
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
                    Some(Page { request, miss, releases, shows, .. }) => match shows {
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
                                releases,
                                on_releases: move |kind| {
                                    let mut pages = place.pages;
                                    if let Some(page) = pages.write().last_mut() {
                                        page.releases = kind;
                                    };
                                },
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

/// Before anything is written: mixes to start, or what can be found here.
#[component]
fn SearchIdle(offline_only: bool) -> Element {
    let t = use_i18n();
    let mut studio = use_desktop_studio();
    let player = use_player();
    let mixes = ui::mixes_for_search(&studio.overlaid_contextual_mixes());
    // A mix is on the server.
    if !offline_only && !mixes.is_empty() {
        return rsx! {
            SearchMixes {
                mixes,
                name: move |(mix, title): (ContextualMixSummary, String)| match mix.navidrome_playlist_id {
                    Some(id) => rsx! {
                        button {
                            r#type: "button",
                            class: ui::MIX_NAME,
                            onclick: move |_| studio.open_playlist_detail(id.clone()),
                            "{title}"
                        }
                    },
                    None => rsx! { p { class: "text-[14px] font-semibold text-beet-text-primary truncate", "{title}" } },
                },
                on_play: move |slug| studio.play_contextual_mix_by_slug(player, slug),
            }
            p { class: "text-[13px] leading-[18px] text-beet-text-tertiary", "{t.search_desktop_empty_online()}" }
        };
    }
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
            assert_eq!(place.returned.peek().as_deref(), Some("row 2"));
            place.back();
            assert!(pages.peek().is_empty());
            assert_eq!(place.returned.peek().as_deref(), Some("row 1"));
        });
    }
}
