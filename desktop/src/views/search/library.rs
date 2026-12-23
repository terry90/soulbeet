//! What Search shows of the library on this device.

use std::rc::Rc;

use client_core::models::{LocalAlbum, LocalArtist};
use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;
use ui::{
    focus_if, use_player, ArtistAvatar, CatalogActions, CatalogSubheading, IconDisc3, IconPlay, IconRefreshCw,
    PlayerTrack, SearchBack, SearchFilter, SearchHeading, SongRowsLoading, TrackRow, TrackRowState,
    SONG_ROWS,
};

use crate::desktop_state::{desktop_cover_art_url, load_artist_detail, use_desktop_studio};
use crate::local_album::{play_local_album, LocalAlbumCard};

/// Artists and albums keep their tiles and start and end with the rows below them, which bring the
/// same 9 px of air under them.
const TILES: &str = "grid gap-[12px] sm:gap-[16px] mb-[9px]";

/// A song of the library. Playing it plays the list it stands in from there.
#[component]
fn LibrarySong(songs: Rc<Vec<PlayerTrack>>, at: usize) -> Element {
    let mut studio = use_desktop_studio();
    let player = use_player();
    let song = songs[at].clone();
    let state = if player.offline_only() && !song.is_offline_cached {
        TrackRowState::OfflineUnavailable
    } else if song.is_discovery {
        TrackRowState::PendingDiscovery {
            days_remaining: song.days_remaining,
            reason_label: song.reason_label.clone(),
            rating: song.rating,
        }
    } else {
        TrackRowState::Owned {
            is_offline_cached: song.is_offline_cached,
            starred: song.starred,
            rating: song.rating,
        }
    };
    let (next, last, listed, shared) = (song.clone(), song.clone(), song.clone(), song.clone());
    let (starred, rated, inspected) = (song.clone(), song.clone(), song.clone());
    let (kept, dropped) = (song.clone(), song.clone());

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
            on_play_next: move |_| player.enqueue_next(next.clone()),
            on_add_to_queue: move |_| player.enqueue_last(last.clone()),
            on_add_to_playlist: move |_| studio.open_add_to_playlist(listed.clone()),
            on_artist_click: move |name| studio.open_artist_by_name(name),
            on_album_click: move |name| studio.open_album_by_name(name),
            on_keep: move |_| studio.keep_track(player, kept.clone()),
            on_drop: move |_| studio.drop_track(player, dropped.clone()),
            on_star: move |star| studio.star_track(player, starred.clone(), star),
            on_rate: move |stars| studio.rate_track(player, rated.clone(), stars),
            on_share: move |_| studio.open_share_track(&shared),
            on_inspect: move |_| studio.inspect_track(inspected.clone()),
        }
    }
}

#[component]
fn LibrarySongs(songs: Vec<PlayerTrack>, label: String) -> Element {
    let songs = Rc::new(songs);
    rsx! {
        div { class: SONG_ROWS, role: "list", aria_label: label,
            for (at, song) in songs.iter().enumerate() {
                LibrarySong { key: "{song.id}", songs: songs.clone(), at }
            }
        }
    }
}

#[component]
fn LibraryAlbums(
    albums: Vec<LocalAlbum>,
    /// The album the listener comes back from.
    returned: Option<String>,
    on_open: EventHandler<LocalAlbum>,
) -> Element {
    let studio = use_desktop_studio();
    let player = use_player();
    rsx! {
        div { class: "{TILES} grid-cols-2 sm:grid-cols-3 md:grid-cols-5",
            for album in albums {
                LocalAlbumCard {
                    key: "{album.id}",
                    returned: returned.as_ref() == Some(&album.id),
                    on_open: {
                        let album = album.clone();
                        move |()| on_open.call(album.clone())
                    },
                    on_play: {
                        let (id, name) = (album.id.clone(), album.name.clone());
                        move |()| play_local_album(studio, player, id.clone(), name.clone())
                    },
                    album,
                }
            }
        }
    }
}

