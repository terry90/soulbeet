//! What Search shows of the library.

use std::rc::Rc;

use dioxus::prelude::*;
use shared::recommendation::ContextualMixSummary;
use soulbeet_i18n::use_i18n;
use ui::{
    mixes_for_search, use_favorite_rows, use_player, ArtFallbackKind, ArtistAvatar,
    CatalogSubheading, CoverImage, DecisionSong, FavoriteRows, HoverPlay, NoLibraryRows, PlayerTrack, SearchFilter,
    SearchHeading, SearchMixes, SongDecision, SongRowsLoading, TrackRow, TrackRowState, MIX_NAME,
    ON_COVER, SONG_ROWS,
};

use crate::auth::use_auth;
use crate::navidrome_web::{SubsonicAlbumSummary, SubsonicArtistSummary};
use crate::web_player::use_studio;
use crate::Route;

/// Artists and albums keep their tiles and start and end with the rows below them, which bring the
/// same 9 px of air under them.
const TILES: &str = "grid gap-[12px] sm:gap-[16px] mb-[9px]";

/// The heading of what was found, which can take the focus.
pub(super) const LIBRARY_HEADING_ID: &str = "library-heading";

/// A song of the library. Playing it plays the list it stands in from there. In a list of
/// `favorites` it leaves with its heart, and Undo brings it back.
#[component]
pub(super) fn LibrarySong(
    songs: Rc<[PlayerTrack]>,
    at: usize,
    #[props(default)] favorites: Option<FavoriteRows>,
) -> Element {
    let auth = use_auth();
    let player = use_player();
    let mut studio = use_studio();
    let nav = use_navigator();
    let song = songs[at].clone();
    let (next, last, listed) = (song.clone(), song.clone(), song.clone());
    let (decided, starred, rated, inspected) = (song.clone(), song.clone(), song.clone(), song.clone());

    let class = favorites.as_ref().map(|rows| rows.class(&song.id)).unwrap_or_default();

    rsx! {
        TrackRow {
            class,
            title: song.title.clone(),
            artist: song.artist.clone(),
            album: song.album.clone(),
            cover_art_url: song.cover_art_url.clone(),
            duration_secs: song.duration_secs,
            codec_badge: song.codec_badge.clone(),
            now: player.song_in_player(&song.id),
            state: TrackRowState::of(&song, player.offline_only()),
            // Everything among the favorites is in the library, so a press on the row says enough.
            play_slot: favorites.is_none(),
            on_play: move |_| player.play_queue(songs.to_vec(), at),
            on_play_next: move |_| {
                player.enqueue_next(next.clone());
            },
            on_add_to_queue: move |_| {
                player.enqueue_last(last.clone());
            },
            on_add_to_playlist: move |_| {
                studio.open_add_to_playlist(listed.title.clone(), vec![listed.id.clone()]);
            },
            on_artist_click: move |artist| studio.navigate_to_artist(nav, artist),
            on_album_click: move |album| studio.navigate_to_album(nav, album),
            song: DecisionSong::from(&song),
            on_decide: move |decision| studio.decide(auth, player, decided.clone(), decision),
            on_star: move |star| match &favorites {
                Some(rows) => {
                    rows.press(&starred.id);
                    studio.star_among_favorites(auth, player, starred.clone(), star);
                }
                None => studio.decide(auth, player, starred.clone(), SongDecision::Favorite(star)),
            },
            on_rate: move |stars| studio.rate_track(auth, player, rated.clone(), stars),
            on_inspect: move |_| studio.inspect_track(auth, inspected.clone()),
        }
    }
}

