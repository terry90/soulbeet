//! The Discovery and Stats sections of the desktop Library.

use std::sync::Arc;

use client_core::SoulbeetCore;
use dioxus::prelude::*;
use shared::navidrome::{LibraryStats, TopPlayedTrack};
use soulbeet_i18n::format::format_number;
use soulbeet_i18n::use_i18n;
use ui::dashboard::StatsOverview;
use ui::{
    use_player, IconAlertTriangle, ListMessage, PlayerTrack, SectionCount, SongRowsLoading,
    SONG_ROWS,
};

use super::library_songs::LibrarySong;
use crate::desktop_state::{load_pending_discovery_tracks, load_tracks_by_ids, use_desktop_studio};

/// The Discovery songs that still wait for a decision, read anew whenever something changed.
fn use_waiting_songs() -> Memo<Option<Vec<PlayerTrack>>> {
    let studio = use_desktop_studio();
    let player = use_player();
    let read = use_resource(move || {
        let core = studio.core.read().clone();
        let _rev = (studio.library_revision)();
        let offline = player.offline_only();
        async move {
            match core {
                Some(core) => Some(load_pending_discovery_tracks(&core, offline).await),
                None => None,
            }
        }
    });
    use_memo(move || {
        let songs = read.read().clone().flatten()?;
        let waiting = studio.undecided(songs).into_iter();
        Some(waiting.map(|(song, _)| song).collect())
    })
}

#[component]
pub(super) fn DiscoveryPanel() -> Element {
    let t = use_i18n();
    let player = use_player();
    let waiting = use_waiting_songs();
    let Some(songs) = waiting() else {
        return rsx! {
            SongRowsLoading { label: t.library_loading_discovery_aria(), count: 5 }
        };
    };
    if songs.is_empty() {
        return rsx! {
            div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-8 text-center text-[13px] text-beet-text-secondary",
                "{t.library_no_pending_discovery()}"
            }
        };
    }
    let count = songs.len() as u64;
    rsx! {
        SectionCount { text: t.library_starred_track_count(count, format_number(t.0, count)) }
        div { class: SONG_ROWS, role: "list", aria_label: t.home_pending_discovery_aria(),
            for (nth, track) in songs.iter().enumerate() {
                LibrarySong {
                    key: "{track.id}",
                    track: track.clone(),
                    on_play: {
                        let all = songs.clone();
                        move |()| player.play_queue(all.clone(), nth)
                    },
                }
            }
        }
    }
}

#[component]
pub(super) fn StatsPanel() -> Element {
    let t = use_i18n();
    let player = use_player();
    let mut studio = use_desktop_studio();
    let ui::OpenOneStarDeletion(open_one_star) = use_context();
    use_effect(move || studio.one_star.check());
    let waiting = use_waiting_songs();
    let mut again = use_signal(|| 0u32);
    let stats = use_resource(move || {
        let core = studio.core.read().clone();
        let _ = ((studio.library_revision)(), again());
        async move { Some(count(core?).await) }
    });
    let play = use_callback(move |song: TopPlayedTrack| {
        let Some(core) = studio.core.peek().clone() else {
            return;
        };
        let ids: Vec<String> = match &*stats.peek() {
            Some(Some(Some(stats))) => (stats.top_played_tracks.iter())
                .map(|song| song.song_id.clone())
                .collect(),
            _ => return,
        };
        let generation = player.state_signal().peek().queue_generation;
        spawn(async move {
            let songs = load_tracks_by_ids(&core, &ids).await;
            let start = songs
                .iter()
                .position(|track| track.id == song.song_id)
                .unwrap_or(0);
            if player.state_signal().peek().queue_generation == generation {
                studio.play_collection(player, songs, start, t.dashboard_most_played_tracks());
            }
        });
    });
    let refreshing = stats.pending();
    let known = stats.read().clone().flatten();
    rsx! {
        match known {
            Some(Some(stats)) => rsx! {
                StatsOverview {
                    stats,
                    pending_triage: waiting.read().as_ref().map(Vec::len),
                    on_play_track: play,
                    on_refresh: move |()| again += 1,
                    refreshing,
                    one_star: studio.one_star.shown(),
                    on_check_one_star: move |()| studio.one_star.check(),
                    on_manage_one_star: open_one_star,
                }
            },
            Some(None) => rsx! {
                ListMessage {
                    icon: rsx! { IconAlertTriangle { size: 28 } },
                    title: t.library_stats_failed(),
                    action: t.modal_retry(),
                    on_action: move |()| again += 1,
                    busy: refreshing,
                    failed: true,
                }
            },
            None => rsx! {
                p { class: "py-10 text-center text-beet-text-tertiary text-[13px]", "{t.library_loading_stats()}" }
            },
        }
    }
}

/// None if the local copy could not be read.
async fn count(core: Arc<SoulbeetCore>) -> Option<LibraryStats> {
    core.library_insights()
        .await
        .inspect_err(|err| tracing::warn!("Could not count the local library: {err}"))
        .ok()
}
