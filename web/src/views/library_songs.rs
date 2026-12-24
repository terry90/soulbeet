//! The Tracks section of the Library: every song of the listener's Navidrome account.

use dioxus::prelude::*;
use shared::navidrome::{LibrarySongItem, LibrarySongsQuery};
use soulbeet_i18n::format::format_number;
use soulbeet_i18n::{use_i18n, Translator};
use ui::{
    use_player, use_song_list, web_cover_art_url, DecisionSong, IconCloudOff, IconMusic,
    ListMessage, PlayerTrack, SongDecision, SongListEmpty, SongListHandle, SongListLimits, SongListMore, SongListPlace,
    SongListTools, SongPage, SongQueue, SongSource, TrackRow, TrackRowState,
    SONG_ROWS,
};

use super::library::WaysToStart;
use crate::auth::use_auth;
use crate::web_player::{use_studio, WebStudioContext};
use crate::Route;

/// Navidrome answers up to 200 songs at once.
const LIMITS: SongListLimits = SongListLimits {
    request: 200,
    queue: 500,
    pause_ms: 300,
};

pub(super) type LibrarySongs = SongListHandle<LibrarySongItem>;

/// The songs, which stay as they are while another section is open.
pub(super) fn use_library_songs(open: impl Fn() -> bool + 'static) -> LibrarySongs {
    let t = use_i18n();
    let auth = use_auth();
    let player = use_player();
    let mut studio = use_studio();
    let place = move || SongListPlace {
        source: studio.navidrome_info().map(|info| SongSource {
            session: auth.user_id().unwrap_or_default(),
            server: info.base_url,
            username: info.username,
            offline_only: false,
        }),
        revision: (studio.library_rev)(),
        open: open(),
        online: !player.offline_only(),
    };
    use_song_list(
        LIMITS,
        place,
        move |request| async move {
            let query = request.query;
            let page = auth
                .call(api::get_library_songs(LibrarySongsQuery {
                    query: (!query.text.is_empty()).then_some(query.text),
                    sort: query.sort,
                    ascending: query.ascending,
                    starred_only: false,
                    offset: request.offset,
                    limit: request.limit,
                }))
                .await
                .ok()?;
            Some(SongPage {
                songs: page.songs,
                total: page.total,
            })
        },
        move |queue: SongQueue<LibrarySongItem>| {
            let tracks = tracks_of(&queue.songs, studio, t);
            if tracks.is_empty() {
                return;
            }
            if queue.cut_short {
                let count = tracks.len() as u64;
                studio.show_toast(t.library_queue_cut_short(count, format_number(t.0, count)));
            }
            if queue.shuffle {
                player.play_queue_shuffled(tracks);
            } else {
                player.play_queue(tracks, 0);
            }
        },
    )
}

fn format_library_codec_badge(suffix: Option<&str>, bit_rate: Option<u32>) -> Option<String> {
    let ext = suffix?.trim().to_ascii_uppercase();
    if ext.is_empty() {
        return None;
    }
    if matches!(ext.as_str(), "FLAC" | "ALAC" | "WAV" | "AIFF") {
        return Some(ext);
    }
    if let Some(br) = bit_rate.filter(|&b| b > 0) {
        Some(format!("{ext} {br}"))
    } else {
        Some(ext)
    }
}

