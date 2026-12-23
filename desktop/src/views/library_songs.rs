//! The Tracks section of the desktop Library: the songs of the local copy.

use std::sync::Arc;

use client_core::models::{TrackListQuery, TrackSort};
use dioxus::prelude::*;
use shared::navidrome::LibrarySongSort;
use soulbeet_i18n::format::format_number;
use soulbeet_i18n::use_i18n;
use ui::{
    use_player, use_song_list, IconCloudOff, IconListPlus, IconMusic, ListMessage, PlayerTrack,
    SongListEmpty, SongListHandle, SongListLimits, SongListMore, SongListPlace, SongListTools,
    SongPage, SongQueue, SongSource, TrackRow, TrackRowState,
};

use crate::desktop_state::{load_library_tracks_page, use_desktop_studio};
use crate::views::first_songs::{can_start, WaysToStart};

const LIMITS: SongListLimits = SongListLimits {
    request: 500,
    queue: 5000,
    pause_ms: 120,
};

pub(super) type LibrarySongs = SongListHandle<PlayerTrack>;

fn local_sort(sort: LibrarySongSort) -> TrackSort {
    match sort {
        LibrarySongSort::Title => TrackSort::Title,
        LibrarySongSort::Artist => TrackSort::Artist,
        LibrarySongSort::Album => TrackSort::Album,
        LibrarySongSort::RecentlyAdded => TrackSort::RecentlyAdded,
        LibrarySongSort::PlayCount => TrackSort::PlayCount,
        LibrarySongSort::Rating => TrackSort::Rating,
        LibrarySongSort::Year => TrackSort::Year,
        LibrarySongSort::Duration => TrackSort::Duration,
    }
}

/// The songs, which stay as they are while another section is open.
pub(super) fn use_library_songs(open: impl Fn() -> bool + 'static) -> LibrarySongs {
    let t = use_i18n();
    let player = use_player();
    let mut studio = use_desktop_studio();
    let place = move || {
        let config = studio.config.read();
        let navidrome = config.navidrome.as_ref();
        SongListPlace {
            source: studio.core.read().as_ref().map(|core| SongSource {
                // Every sign-in opens the local copy anew.
                session: format!("{:p}", Arc::as_ptr(core)),
                server: config.soulbeet_base_url.clone().unwrap_or_default(),
                username: navidrome.map(|n| n.username.clone()).unwrap_or_default(),
                offline_only: player.offline_only(),
            }),
            revision: (studio.library_revision)(),
            open: open(),
            online: true,
        }
    };
    use_song_list(
        LIMITS,
        place,
        move |request| async move {
            let core = studio.core.peek().clone()?;
            let query = request.query;
            let query = TrackListQuery {
                query: (!query.text.is_empty()).then_some(query.text),
                sort: local_sort(query.sort),
                ascending: query.ascending,
                offline_only: player.offline_only(),
                starred_only: false,
                limit: request.limit,
                offset: request.offset,
            };
            match load_library_tracks_page(&core, &query).await {
                Ok(page) => Some(SongPage {
                    songs: page.tracks,
                    total: page.total_count,
                }),
                Err(err) => {
                    tracing::warn!("Could not read songs from the local library: {err}");
                    None
                }
            }
        },
        move |queue: SongQueue<PlayerTrack>| {
            if queue.cut_short {
                let count = queue.songs.len() as u64;
                let count = t.library_queue_cut_short(count, format_number(t.0, count));
                studio.notices.show(count);
            }
            if queue.shuffle {
                studio.shuffle_collection(player, queue.songs, t.library_tracks());
            } else {
                studio.play_collection(player, queue.songs, 0, t.library_tracks());
            }
        },
    )
}

