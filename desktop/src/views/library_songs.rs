//! The Tracks section of the desktop Library: the songs of the local copy.

use std::sync::Arc;

use client_core::models::{TrackListQuery, TrackSort};
use dioxus::prelude::*;
use shared::navidrome::LibrarySongSort;
use soulbeet_i18n::format::format_number;
use soulbeet_i18n::use_i18n;
use ui::{
    use_player, use_song_list, DecisionSong, FavoriteRows, IconCloudOff, IconMusic, ListMessage,
    PlayerTrack, SongDecision, SongListEmpty, SongListHandle, SongListLimits, SongListMore,
    SongListPlace, SongListTools, SongPage, SongQueue, SongSource, TrackRow, TrackRowState, SONG_ROWS,
};

use crate::desktop_state::{load_library_tracks_page, use_desktop_studio, TrackMarks};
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
    // Read with the first page and good for the ones that follow it.
    let mut marks = use_hook(|| CopyValue::new(Arc::<TrackMarks>::default()));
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
            if request.offset == 0 {
                marks.set(Arc::new(TrackMarks::read(&core).await));
            }
            let marks = marks.cloned();
            match load_library_tracks_page(&core, &query, &marks).await {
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
            let tracks = studio.without_leaving(queue.songs);
            if tracks.is_empty() {
                return;
            }
            if queue.cut_short {
                let count = tracks.len() as u64;
                let count = t.library_queue_cut_short(count, format_number(t.0, count));
                studio.notices.show(count);
            }
            if queue.shuffle {
                studio.shuffle_collection(player, tracks, t.library_tracks());
            } else {
                studio.play_collection(player, tracks, 0, t.library_tracks());
            }
        },
    )
}

#[component]
pub(super) fn LibrarySongsPanel(list: LibrarySongs, on_import_playlist: EventHandler<()>) -> Element {
    let t = use_i18n();
    let player = use_player();
    let studio = use_desktop_studio();
    let tracks = use_memo(move || studio.without_leaving(list.read().songs().to_vec()));
    let tracks = tracks.read();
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
                if tracks.is_empty() {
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
                        class: SONG_ROWS,
                        role: "list",
                        "data-song-rows": "true",
                        aria_label: if songs.other_words() { t.library_previous_tracks_aria() } else { t.library_tracks_aria() },
                        for track in tracks.iter() {
                            LibrarySong {
                                key: "{track.id}",
                                track: track.clone(),
                                held: !settled,
                                // It plays the whole list from here on, but only a list that answers the filter.
                                on_play: {
                                    let id = track.id.clone();
                                    move |()| {
                                        let queue = list.peek().playable().map(<[_]>::to_vec).unwrap_or_default();
                                        let queue = studio.without_leaving(queue);
                                        if let Some(index) = queue.iter().position(|q| q.id == id) {
                                            player.play_queue(queue, index);
                                        }
                                    }
                                },
                            }
                        }
                    }
                    SongListMore { list }
                }
            }
        }
    }
}

/// A song of a section of Library.
#[component]
pub(super) fn LibrarySong(
    track: PlayerTrack,
    /// The list does not answer what was asked for yet.
    #[props(default)]
    held: bool,
    /// The list that the song leaves with its heart.
    #[props(default)]
    among_favorites: Option<FavoriteRows>,
    on_play: EventHandler<()>,
) -> Element {
    let player = use_player();
    let mut studio = use_desktop_studio();
    let class = among_favorites
        .as_ref()
        .map_or("", |rows| rows.class(&track.id));
    let state = TrackRowState::of(&track, player.offline_only());
    let can_queue = !player.offline_only() || track.is_offline_cached;
    let song = use_memo(use_reactive(&track, |track| track));
    rsx! {
        TrackRow {
            title: track.title.clone(),
            artist: track.artist.clone(),
            album: track.album.clone(),
            cover_art_url: track.cover_art_url.clone(),
            duration_secs: track.duration_secs,
            codec_badge: track.codec_badge.clone(),
            is_playing: player.is_track_playing(&track.id),
            state,
            class,
            held,
            on_play,
            on_play_next: can_queue
                .then(|| EventHandler::new(move |()| player.enqueue_next(song()))),
            on_add_to_queue: can_queue
                .then(|| EventHandler::new(move |()| player.enqueue_last(song()))),
            on_artist_click: move |name: String| studio.open_artist_by_name(name),
            on_album_click: move |name: String| studio.open_album_by_name(name),
            song: DecisionSong::from(&track),
            on_decide: move |decision| studio.decide(player, song(), decision),
            on_drop: move |()| studio.decide(player, song(), SongDecision::Remove),
            on_star: move |starred| match &among_favorites {
                Some(rows) => {
                    rows.press(&song.peek().id);
                    studio.star_among_favorites(player, song(), starred);
                }
                None => studio.decide(player, song(), SongDecision::Favorite(starred)),
            },
            on_rate: move |stars| studio.rate_track(player, song(), stars),
            on_share: move |()| studio.open_share_track(&song.peek()),
            on_inspect: move |()| studio.inspect_track(song()),
            on_add_to_playlist: (!track.is_discovery)
                .then(|| EventHandler::new(move |()| studio.open_add_to_playlist(song()))),
        }
    }
}