fn library_song_to_player_track(item: &LibrarySongItem, t: Translator) -> PlayerTrack {
    let cover_id = item
        .cover_art_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(item.id.as_str())
        .to_string();
    let cover_art_url = (!cover_id.is_empty()).then(|| web_cover_art_url(&cover_id, 256));
    let artist = if item.artist.trim().is_empty() {
        t.modal_unknown_artist().to_string()
    } else {
        item.artist.clone()
    };
    let album = (!item.album.trim().is_empty()).then(|| item.album.clone());
    PlayerTrack {
        id: item.id.clone(),
        title: item.title.clone(),
        artist,
        album_id: item.album_id.clone(),
        album,
        cover_art_url,
        cover_art_id: (!cover_id.is_empty()).then_some(cover_id),
        duration_secs: (item.duration > 0).then_some(item.duration),
        is_discovery: false,
        is_seasonal: false,
        discovery_track_id: None,
        days_remaining: None,
        starred: item.starred,
        rating: item.user_rating.unwrap_or(0).min(5),
        codec_badge: format_library_codec_badge(item.suffix.as_deref(), item.bit_rate),
        suffix: item.suffix.clone(),
        content_type: None,
        is_offline_cached: false,
        reason_label: None,
        replay_gain: None,
        origin: shared::endless::QueueItemOrigin::Manual,
        untold: Default::default(),
    }
}

/// The songs as the player takes them, without those deleted since they were loaded.
fn tracks_of(songs: &[LibrarySongItem], studio: WebStudioContext, t: Translator) -> Vec<PlayerTrack> {
    let deleted = studio.deleted_song_ids.read();
    songs
        .iter()
        .filter(|song| !deleted.contains(&song.id))
        .map(|song| {
            let mut track = library_song_to_player_track(song, t);
            studio.apply_curation_overrides(&mut track);
            track
        })
        .collect()
}

/// Title and line of a list without songs and without a filter.
fn nothing_here(
    t: Translator,
    has_navidrome: bool,
    offline_only: bool,
) -> (&'static str, Option<&'static str>) {
    if offline_only {
        (t.modal_offline_only(), Some(t.library_empty_tracks_offline()))
    } else if !has_navidrome {
        (t.library_empty_tracks_connect(), None)
    } else {
        (t.library_empty_tracks_none(), None)
    }
}

#[component]
pub(super) fn LibrarySongsPanel(
    list: LibrarySongs,
    on_import_playlist: EventHandler<()>,
    on_import_disk: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    let player = use_player();
    let studio = use_studio();
    let offline_only = player.offline_only();
    let has_navidrome = studio.navidrome_info().is_some();
    let (title, line) = nothing_here(t, has_navidrome, offline_only);
    let icon = if offline_only {
        rsx! { IconCloudOff { size: 28 } }
    } else {
        rsx! { IconMusic { size: 28 } }
    };
    let tracks = use_memo(move || {
        let list = list.read();
        tracks_of(list.songs(), studio, t)
    });
    let settled = list.read().settled();
    let other_words = list.read().other_words();
    let tracks = tracks.read();

    rsx! {
        SongListTools { list, disabled: offline_only || !has_navidrome, with_refresh: true }
        div { aria_busy: list.read().pending().then_some("true"),
            if tracks.is_empty() {
                SongListEmpty {
                    list,
                    waiting: !(studio.bootstrap_loaded)(),
                    ListMessage { icon, title, line: line.map(str::to_string) }
                    if has_navidrome && !offline_only {
                        div { class: "-mt-[32px] pb-[48px]",
                            WaysToStart { on_import_playlist, on_import_disk }
                        }
                    }
                }
            } else {
                div {
                    class: SONG_ROWS,
                    role: "list",
                    "data-song-rows": "true",
                    aria_label: if other_words { t.library_previous_tracks_aria() } else { t.library_tracks_aria() },
                    for track in tracks.iter() {
                        SongRowHere { key: "{track.id}", list, track: track.clone(), held: !settled }
                    }
                }
                SongListMore { list, disabled: offline_only }
            }
        }
    }
}