/// A song Discover picked that still waits for a decision.
#[component]
pub(super) fn PendingSong(song: PlayerTrack) -> Element {
    let auth = use_auth();
    let player = use_player();
    let mut studio = use_studio();
    let nav = use_navigator();
    let (play, next, last, listed) = (song.clone(), song.clone(), song.clone(), song.clone());
    let (decided, rated, inspected) = (song.clone(), song.clone(), song.clone());

    rsx! {
        TrackRow {
            title: song.title.clone(),
            artist: song.artist.clone(),
            album: song.album.clone(),
            cover_art_url: song.cover_art_url.clone(),
            now: player.song_in_player(&song.id),
            state: TrackRowState::of(&song, false),
            on_play: move |_| player.play_track(play.clone()),
            on_play_next: move |_| {
                player.enqueue_next(next.clone());
            },
            on_add_to_queue: move |_| {
                player.enqueue_last(last.clone());
            },
            on_add_to_playlist: move |_| {
                studio.open_add_to_playlist(listed.title.clone(), vec![listed.id.clone()]);
            },
            on_artist_click: move |artist| studio.navigate_to_artist(nav, artist),
            on_album_click: move |album| studio.navigate_to_album(nav, album),
            song: DecisionSong::from(&song),
            on_decide: move |decision| studio.decide(auth, player, decided.clone(), decision),
            on_rate: move |stars| studio.rate_track(auth, player, rated.clone(), stars),
            on_inspect: move |_| studio.inspect_track(auth, inspected.clone()),
        }
    }
}

