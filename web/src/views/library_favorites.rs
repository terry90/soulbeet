//! The favorites of the listener as a section of Library.

use dioxus::prelude::*;
use ui::{
    use_favorite_rows, use_player, FavoriteRows, FavoriteSongs, FavoritesLine, NoFavorites,
    NoFavoritesMessage, PlayerTrack, TrackRow, TrackRowState, FAVORITE_SONGS,
};

use crate::auth::use_auth;
use crate::views::SearchRouteQuery;
use crate::web_player::use_studio;
use crate::Route;

const PAGE: usize = 100;

#[component]
pub(super) fn FavoritesPanel() -> Element {
    let auth = use_auth();
    let player = use_player();
    let studio = use_studio();
    let navigator = use_navigator();
    let limit = use_signal(|| PAGE);
    let favorites = studio.use_starred_tracks();
    let rows = use_favorite_rows(FAVORITE_SONGS, &favorites);
    let state = (studio.favorites)();
    let offline = player.offline_only();
    let held = !favorites
        .iter()
        .any(|track| !offline || track.is_offline_cached);
    let playable = favorites.clone();
    let load = move |()| studio.reload_favorites(auth);

    rsx! {
        div { class: "space-y-[8px]",
            FavoritesLine {
                count: (state.known || !favorites.is_empty()).then_some(favorites.len() as u64),
                held,
                refresh_failed: state.failed && !favorites.is_empty() && !offline,
                busy: state.busy,
                on_retry: load,
                on_play: move |shuffled| {
                    let songs: Vec<PlayerTrack> = (playable.iter())
                        .filter(|track| !offline || track.is_offline_cached)
                        .cloned()
                        .collect();
                    if shuffled {
                        player.play_queue_shuffled(songs);
                    } else {
                        player.play_all(songs);
                    }
                },
            }
            if favorites.is_empty() {
                NoFavoritesMessage {
                    why: NoFavorites::why(
                        studio.is_linked(),
                        offline,
                        state.known,
                        state.failed,
                        state.busy,
                    ),
                    on_connect: move |()| {
                        navigator.push(Route::settings("account", None));
                    },
                    on_retry: load,
                    on_find: move |()| {
                        navigator.push(Route::SearchPage { query: SearchRouteQuery::default() });
                    },
                    on_go_online: move |()| player.set_offline_only(false),
                }
            } else {
                FavoriteSongs {
                    for (nth, track) in favorites.iter().take(limit()).enumerate() {
                        FavoriteRow {
                            key: "{track.id}",
                            track: track.clone(),
                            rows: rows.clone(),
                            is_playing: player.is_track_playing(&track.id),
                            on_play: {
                                let all = favorites.clone();
                                move |()| player.play_queue(all.to_vec(), nth)
                            },
                        }
                    }
                    ui::TrackPageEnd { limit, total: favorites.len(), page_size: PAGE }
                }
            }
        }
    }
}

#[component]
fn FavoriteRow(
    track: PlayerTrack,
    rows: FavoriteRows,
    is_playing: bool,
    on_play: EventHandler<()>,
) -> Element {
    let auth = use_auth();
    let player = use_player();
    let mut studio = use_studio();
    let navigator = use_navigator();
    let offline = player.offline_only();
    let song = use_memo(use_reactive(&track, |track| track));
    let state = if offline && !track.is_offline_cached {
        TrackRowState::OfflineUnavailable
    } else {
        TrackRowState::Owned {
            is_offline_cached: track.is_offline_cached,
            starred: track.starred,
            rating: track.rating,
        }
    };
    let on_drop =
        (!offline).then(|| EventHandler::new(move |()| studio.drop_track(auth, player, song())));

    rsx! {
        TrackRow {
            title: track.title.clone(),
            artist: track.artist.clone(),
            album: track.album.clone(),
            cover_art_url: track.cover_art_url.clone(),
            duration_secs: track.duration_secs,
            codec_badge: track.codec_badge.clone(),
            is_playing,
            state,
            class: rows.class(&track.id),
            on_play: move |_| on_play.call(()),
            on_play_next: move |_| player.enqueue_next(song()),
            on_add_to_queue: move |_| player.enqueue_last(song()),
            on_add_to_playlist: move |_| {
                let song = song.peek();
                studio.open_add_to_playlist(song.title.clone(), vec![song.id.clone()]);
            },
            on_artist_click: move |artist| studio.navigate_to_artist(navigator, artist),
            on_album_click: move |album| studio.navigate_to_album(navigator, album),
            on_star: move |starred| {
                rows.press(&song.peek().id);
                studio.star_among_favorites(auth, player, song(), starred);
            },
            on_rate: move |rating| studio.rate_track(auth, player, song(), rating),
            on_share: move |_| studio.open_share_track(&song.peek()),
            on_inspect: move |_| studio.inspect_track(auth, song()),
            on_drop,
        }
    }
}
