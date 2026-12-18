//! Desktop Studio Home View: powered directly by local SQLite `SoulbeetCore` (0ms offline).

use client_core::models::PinTarget;
use dioxus::prelude::*;
use ui::{
    use_i18n, use_player, ArtFallbackKind, CoverImage, IconCloudCheck, IconCompass, IconDownload,
    IconListPlus, IconPlay, IconRefreshCw, IconSparkles, StudioNavSection, TrackRow, TrackRowState,
};

use crate::desktop_state::{
    desktop_cover_art_url, load_home_snapshot, load_tracks_for_album, use_desktop_studio,
    HomeSnapshot,
};

#[component]
pub fn HomeView() -> Element {
    let t = use_i18n();
    let mut studio = use_desktop_studio();
    let player = use_player();
    let offline_only = player.offline_only();
    // The player state changes on every playback tick; the memo wakes loaders only on a mode change.
    let offline_memo = use_memo(move || player.offline_only());

    // All reactive reads happen INSIDE `use_resource` so Dioxus tracks `core`,
    // `library_revision`, and `offline_only` automatically!
    let snapshot = use_resource(move || {
        let core = studio.core.read().clone();
        let _rev = (studio.library_revision)();
        let offline = offline_memo();
        async move {
            match core {
                Some(c) => load_home_snapshot(&c, offline).await,
                None => HomeSnapshot::default(),
            }
        }
    });

    let data = snapshot.read().clone().unwrap_or_default();
    let sync_st = studio.sync_status.read().clone();
    let current_id = player.current_track().map(|t| t.id);
    let is_playing = player.is_playing();

    rsx! {
        div { class: "p-6 space-y-8 max-w-6xl mx-auto",
            // Quick Stats + Discovery Triage Callout
            div { class: "flex flex-wrap items-center justify-between gap-4",
                div {
                    h2 { class: "text-[22px] font-bold tracking-[-0.02em] text-beet-text-primary",
                        "{t.home_jump_back_in()}"
                    }
                    p { class: "tabular-nums-mono text-[11px] font-semibold uppercase tracking-wider text-beet-text-tertiary mt-1",
                        "{t.home_desktop_library_stats(data.total_track_count, data.cached_track_count)}"
                    }
                }
                div { class: "flex items-center gap-2",
                    if data.pending_discovery_count > 0 {
                        button {
                            r#type: "button",
                            class: "inline-flex items-center gap-2 h-9 px-4 rounded-full bg-beet-accent-surface border border-beet-accent/35 text-beet-accent-text hover:brightness-110 text-[13px] font-semibold cursor-pointer transition-[filter]",
                            onclick: move |_| studio.active_section.set(StudioNavSection::Discover),
                            IconSparkles { size: 14 }
                            span { "{t.home_desktop_pending_triage_cta(data.pending_discovery_count)}" }
                        }
                    }
                    button {
                        r#type: "button",
                        disabled: sync_st.syncing || offline_only,
                        class: "inline-flex items-center gap-1.5 h-9 px-3.5 rounded-full bg-beet-surface border border-beet-border-default text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high disabled:opacity-40 disabled:cursor-not-allowed disabled:pointer-events-none text-[12px] font-medium cursor-pointer transition-colors",
                        onclick: move |_| studio.sync_now(false),
                        IconRefreshCw { size: 14 }
                        span { if sync_st.syncing { "{t.discover_syncing()}" } else { "{t.home_desktop_sync_now()}" } }
                    }
                }
            }

            // Empty Library Prompt
            if data.total_track_count == 0 {
                div { class: "rounded-[14px] bg-beet-surface border border-beet-border-subtle p-8 text-center space-y-3",
                    IconCompass { size: 32, class: "mx-auto text-beet-accent-text".to_string() }
                    h3 { class: "text-[17px] font-semibold text-beet-text-primary",
                        "{t.home_desktop_empty_title()}"
                    }
                    p { class: "text-[13px] text-beet-text-secondary max-w-md mx-auto",
                        "{t.home_desktop_empty_body()}"
                    }
                    button {
                        r#type: "button",
                        disabled: sync_st.syncing || offline_only,
                        class: "inline-flex items-center gap-2 h-10 px-5 rounded-full bg-beet-leaf-solid text-beet-leaf-ink text-[14px] font-semibold hover:brightness-105 disabled:opacity-40 disabled:cursor-not-allowed disabled:pointer-events-none cursor-pointer",
                        onclick: move |_| studio.sync_now(true),
                        IconRefreshCw { size: 15 }
                        span { "{t.home_desktop_run_full_sync()}" }
                    }
                }
            }

            // Recent Albums Bento Grid
            if !data.recent_albums.is_empty() {
                section { class: "space-y-3",
                    h3 { class: "text-[17px] font-semibold tracking-[-0.015em] text-beet-text-primary",
                        "{t.home_desktop_recent_albums()}"
                    }
                    div { class: "grid grid-cols-2 sm:grid-cols-3 md:grid-cols-4 xl:grid-cols-6 gap-3",
                        for album in data.recent_albums.iter() {
                            {
                                let album_id_open = album.id.clone();
                                let album_id_play = album.id.clone();
                                let album_id_pin = album.id.clone();
                                let album_name = album.name.clone();
                                let album_name_play = album.name.clone();
                                let art_url = desktop_cover_art_url(album.cover_art_id.as_deref());
                                rsx! {
                                    div {
                                        key: "{album.id}",
                                        class: "group rounded-[12px] bg-beet-surface border border-beet-border-subtle hover:border-beet-border-default p-2.5 flex flex-col gap-2 transition-colors cursor-pointer",
                                        onclick: move |_| studio.open_album_detail(album_id_open.clone()),
                                        div { class: "relative aspect-square w-full rounded-[8px] overflow-hidden bg-beet-surface-high flex items-center justify-center",
                                            CoverImage {
                                                src: art_url,
                                                alt: album.name.clone(),
                                                kind: ArtFallbackKind::Album,
                                                icon_size: 28,
                                            }
                                            button {
                                                r#type: "button",
                                                title: t.mix_card_play_aria(&album.name),
                                                aria_label: t.mix_card_play_aria(&album.name),
                                                class: "absolute bottom-2 right-2 w-9 h-9 rounded-full bg-beet-leaf-solid text-beet-leaf-ink flex items-center justify-center opacity-0 group-hover:opacity-100 focus-visible:opacity-100 transition-opacity shadow-lg cursor-pointer hover:brightness-105",
                                                onclick: move |evt| {
                                                    evt.stop_propagation();
                                                    let aid = album_id_play.clone();
                                                    let label = album_name_play.clone();
                                                    if let Some(core) = studio.core.peek().clone() {
                                                        spawn(async move {
                                                            let tracks = load_tracks_for_album(&core, &aid).await;
                                                            studio.play_collection(player, tracks, 0, &label);
                                                        });
                                                    }
                                                },
                                                IconPlay { size: 15, filled: true, class: "ml-0.5".to_string() }
                                            }
                                        }
                                        div { class: "min-w-0 flex items-start justify-between gap-1",
                                            div { class: "min-w-0",
                                                p { class: "text-[13px] font-semibold text-beet-text-primary truncate",
                                                    "{album.name}"
                                                }
                                                p { class: "text-[12px] text-beet-text-secondary truncate",
                                                    "{album.artist_name}"
                                                }
                                            }
                                            button {
                                                r#type: "button",
                                                title: "{t.home_desktop_pin_album_offline()}",
                                                aria_label: t.home_desktop_pin_album_aria(&album.name),
                                                class: "w-7 h-7 rounded-md inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-leaf-text hover:bg-beet-leaf-surface shrink-0 cursor-pointer transition-colors",
                                                onclick: move |evt| {
                                                    evt.stop_propagation();
                                                    studio.pin_target_offline(
                                                        PinTarget::Album(album_id_pin.clone()),
                                                        album_name.clone(),
                                                    );
                                                },
                                                IconDownload { size: 13 }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // Starred Favorites
            if !data.starred_tracks.is_empty() {
                section { class: "space-y-3",
                    div { class: "flex items-center justify-between gap-2",
                        h3 { class: "text-[17px] font-semibold tracking-[-0.015em] text-beet-text-primary",
                            "{t.home_starred_favorites()}"
                        }
                        div { class: "flex items-center gap-2",
                            button {
                                r#type: "button",
                                class: "inline-flex items-center gap-1.5 h-8 px-3 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-secondary hover:text-beet-leaf-text text-[12px] font-medium cursor-pointer",
                                onclick: move |_| studio.pin_target_offline(PinTarget::Starred, t.home_starred_favorites().into()),
                                IconCloudCheck { size: 13 }
                                span { "{t.home_desktop_pin_starred()}" }
                            }
                            {
                                let tracks_play = data.starred_tracks.clone();
                                rsx! {
                                    button {
                                        r#type: "button",
                                        class: "inline-flex items-center gap-1.5 h-8 px-3.5 rounded-full bg-beet-leaf-solid text-beet-leaf-ink text-[12px] font-semibold cursor-pointer",
                                        onclick: move |_| studio.play_collection(player, tracks_play.clone(), 0, t.home_starred_favorites()),
                                        IconPlay { size: 12, filled: true }
                                        span { "{t.home_desktop_play_all()}" }
                                    }
                                }
                            }
                        }
                    }
                    div { class: "space-y-1", role: "list",
                        for (idx, track) in data.starred_tracks.iter().take(10).enumerate() {
                            {
                                let all = data.starred_tracks.clone();
                                let t_star = track.clone();
                                let t_rate = track.clone();
                                let t_keep = track.clone();
                                let t_drop = track.clone();
                                let t_share = track.clone();
                                let t_inspect = track.clone();
                                let t_pl = track.clone();
                                let row_playing = current_id.as_deref() == Some(track.id.as_str()) && is_playing;
                                let row_state = if offline_only && !track.is_offline_cached {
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
                                rsx! {
                                    div {
                                        key: "star-{track.id}",
                                        class: "flex items-center gap-1",
                                        div { class: "flex-1 min-w-0",
                                            TrackRow {
                                                title: track.title.clone(),
                                                artist: track.artist.clone(),
                                                album: track.album.clone(),
                                                cover_art_url: track.cover_art_url.clone(),
                                                duration_secs: track.duration_secs,
                                                codec_badge: track.codec_badge.clone(),
                                                is_playing: row_playing,
                                                state: row_state,
                                                on_play: move |_| player.play_queue(all.clone(), idx),
                                                on_keep: move |_| studio.keep_track(player, t_keep.clone()),
                                                on_drop: move |_| studio.drop_track(player, t_drop.clone()),
                                                on_star: move |next| studio.star_track(player, t_star.clone(), next),
                                                on_rate: move |r| studio.rate_track(player, t_rate.clone(), r),
                                                on_share: move |_| studio.open_share_track(&t_share),
                                                on_inspect: move |_| studio.inspect_track(t_inspect.clone()),
                                            }
                                        }
                                        button {
                                            r#type: "button",
                                            title: "{t.home_desktop_add_to_playlist()}",
                                            aria_label: t.home_desktop_add_to_playlist_aria(&track.title),
                                            class: "w-7 h-7 rounded-md inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-leaf-text hover:bg-beet-surface-high shrink-0 cursor-pointer transition-colors",
                                            onclick: move |_| studio.open_add_to_playlist(t_pl.clone()),
                                            IconListPlus { size: 14 }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // Recently Played / Updated Tracks
            if !data.recent_tracks.is_empty() {
                section { class: "space-y-3",
                    h3 { class: "text-[17px] font-semibold tracking-[-0.015em] text-beet-text-primary",
                        "{t.home_desktop_recently_played_added()}"
                    }
                    div { class: "space-y-1", role: "list",
                        for (idx, track) in data.recent_tracks.iter().take(12).enumerate() {
                            {
                                let all = data.recent_tracks.clone();
                                let t_star = track.clone();
                                let t_rate = track.clone();
                                let t_keep = track.clone();
                                let t_drop = track.clone();
                                let t_share = track.clone();
                                let t_inspect = track.clone();
                                let t_pl = track.clone();
                                let can_add_playlist = !track.is_discovery;
                                let row_playing = current_id.as_deref() == Some(track.id.as_str()) && is_playing;
                                let row_state = if offline_only && !track.is_offline_cached {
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
                                rsx! {
                                    div {
                                        key: "rec-{track.id}",
                                        class: "flex items-center gap-1",
                                        div { class: "flex-1 min-w-0",
                                            TrackRow {
                                                title: track.title.clone(),
                                                artist: track.artist.clone(),
                                                album: track.album.clone(),
                                                cover_art_url: track.cover_art_url.clone(),
                                                duration_secs: track.duration_secs,
                                                codec_badge: track.codec_badge.clone(),
                                                is_playing: row_playing,
                                                state: row_state,
                                                on_play: move |_| player.play_queue(all.clone(), idx),
                                                on_keep: move |_| studio.keep_track(player, t_keep.clone()),
                                                on_drop: move |_| studio.drop_track(player, t_drop.clone()),
                                                on_star: move |next| studio.star_track(player, t_star.clone(), next),
                                                on_rate: move |r| studio.rate_track(player, t_rate.clone(), r),
                                                on_share: move |_| studio.open_share_track(&t_share),
                                                on_inspect: move |_| studio.inspect_track(t_inspect.clone()),
                                            }
                                        }
                                        if can_add_playlist {
                                            button {
                                                r#type: "button",
                                                title: "{t.home_desktop_add_to_playlist()}",
                                                aria_label: "{t.home_desktop_add_to_playlist_aria(&track.title)}",
                                                class: "w-7 h-7 rounded-md inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-leaf-text hover:bg-beet-surface-high shrink-0 cursor-pointer transition-colors",
                                                onclick: move |_| studio.open_add_to_playlist(t_pl.clone()),
                                                IconListPlus { size: 14 }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