#[component]
pub(super) fn LibrarySongsPanel(list: LibrarySongs, on_import_playlist: EventHandler<()>) -> Element {
    let t = use_i18n();
    let player = use_player();
    let studio = use_desktop_studio();
    let songs = list.read();
    let settled = songs.settled();
    let ways = can_start(studio, player.offline_only());
    let (icon, title, line) = if player.offline_only() {
        (
            rsx! { IconCloudOff { size: 28 } },
            t.library_desktop_no_offline_tracks(),
            t.library_desktop_no_offline_tracks_hint(),
        )
    } else {
        (
            rsx! { IconMusic { size: 28 } },
            t.library_desktop_no_tracks_mirrored(),
            t.library_desktop_no_tracks_mirrored_hint(),
        )
    };
    rsx! {
        // One child for the page, which puts space between its children.
        div {
            SongListTools { list }
            div { aria_busy: songs.pending().then_some("true"),
                if songs.songs().is_empty() {
                    SongListEmpty {
                        list,
                        waiting: studio.core.read().is_none() && !(studio.local_files_failed)(),
                        ListMessage {
                            icon,
                            title,
                            line,
                            room_for: (!ways).then(|| t.library_load_tracks_failed().to_string()),
                        }
                        if ways {
                            div { class: "-mt-[32px] pb-[48px]",
                                WaysToStart { on_import_playlist }
                            }
                        }
                    }
                } else {
                    div {
                        class: "space-y-1",
                        role: "list",
                        aria_label: if settled { t.library_tracks_aria() } else { t.library_previous_tracks_aria() },
                        for track in songs.songs() {
                            SongRowHere { key: "{track.id}", list, track: track.clone(), held: !settled }
                        }
                    }
                    SongListMore { list }
                }
            }
        }
    }
}

/// One song. It plays the whole list from here on, but only a list that answers the filter.
#[component]
fn SongRowHere(list: LibrarySongs, track: PlayerTrack, held: bool) -> Element {
    let t = use_i18n();
    let player = use_player();
    let mut studio = use_desktop_studio();
    let state = if player.offline_only() && !track.is_offline_cached {
        TrackRowState::OfflineUnavailable
    } else if track.is_discovery {
        TrackRowState::PendingDiscovery {
            days_remaining: track.days_remaining,
            reason_label: track.reason_label.clone(),
            rating: track.rating,
        }
    } else {
        TrackRowState::Owned {
            is_offline_cached: track.is_offline_cached,
            starred: track.starred,
            rating: track.rating,
        }
    };
    let song = use_memo(use_reactive(&track, |track| track));
    rsx! {
        div { class: "flex items-center gap-1",
            div { class: "flex-1 min-w-0",
                TrackRow {
                    title: track.title.clone(),
                    artist: track.artist.clone(),
                    album: track.album.clone(),
                    cover_art_url: track.cover_art_url.clone(),
                    duration_secs: track.duration_secs,
                    codec_badge: track.codec_badge.clone(),
                    is_playing: player.is_track_playing(&track.id),
                    state,
                    held,
                    on_play: move |()| {
                        let queue = list.peek().playable().map(<[_]>::to_vec).unwrap_or_default();
                        if let Some(index) = queue.iter().position(|q| q.id == song.peek().id) {
                            player.play_queue(queue, index);
                        }
                    },
                    on_play_next: move |()| player.enqueue_next(song()),
                    on_add_to_queue: move |()| player.enqueue_last(song()),
                    on_artist_click: move |name: String| studio.open_artist_by_name(name),
                    on_album_click: move |name: String| studio.open_album_by_name(name),
                    on_keep: move |()| studio.keep_track(player, song()),
                    on_drop: move |()| studio.drop_track(player, song()),
                    on_star: move |starred| studio.star_track(player, song(), starred),
                    on_rate: move |stars| studio.rate_track(player, song(), stars),
                    on_share: move |()| studio.open_share_track(&song.peek()),
                    on_inspect: move |()| studio.inspect_track(song()),
                    on_add_to_playlist: move |()| studio.open_add_to_playlist(song()),
                }
            }
            button {
                r#type: "button",
                title: t.track_row_add_to_playlist(),
                aria_label: t.library_desktop_add_track_pl_aria(&track.title),
                class: "w-7 h-7 rounded-md inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-leaf-text hover:bg-beet-surface-high shrink-0 cursor-pointer transition-colors",
                onclick: move |_| studio.open_add_to_playlist(song()),
                IconListPlus { size: 14 }
            }
        }
    }
}