#[component]
pub(super) fn LibraryArtists(artists: Vec<SubsonicArtistSummary>) -> Element {
    let t = use_i18n();
    let nav = use_navigator();
    rsx! {
        div { class: "{TILES} grid-cols-2 sm:grid-cols-3 lg:grid-cols-4",
            for artist in artists {
                button {
                    key: "{artist.id}",
                    r#type: "button",
                    class: "flex items-center gap-3 p-2.5 rounded-[12px] bg-beet-surface hover:bg-beet-surface-high border border-beet-border-subtle hover:border-beet-border-default text-left transition-colors cursor-pointer min-w-0",
                    onclick: move |_| {
                        nav.push(Route::ArtistDetailPage { id: artist.id.clone() });
                    },
                    ArtistAvatar {
                        name: artist.name.clone(),
                        picture_url: artist.cover_art_url.clone(),
                        class: "w-[44px] h-[44px] text-[13px]",
                    }
                    div { class: "min-w-0",
                        p { class: "text-[13px] font-semibold text-beet-text-primary line-clamp-2 [overflow-wrap:anywhere]",
                            "{artist.name}"
                        }
                        p { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary line-clamp-2",
                            "{t.library_album_count(u64::from(artist.album_count))}"
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub(super) fn LibraryAlbums(
    albums: Vec<SubsonicAlbumSummary>,
    on_play: EventHandler<String>,
) -> Element {
    let player = use_player();
    rsx! {
        div { class: "{TILES} grid-cols-2 sm:grid-cols-4",
            for album in albums {
                article {
                    key: "{album.id}",
                    class: "group relative p-2.5 rounded-[12px] bg-beet-surface hover:bg-beet-surface-high border border-beet-border-subtle hover:border-beet-border-default text-left transition-colors space-y-2",
                    div { class: "relative aspect-square rounded-[8px] overflow-hidden bg-beet-surface-low flex items-center justify-center",
                        CoverImage {
                            src: album.cover_art_url.clone(),
                            alt: album.name.clone(),
                            kind: ArtFallbackKind::Album,
                            icon_size: 24,
                        }
                        HoverPlay {
                            name: album.name.clone(),
                            now: player.album_in_player(&album.id),
                            class: ON_COVER,
                            on_play: {
                                let id = album.id.clone();
                                move |()| on_play.call(id.clone())
                            },
                        }
                    }
                    div {
                        Link {
                            to: Route::AlbumDetailPage { id: album.id.clone() },
                            class: "block text-[13px] font-semibold text-beet-text-primary truncate rounded-[4px] after:absolute after:inset-0 after:content-[''] after:rounded-[12px]",
                            "{album.name}"
                        }
                        p { class: "text-[11px] text-beet-text-secondary truncate",
                            if let Some(year) = album.year.filter(|&year| year > 0) {
                                "{album.artist} · {year}"
                            } else {
                                "{album.artist}"
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Matches in the library, which stand above the catalog.
#[component]
pub(super) fn LibraryResults(
    filter: SearchFilter,
    offline_only: bool,
    /// Songs Discover picked that still wait for a decision.
    pending: Vec<PlayerTrack>,
    songs: Rc<[PlayerTrack]>,
    albums: Vec<SubsonicAlbumSummary>,
    artists: Vec<SubsonicArtistSummary>,
    on_play_album: EventHandler<String>,
    on_show_all: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    let artists_shown = filter.shows_artists() && !artists.is_empty();
    let albums_shown = filter.shows_albums() && !albums.is_empty();
    let songs_shown = filter.shows_tracks() && (!pending.is_empty() || !songs.is_empty());
    let kinds = [artists_shown, albums_shown, songs_shown].into_iter().filter(|shown| *shown).count();
    if kinds == 0 && !offline_only {
        return rsx! {};
    }
    let has_songs = !pending.is_empty() || !songs.is_empty();
    let has_more = filter.hides(has_songs, !albums.is_empty(), !artists.is_empty());
    let named = kinds > 1;
    let most = if filter == SearchFilter::Albums { 8 } else { 4 };

    rsx! {
        section {
            SearchHeading {
                title: t.search_in_your_library(),
                id: LIBRARY_HEADING_ID,
                note: offline_only.then(|| t.modal_offline_only().to_string()),
            }
            if kinds == 0 {
                NoLibraryRows { has_more, on_show_all }
            }
            div { class: if !named { "mt-[12px]" },
                if artists_shown {
                    if named {
                        CatalogSubheading { title: t.library_artists() }
                    }
                    LibraryArtists { artists }
                }
                if songs_shown {
                    if named {
                        CatalogSubheading { title: t.library_tracks() }
                    }
                    div { class: SONG_ROWS, role: "list", aria_label: t.search_library_matches_aria(),
                        for song in pending {
                            PendingSong {
                                key: "pending-{song.discovery_track_id.as_deref().unwrap_or(&song.id)}",
                                song,
                            }
                        }
                        for (at, song) in songs.iter().enumerate() {
                            LibrarySong { key: "{song.id}", songs: songs.clone(), at }
                        }
                    }
                }
                if albums_shown {
                    if named {
                        CatalogSubheading { title: t.library_albums() }
                    }
                    LibraryAlbums { albums: albums.into_iter().take(most).collect::<Vec<_>>(), on_play: on_play_album }
                }
            }
        }
    }
}

/// Before anything is written: mixes to start and the songs that got a heart last.
#[component]
pub(super) fn SearchIdle() -> Element {
    let t = use_i18n();
    let auth = use_auth();
    let player = use_player();
    let mut studio = use_studio();
    let ready = (studio.browse_loaded)() && (studio.mixes_loaded)();
    let starred = studio.use_starred_tracks();
    let favorites = use_favorite_rows("search-favorites", &starred[..starred.len().min(6)]);
    let mixes = mixes_for_search(&studio.contextual_mixes.read());
    let bar = "rounded bg-beet-surface-high animate-pulse motion-reduce:animate-none";
    let grid = "mt-[12px] grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-[12px]";

    rsx! {
        if !ready {
            div {
                aria_busy: "true",
                aria_label: t.search_loading_stations_aria(),
                class: "space-y-[24px] sm:space-y-[32px]",
                section {
                    div { class: "h-[24px] w-[128px] {bar}" }
                    div { class: grid,
                        for at in 0..3 {
                            div {
                                key: "{at}",
                                class: "flex items-center justify-between gap-3 p-3.5 rounded-[12px] bg-beet-surface border border-beet-border-subtle",
                                div { class: "min-w-0 flex-1 space-y-2",
                                    div { class: "h-3.5 w-2/3 {bar}" }
                                    div { class: "h-3 w-1/3 {bar}" }
                                }
                                div { class: "w-9 h-9 rounded-full bg-beet-surface-high shrink-0" }
                            }
                        }
                    }
                }
                section {
                    div { class: "h-[24px] w-[128px] mb-[12px] {bar}" }
                    SongRowsLoading { count: 4 }
                }
            }
        } else {
            if !mixes.is_empty() {
                SearchMixes {
                    mixes,
                    name: |(mix, title): (ContextualMixSummary, String)| rsx! {
                        Link { to: Route::MixDetailPage { slug: mix.slug }, class: MIX_NAME, "{title}" }
                    },
                    on_play: move |slug| studio.play_contextual_mix(auth, player, slug),
                }
            }
            if !starred.is_empty() {
                section {
                    SearchHeading { title: t.search_recently_starred() }
                    div {
                        id: "search-favorites",
                        class: "{SONG_ROWS} mt-[12px]",
                        role: "list",
                        aria_label: t.search_recently_starred(),
                        for (at, song) in starred.iter().take(6).enumerate() {
                            LibrarySong { key: "{song.id}", songs: starred.clone(), at, favorites: favorites.clone() }
                        }
                    }
                }
            }
        }
        p { class: "text-[13px] leading-[18px] text-beet-text-tertiary", "{t.search_empty_hint()}" }
    }
}

#[cfg(all(test, feature = "server"))]
mod tests {
    use super::*;
    use crate::web_player::WebStudioProvider;
    use dioxus::history::{History, MemoryHistory};

    #[derive(Clone, Debug, PartialEq, Routable)]
    enum TestRoute {
        #[route("/")]
        Results {},
    }

    #[component]
    fn Results() -> Element {
        let pending = use_context::<Signal<Vec<PlayerTrack>>>();
        rsx! {
            LibraryResults {
                filter: SearchFilter::All,
                offline_only: false,
                pending: pending(),
                songs: Rc::default(),
                albums: Vec::new(),
                artists: Vec::new(),
                on_play_album: |_| {},
                on_show_all: |()| {},
            }
        }
    }

    #[derive(Clone, Debug, PartialEq, Routable)]
    enum BesideResults {
        #[route("/")]
        FavoritesAndOneResult {},
    }

    #[component]
    fn FavoritesAndOneResult() -> Element {
        let mut studio = use_studio();
        let songs = use_hook(|| {
            let song = |id: &str| PlayerTrack {
                id: id.into(),
                title: id.into(),
                artist: "Vela Norte".into(),
                starred: true,
                ..Default::default()
            };
            studio.browse_loaded.set(true);
            studio.mixes_loaded.set(true);
            studio.starred_tracks.set(vec![song("moth"), song("salt")]);
            Rc::<[PlayerTrack]>::from([song("frame")])
        });
        rsx! {
            SearchIdle {}
            LibrarySong { songs, at: 0 }
        }
    }

    #[tokio::test]
    async fn recent_favorites_have_no_play_button_of_their_own_and_results_have_one() {
        let mut dom = VirtualDom::new(|| {
            use_context_provider(|| ui::Auth::new(Signal::new(None)));
            rsx! { WebStudioProvider { Router::<BesideResults> {} } }
        });
        dom.provide_root_context::<Rc<dyn History>>(Rc::new(MemoryHistory::default()));
        dom.rebuild_in_place();
        dom.render_immediate(&mut dioxus::core::NoOpMutations);
        let html = dioxus::ssr::render(&dom);
        let rows: Vec<_> = html.split("role=\"listitem\"").skip(1).collect();
        for (row, (song, has_button)) in
            rows.iter().zip([("moth", false), ("salt", false), ("frame", true)])
        {
            assert!(row.contains(song), "{row}");
            assert_eq!(row.contains("group/play"), has_button, "{song}: {row}");
        }
        assert_eq!(rows.len(), 3, "{html}");
    }

    #[tokio::test]
    async fn narrowing_search_with_unindexed_discoveries_keeps_the_matching_row() {
        let mut dom = VirtualDom::new(|| {
            use_context_provider(|| ui::Auth::new(Signal::new(None)));
            rsx! { WebStudioProvider { Router::<TestRoute> {} } }
        });
        let discovery = |id: &str, title: &str| PlayerTrack {
            discovery_track_id: Some(id.to_string()),
            is_discovery: true,
            artist: "Vela Norte".to_string(),
            title: title.to_string(),
            ..Default::default()
        };
        let mut pending = dom.in_scope(ScopeId::ROOT, || {
            Signal::new(vec![
                discovery("a", "Cold Frame"),
                discovery("b", "Moth Lantern"),
            ])
        });
        dom.provide_root_context::<Rc<dyn History>>(Rc::new(MemoryHistory::default()));
        dom.provide_root_context(pending);
        dom.rebuild_in_place();
        let both = dioxus::ssr::render(&dom);
        assert!(both.contains("Cold Frame") && both.contains("Moth Lantern"));

        dom.in_scope(ScopeId::ROOT, || {
            pending.write().retain(|song| song.title.contains("Moth"))
        });
        dom.render_immediate(&mut dioxus::core::NoOpMutations);
        let narrowed = dioxus::ssr::render(&dom);
        assert!(!narrowed.contains("Cold Frame") && narrowed.contains("Moth Lantern"));
    }
}