#[component]
fn LibraryArtists(
    artists: Vec<LocalArtist>,
    /// The artist the listener comes back from.
    returned: Option<String>,
    on_open: EventHandler<(String, String)>,
) -> Element {
    let t = use_i18n();
    rsx! {
        div { class: "{TILES} grid-cols-2 sm:grid-cols-3 lg:grid-cols-4",
            for artist in artists {
                button {
                    key: "{artist.id}",
                    r#type: "button",
                    class: "flex items-center gap-3 p-2.5 rounded-[12px] bg-beet-surface hover:bg-beet-surface-high border border-beet-border-subtle hover:border-beet-border-default text-left transition-colors cursor-pointer min-w-0",
                    onmounted: {
                        let returned = returned.as_ref() == Some(&artist.id);
                        move |evt: MountedEvent| focus_if(returned, evt)
                    },
                    onclick: {
                        let link = (artist.id.clone(), artist.name.clone());
                        move |_| on_open.call(link.clone())
                    },
                    ArtistAvatar {
                        name: artist.name.clone(),
                        picture_url: desktop_cover_art_url(artist.cover_art_id.as_deref()),
                        class: "w-[44px] h-[44px] text-[13px]",
                    }
                    div { class: "min-w-0",
                        p { class: "text-[13px] font-semibold text-beet-text-primary line-clamp-2 [overflow-wrap:anywhere]",
                            "{artist.name}"
                        }
                        p { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary line-clamp-2",
                            "{t.library_album_count(artist.album_count.max(0) as u64)}"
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
    songs: Vec<PlayerTrack>,
    albums: Vec<LocalAlbum>,
    artists: Vec<LocalArtist>,
    on_open_artist: EventHandler<(String, String)>,
    on_open_album: EventHandler<LocalAlbum>,
) -> Element {
    let t = use_i18n();
    let returned = use_context::<CatalogActions>().returned.peek().clone();
    let artists_shown = filter.shows_artists() && !artists.is_empty();
    let albums_shown = filter.shows_albums() && !albums.is_empty();
    let songs_shown = filter.shows_tracks() && !songs.is_empty();
    let kinds = [artists_shown, albums_shown, songs_shown].into_iter().filter(|shown| *shown).count();
    if kinds == 0 && !offline_only {
        return rsx! {};
    }
    let named = kinds > 1;

    rsx! {
        section {
            SearchHeading {
                title: t.search_in_your_library(),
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
                    LibraryArtists { artists, returned: returned.clone(), on_open: on_open_artist }
                }
                if songs_shown {
                    if named {
                        CatalogSubheading { title: t.library_tracks() }
                    }
                    LibrarySongs { songs, label: t.search_library_matches_aria() }
                }
                if albums_shown {
                    if named {
                        CatalogSubheading { title: t.library_albums() }
                    }
                    LibraryAlbums { albums, returned, on_open: on_open_album }
                }
            }
        }
    }
}

/// An artist of the library with everything on this device.
#[component]
pub(super) fn LibraryArtistPage(
    id: String,
    name: String,
    back: String,
    on_back: EventHandler<()>,
    /// The library may spell the name in another way than the row that led here.
    on_name: EventHandler<String>,
    on_open_album: EventHandler<LocalAlbum>,
) -> Element {
    let t = use_i18n();
    let mut studio = use_desktop_studio();
    let player = use_player();
    let catalog = use_context::<CatalogActions>();
    // Its albums are read again, so they come after the page that was left is forgotten.
    let returned = use_hook(|| catalog.returned.peek().clone());
    let offline = use_memo(move || player.offline_only());
    let mut detail = use_resource(use_reactive(&id, move |id| {
        let core = studio.core.read().clone();
        let _rev = (studio.library_revision)();
        let offline_only = offline();
        async move {
            let core = core?;
            load_artist_detail(&core, &id, offline_only).await
        }
    }));
    let shown = name.clone();
    use_effect(move || {
        if let Some(Some((artist, _, _))) = detail.read().as_ref() {
            if artist.name != shown {
                on_name.call(artist.name.clone());
            }
        }
    });

    let found = detail.read().clone();
    let (artist, albums, songs) = match found {
        Some(Some((artist, albums, songs))) => {
            let albums = albums.into_iter().map(|(album, _)| album).collect::<Vec<_>>();
            (artist, albums, studio.without_leaving(songs))
        }
        found => {
            let failed = found.is_some();
            return rsx! {
                section { class: "space-y-[20px] sm:space-y-[24px]",
                    SearchBack { label: back, returning: returned.is_some() && !failed, on_back }
                    if failed {
                        div { role: "alert",
                            p { class: "text-[14px] leading-[20px] text-beet-text-secondary",
                                "{t.search_desktop_local_artist_err()}"
                            }
                            button {
                                r#type: "button",
                                class: "inline-flex items-center gap-[6px] h-[44px] text-[14px] font-semibold text-beet-leaf-text hover:underline cursor-pointer",
                                onclick: move |_| detail.restart(),
                                IconRefreshCw { size: 16 }
                                "{t.modal_retry()}"
                            }
                        }
                    } else {
                        SongRowsLoading { label: t.search_desktop_loading_artist_lib(&name) }
                    }
                }
            };
        }
    };
    let facts = [
        t.library_album_count(albums.len() as u64),
        t.player_track_count(songs.len() as u64),
    ];
    let returning = albums.iter().any(|album| Some(&album.id) == returned.as_ref());
    let (queue, played, explored) = (songs.clone(), artist.name.clone(), artist.name.clone());

    rsx! {
        section { class: "space-y-[20px] sm:space-y-[24px]",
            SearchBack { label: back, returning, on_back }
            header { class: "flex flex-wrap items-center gap-[12px] sm:gap-[16px]",
                ArtistAvatar {
                    name: artist.name.clone(),
                    picture_url: desktop_cover_art_url(artist.cover_art_id.as_deref()),
                    class: "w-[64px] h-[64px] sm:w-[96px] sm:h-[96px] text-[18px]",
                }
                div { class: "flex-1 min-w-[160px]",
                    h2 { class: "text-[18px] leading-[24px] sm:text-[20px] sm:leading-[28px] font-semibold text-beet-text-primary [overflow-wrap:anywhere]",
                        "{artist.name}"
                    }
                    p { class: "text-[13px] leading-[18px] text-beet-text-secondary",
                        {facts.join(" · ")}
                    }
                }
                div { class: "flex flex-wrap items-center gap-[8px]",
                    if !songs.is_empty() {
                        button {
                            r#type: "button",
                            class: "inline-flex items-center gap-[8px] h-[44px] px-[16px] rounded-full bg-beet-leaf-solid text-beet-leaf-ink hover:brightness-105 text-[14px] font-semibold cursor-pointer transition-[filter]",
                            onclick: move |_| studio.play_collection(player, queue.clone(), 0, &played),
                            IconPlay { size: 16, filled: true }
                            "{t.share_play_all()}"
                        }
                    }
                    button {
                        r#type: "button",
                        disabled: offline(),
                        title: offline().then_some(t.search_held_offline()),
                        class: "inline-flex items-center gap-[8px] h-[44px] px-[16px] rounded-full border border-beet-border-default hover:border-beet-border-strong text-beet-text-primary text-[14px] font-semibold cursor-pointer transition-colors disabled:opacity-50 disabled:cursor-not-allowed",
                        onclick: move |_| catalog.open_artist.call((String::new(), explored.clone())),
                        IconDisc3 { size: 16 }
                        "{t.search_desktop_explore_catalog()}"
                    }
                }
            }
            if !albums.is_empty() {
                div {
                    CatalogSubheading { title: t.library_albums() }
                    LibraryAlbums { albums: albums.clone(), returned, on_open: on_open_album }
                }
            }
            if !songs.is_empty() {
                div {
                    CatalogSubheading { title: t.library_tracks() }
                    LibrarySongs { songs: songs.clone(), label: t.library_tracks() }
                }
            }
            if albums.is_empty() && songs.is_empty() {
                p { class: "text-[13px] text-beet-text-tertiary",
                    "{t.search_desktop_no_local_for(&artist.name)}"
                }
            }
        }
    }
}
