//! What Search shows of the library.

use std::rc::Rc;

use dioxus::prelude::*;
use shared::recommendation::ContextualMixKind;
use soulbeet_i18n::use_i18n;
use ui::{
    use_player, ArtFallbackKind, ArtistAvatar, CatalogSubheading, CoverImage, IconPlay, PlayerTrack,
    SearchFilter, SearchHeading, SongRowsLoading, TrackRow, TrackRowState, SONG_ROWS,
};

use crate::auth::use_auth;
use crate::navidrome_web::{SubsonicAlbumSummary, SubsonicArtistSummary};
use crate::web_player::use_studio;
use crate::Route;

/// Artists and albums keep their tiles and start and end with the rows below them.
const TILES: &str = "grid gap-[12px] sm:gap-[16px]";

/// The heading of what was found, which can take the focus.
pub(super) const LIBRARY_HEADING_ID: &str = "library-heading";

/// A song of the library. Playing it plays the list it stands in from there.
#[component]
pub(super) fn LibrarySong(songs: Rc<[PlayerTrack]>, at: usize) -> Element {
    let auth = use_auth();
    let player = use_player();
    let mut studio = use_studio();
    let nav = use_navigator();
    let song = songs[at].clone();
    let state = if player.offline_only() && !song.is_offline_cached {
        TrackRowState::OfflineUnavailable
    } else {
        TrackRowState::Owned {
            is_offline_cached: song.is_offline_cached,
            starred: song.starred,
            rating: song.rating,
        }
    };
    let (next, last, listed) = (song.clone(), song.clone(), song.clone());
    let (starred, rated, inspected) = (song.clone(), song.clone(), song.clone());

    rsx! {
        TrackRow {
            title: song.title.clone(),
            artist: song.artist.clone(),
            album: song.album.clone(),
            cover_art_url: song.cover_art_url.clone(),
            duration_secs: song.duration_secs,
            codec_badge: song.codec_badge.clone(),
            is_playing: player.is_track_playing(&song.id),
            state,
            play_slot: true,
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
            on_star: move |star| studio.star_track(auth, player, starred.clone(), star),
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
    let (kept, dropped, rated, inspected) = (song.clone(), song.clone(), song.clone(), song.clone());

    rsx! {
        TrackRow {
            title: song.title.clone(),
            artist: song.artist.clone(),
            album: song.album.clone(),
            cover_art_url: song.cover_art_url.clone(),
            is_playing: !song.id.is_empty() && player.is_track_playing(&song.id),
            state: TrackRowState::PendingDiscovery {
                days_remaining: song.days_remaining,
                reason_label: song.reason_label.clone(),
                rating: song.rating,
            },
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
            on_keep: move |_| studio.keep_track(auth, player, kept.clone()),
            on_drop: move |_| studio.drop_track(auth, player, dropped.clone()),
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
                        class: "w-[40px] h-[40px] text-[13px]",
                    }
                    div { class: "min-w-0",
                        p { class: "text-[13px] font-semibold text-beet-text-primary truncate",
                            "{artist.name}"
                        }
                        p { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary truncate",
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
    let t = use_i18n();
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
                        button {
                            r#type: "button",
                            aria_label: t.player_play_track_aria(&album.name),
                            class: "hidden [@media(hover:hover)]:md:flex absolute bottom-2 right-2 z-10 min-w-[36px] min-h-[36px] w-[36px] h-[36px] rounded-full bg-beet-leaf-solid text-beet-leaf-ink items-center justify-center opacity-0 group-hover:opacity-100 focus-visible:opacity-100 hover:scale-105 transition-[opacity,transform] shadow-lg cursor-pointer",
                            onclick: {
                                let id = album.id.clone();
                                move |_| on_play.call(id.clone())
                            },
                            IconPlay { size: 13, filled: true, class: "ml-0.5".to_string() }
                        }
                    }
                    div {
                        Link {
                            to: Route::AlbumDetailPage { id: album.id.clone() },
                            class: "block text-[13px] font-semibold text-beet-text-primary truncate rounded-[4px] after:absolute after:inset-0 after:content-[''] after:rounded-[12px]",
                            "{album.name}"
                        }
                        p { class: "text-[11px] text-beet-text-secondary truncate", "{album.artist}" }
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
) -> Element {
    let t = use_i18n();
    let artists_shown = filter.shows_artists() && !artists.is_empty();
    let albums_shown = filter.shows_albums() && !albums.is_empty();
    let songs_shown = filter.shows_tracks() && (!pending.is_empty() || !songs.is_empty());
    let kinds = [artists_shown, albums_shown, songs_shown].into_iter().filter(|shown| *shown).count();
    if kinds == 0 && !offline_only {
        return rsx! {};
    }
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
                p { class: "mt-[8px] text-[13px] leading-[18px] text-beet-text-tertiary",
                    "{t.search_no_cached_matches()}"
                }
            }
            div { class: if !named { "mt-[12px]" },
                if artists_shown {
                    if named {
                        CatalogSubheading { title: t.library_artists() }
                    }
                    LibraryArtists { artists }
                }
                if albums_shown {
                    if named {
                        CatalogSubheading { title: t.library_albums() }
                    }
                    LibraryAlbums { albums: albums.into_iter().take(most).collect::<Vec<_>>(), on_play: on_play_album }
                }
                if songs_shown {
                    if named {
                        CatalogSubheading { title: t.library_tracks() }
                    }
                    div { class: SONG_ROWS, role: "list", aria_label: t.search_library_matches_aria(),
                        for song in pending {
                            PendingSong { key: "pending-{song.id}", song }
                        }
                        for (at, song) in songs.iter().enumerate() {
                            LibrarySong { key: "{song.id}", songs: songs.clone(), at }
                        }
                    }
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
    let mixes: Vec<_> = (studio.contextual_mixes.read().iter())
        .filter(|mix| mix.kind != ContextualMixKind::Seasonal || mix.track_count > 0)
        .take(6)
        .cloned()
        .collect();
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
                section {
                    SearchHeading { title: t.search_quick_stations() }
                    div { class: grid,
                        for mix in mixes {
                            {
                                let title = ui::studio::i18n::format_mix_title_localized(&mix, t);
                                let slug = mix.slug.clone();
                                rsx! {
                                    article {
                                        key: "{mix.slug}",
                                        class: "group relative flex items-center justify-between gap-3 p-3.5 rounded-[12px] bg-beet-surface hover:bg-beet-surface-high border border-beet-border-subtle hover:border-beet-border-default text-left transition-colors",
                                        div { class: "min-w-0",
                                            Link {
                                                to: Route::MixDetailPage { slug: mix.slug.clone() },
                                                class: "block text-[14px] font-semibold text-beet-text-primary truncate rounded-[4px] after:absolute after:inset-0 after:content-[''] after:rounded-[12px]",
                                                "{title}"
                                            }
                                            p { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary mt-0.5",
                                                "{t.library_track_count_upper(u64::from(mix.track_count))}"
                                            }
                                        }
                                        button {
                                            r#type: "button",
                                            aria_label: t.player_play_track_aria(&title),
                                            class: "relative z-10 min-w-[40px] min-h-[40px] w-[40px] h-[40px] sm:min-w-[36px] sm:min-h-[36px] sm:w-[36px] sm:h-[36px] rounded-full bg-beet-leaf-solid text-beet-leaf-ink flex items-center justify-center shrink-0 hover:scale-105 transition-transform cursor-pointer",
                                            onclick: move |_| studio.play_contextual_mix(auth, player, slug.clone()),
                                            IconPlay { size: 13, filled: true, class: "ml-0.5".to_string() }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if !starred.is_empty() {
                section {
                    SearchHeading { title: t.search_recently_starred() }
                    div { class: "{SONG_ROWS} mt-[12px]", role: "list", aria_label: t.search_recently_starred(),
                        for (at, song) in starred.iter().take(6).enumerate() {
                            LibrarySong { key: "{song.id}", songs: starred.clone(), at }
                        }
                    }
                }
            }
        }
        p { class: "text-[13px] leading-[18px] text-beet-text-tertiary", "{t.search_empty_hint()}" }
    }
}