/// One song. It plays the whole list from here on, but only a list that answers the filter.
#[component]
fn SongRowHere(list: LibrarySongs, track: PlayerTrack, held: bool) -> Element {
    let t = use_i18n();
    let auth = use_auth();
    let player = use_player();
    let mut studio = use_studio();
    let navigator = use_navigator();
    let offline_only = player.offline_only();
    let state = TrackRowState::of(&track, offline_only);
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
            song: DecisionSong::from(&track),
            on_decide: move |decision| studio.decide(auth, player, song(), decision),
            held,
            on_play: move |()| {
                let queue = list.peek().playable().map(|songs| tracks_of(songs, studio, t));
                let queue = queue.unwrap_or_default();
                if let Some(index) = queue.iter().position(|q| q.id == song.peek().id) {
                    player.play_queue(queue, index);
                }
            },
            on_play_next: move |()| player.enqueue_next(song()),
            on_add_to_queue: move |()| player.enqueue_last(song()),
            on_add_to_playlist: move |()| {
                let song = song.peek();
                studio.open_add_to_playlist(song.title.clone(), vec![song.id.clone()]);
            },
            on_artist_click: move |artist| {
                let list = list.peek();
                let known = list.songs().iter().find(|s| s.id == song.peek().id);
                if let Some(id) = known.and_then(|s| s.artist_id.clone()) {
                    navigator.push(Route::ArtistDetailPage { id });
                } else {
                    studio.navigate_to_artist(navigator, artist);
                }
            },
            on_album_click: move |album| {
                if let Some(id) = song.peek().album_id.clone() {
                    navigator.push(Route::AlbumDetailPage { id });
                } else {
                    studio.navigate_to_album(navigator, album);
                }
            },
            on_star: move |starred| {
                list.edit(&song.peek().id, |s| s.starred = starred);
                studio.decide(auth, player, song(), SongDecision::Favorite(starred));
            },
            on_rate: move |stars: u8| {
                let stars = stars.min(5);
                list.edit(&song.peek().id, |s| s.user_rating = (stars > 0).then_some(stars));
                studio.rate_track(auth, player, song(), stars);
            },
            on_share: move |()| studio.open_share_track(&song.peek()),
            on_inspect: move |()| studio.inspect_track(auth, song()),
            on_drop: (!offline_only).then(|| {
                EventHandler::new(move |()| studio.decide(auth, player, song(), SongDecision::Remove))
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use soulbeet_i18n::Locale;

    fn song_item(id: &str, title: &str) -> LibrarySongItem {
        LibrarySongItem {
            id: id.to_string(),
            title: title.to_string(),
            artist: "Static Harbor".to_string(),
            artist_id: Some("ar-1".to_string()),
            album: "Winter Songs".to_string(),
            album_id: Some("al-1".to_string()),
            duration: 215,
            track_number: Some(1),
            year: Some(2024),
            genre: Some("Ambient".to_string()),
            bit_rate: Some(320),
            suffix: Some("mp3".to_string()),
            starred: true,
            user_rating: Some(4),
            play_count: Some(12),
            cover_art_id: Some(id.to_string()),
            created: Some("2026-10-15T08:00:00Z".to_string()),
        }
    }

    #[test]
    fn library_song_to_player_track_maps_cover_codec_and_curation() {
        let t = Translator::new(Locale::En);
        let track = library_song_to_player_track(&song_item("s1", "Northern Line"), t);
        assert_eq!(track.id, "s1");
        assert_eq!(track.title, "Northern Line");
        assert_eq!(track.artist, "Static Harbor");
        assert_eq!(track.album.as_deref(), Some("Winter Songs"));
        assert_eq!(track.duration_secs, Some(215));
        assert!(track.starred);
        assert_eq!(track.rating, 4);
        assert_eq!(track.codec_badge.as_deref(), Some("MP3 320"));
        assert!(track
            .cover_art_url
            .as_deref()
            .is_some_and(|u| u.contains("s1")));
    }

    #[test]
    fn empty_tracks_message_handles_all_states() {
        let t = Translator::new(Locale::En);
        for has_navidrome in [true, false] {
            let (title, line) = nothing_here(t, has_navidrome, true);
            assert!(title.contains("Offline only") && line.is_some());
        }
        assert!(nothing_here(t, false, false).0.contains("Connect Navidrome"));
        assert!(nothing_here(t, true, false).0.contains("No tracks found"));
    }
}
