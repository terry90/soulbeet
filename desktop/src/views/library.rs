//! Desktop Studio Library & Offline Cache View: cache budget meter,
//! Pin/Unpin offline playlists & albums, Playlist CRUD (create/rename/delete/add/remove),
//! Album & Artist Detail views, local track browser, and Sync Now / Outbox controls.

use client_core::models::{LocalPlaylist, PinTarget};
use dioxus::prelude::*;
use shared::navidrome::ProfilePhase;
use soulbeet_i18n::{format as i18n_format, use_i18n};
use ui::{
    classify_local_playlist_category, format_duration, normalize_mix_slug,
    resolve_playlist_mix_sleeve_slug, use_player, ArtFallbackKind, CollectionActions, ConfirmModal,
    CoverImage, IconChevronLeft, IconCloudCheck, IconCopy, IconDownload, IconListPlus, IconPencil,
    IconPlay, IconRefreshCw, IconShuffle, IconTrash2, IconX, MenuTone, Modal, PlayerTrack,
    PlaylistArtwork, PlaylistCategory, PlaylistImportModal, PlaylistLibraryButtons,
    StudioMenuDivider, StudioMenuItem, StudioNavSection, TrackRow, TrackRowState,
};

fn desktop_playlist_cover_url(pl: &LocalPlaylist) -> Option<String> {
    if let Some(cid) = pl
        .cover_art_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return desktop_cover_art_url(Some(cid));
    }
    let id = pl.id.trim();
    if !id.is_empty() && pl.song_count > 0 {
        return desktop_cover_art_url(Some(&format!("pl-{id}")));
    }
    None
}

use crate::desktop_state::{
    desktop_cover_art_url, load_artist_detail, load_library_albums, load_library_artists,
    load_library_starred_tracks, load_tracks_for_playlist, use_desktop_studio, use_import_service,
    DesktopLibraryTab, DesktopPlaylist, StarredPlay,
};
use crate::local_album::{play_local_album, LocalAlbumCard, LocalAlbumDetail};
use crate::offline_button::OfflineButton;
use crate::views::first_songs::WaysToStart;
use crate::views::library_lists::{listed, NothingListed};
use crate::views::library_songs::{use_library_songs, LibrarySongsPanel};

const TRACKS_PAGE_SIZE: usize = 100;

type LibraryTab = DesktopLibraryTab;

#[derive(Debug, Clone, PartialEq, Eq)]
enum PlaylistFormMode {
    Create {
        initial_name: String,
        song_ids: Vec<String>,
    },
    Edit {
        playlist_id: String,
        initial_name: String,
        initial_comment: String,
    },
}

#[component]
pub fn LibraryView() -> Element {
    let t = use_i18n();
    let mut studio = use_desktop_studio();
    let player = use_player();
    let offline_only = player.offline_only();

    let mut active_tab = use_signal(move || {
        if let Some(tab) = *studio.requested_library_tab.peek() {
            tab
        } else if studio.selected_album_id.peek().is_some() {
            LibraryTab::Albums
        } else if studio.selected_artist_id.peek().is_some() {
            LibraryTab::Artists
        } else {
            LibraryTab::Playlists
        }
    });

    // Honor explicit Library tab requests (e.g. clicking Starred on Home).
    use_effect(move || {
        let requested = *studio.requested_library_tab.read();
        if let Some(tab) = requested {
            active_tab.set(tab);
            studio.requested_library_tab.set(None);
        }
    });

    // Switch to Playlists immediately whenever a playlist is selected (e.g. from Sidebar).
    use_effect(move || {
        if studio.selected_playlist_id.read().is_some() {
            active_tab.set(LibraryTab::Playlists);
        }
    });

    // Switch to Albums immediately whenever an album is opened (e.g. from Home or Artist Detail).
    use_effect(move || {
        if studio.selected_album_id.read().is_some() {
            active_tab.set(LibraryTab::Albums);
        }
    });

    // Switch to Artists immediately whenever an artist is opened.
    use_effect(move || {
        if studio.selected_artist_id.read().is_some() {
            active_tab.set(LibraryTab::Artists);
        }
    });

    let mut playlist_form = use_signal(|| None::<PlaylistFormMode>);
    let mut importing = use_signal(|| false);
    let import_service = use_import_service(|| {});
    let mut delete_confirm = use_signal(|| None::<(String, String)>);

    let selected_playlist = studio.selected_playlist_id.read().clone();
    let selected_album = studio.selected_album_id.read().clone();
    let selected_artist = studio.selected_artist_id.read().clone();

    let has_server = studio
        .config
        .read()
        .soulbeet_base_url
        .as_deref()
        .is_some_and(|u| !u.trim().is_empty());
    let playlist_mutating = (studio.playlist_mutating)();
    let can_edit_playlists = has_server && !offline_only && !playlist_mutating;

    // All reactive reads happen INSIDE each `use_resource` closure so Dioxus tracks them!
    let mut albums_res = use_resource(move || {
        let core = studio.core.read().clone();
        let _rev = (studio.library_revision)();
        let offline = player.offline_only();
        async move { Some((offline, load_library_albums(&*core?, offline).await)) }
    });

    let mut artists_res = use_resource(move || {
        let core = studio.core.read().clone();
        let _rev = (studio.library_revision)();
        let offline = player.offline_only();
        async move { Some((offline, load_library_artists(&*core?, offline).await)) }
    });

    let starred_limit = use_signal(|| TRACKS_PAGE_SIZE);
    let starred_res = use_resource(move || {
        let visible = active_tab() == LibraryTab::Starred;
        let core = studio.core.read().clone();
        let _rev = (studio.library_revision)();
        async move {
            match core {
                Some(c) if visible => Some(std::rc::Rc::<[PlayerTrack]>::from(
                    load_library_starred_tracks(&c).await,
                )),
                _ => None,
            }
        }
    });

    let tracks = use_library_songs(move || active_tab() == LibraryTab::Tracks);

    let playlist_tracks_res = use_resource(move || {
        let core = studio.core.read().clone();
        let pid = studio.selected_playlist_id.read().clone();
        let _rev = (studio.library_revision)();
        async move {
            match (core, pid) {
                (Some(c), Some(id)) => load_tracks_for_playlist(&c, &id).await,
                _ => Vec::new(),
            }
        }
    });

    let artist_detail_res = use_resource(move || {
        let core = studio.core.read().clone();
        let artist_id = studio.selected_artist_id.read().clone();
        let _rev = (studio.library_revision)();
        let offline = player.offline_only();
        async move {
            match (core, artist_id) {
                (Some(c), Some(id)) => load_artist_detail(&c, &id, offline).await,
                _ => None,
            }
        }
    });

    let playlists = studio.playlists.read().clone();
    let stats = studio.cache_stats.read().clone();
    let sync_st = studio.sync_status.read().clone();
    let current_id = player.current_track().map(|t| t.id);
    let is_playing = player.is_playing();

    let selected_playlist_item = selected_playlist
        .as_deref()
        .and_then(|id| playlists.iter().find(|p| p.playlist.id == id))
        .cloned();

    let (used_bytes, max_bytes, pct, cached_count, pinned_count) = if let Some(s) = stats {
        let max = s.max_audio_bytes.max(1);
        let p = ((s.total_audio_bytes as f64 / max as f64) * 100.0).clamp(0.0, 100.0);
        (
            s.total_audio_bytes,
            max,
            p,
            s.cached_track_count,
            s.pinned_track_count,
        )
    } else {
        (0u64, 8192u64 * 1024 * 1024, 0.0, 0u64, 0u64)
    };
    let cache_stats_summary = t.library_desktop_cache_stats(
        i18n_format::format_number(t.0, cached_count),
        i18n_format::format_number(t.0, pinned_count),
        i18n_format::format_bytes(t.0, used_bytes),
        i18n_format::format_bytes(t.0, max_bytes),
        i18n_format::format_number(t.0, sync_st.pending_outbox_count as u64),
    );

    rsx! {
        div { class: "p-6 space-y-6 max-w-6xl mx-auto",
            // Offline Cache Budget & Sync Header Card
            div { class: "rounded-[14px] bg-beet-surface border border-beet-border-subtle p-4 sm:p-5 space-y-4",
                div { class: "flex flex-wrap items-center justify-between gap-3",
                    div {
                        h2 { class: "text-[18px] font-bold text-beet-text-primary",
                            "{t.library_desktop_title()}"
                        }
                        p { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary mt-0.5",
                            "{cache_stats_summary}"
                        }
                    }

                    div { class: "flex flex-wrap items-center gap-2",
                        button {
                            r#type: "button",
                            disabled: sync_st.syncing || offline_only,
                            class: "inline-flex items-center gap-1.5 h-8 px-3 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-secondary hover:text-beet-text-primary disabled:opacity-40 disabled:cursor-not-allowed disabled:pointer-events-none text-[12px] font-medium cursor-pointer",
                            onclick: move |_| studio.sync_now(false),
                            IconRefreshCw { size: 13 }
                            span { if sync_st.syncing { "{t.library_desktop_syncing()}" } else { "{t.library_desktop_sync_now()}" } }
                        }
                    }
                }

                // Cache Budget Meter Bar
                div { class: "h-2 w-full rounded-full bg-beet-sunken overflow-hidden",
                    div {
                        class: "h-full rounded-full bg-beet-leaf-solid transition-[width] duration-300",
                        style: "width: {pct:.1}%;",
                    }
                }
            }

            // Segmented Tabs + Contextual Action
            div { class: "mb-[16px] flex flex-wrap items-center justify-between gap-3",
                div { class: "flex items-center gap-1.5 p-1 rounded-[10px] bg-beet-surface-low border border-beet-border-subtle w-fit",
                    for (tab, tab_key, label) in [
                        (LibraryTab::Playlists, "playlists", t.library_playlists()),
                        (LibraryTab::Tracks, "tracks", t.library_tracks()),
                        (LibraryTab::Albums, "albums", t.library_albums()),
                        (LibraryTab::Artists, "artists", t.library_artists()),
                        (LibraryTab::Starred, "starred", t.library_tab_starred()),
                    ] {
                        {
                            let active = active_tab() == tab;
                            rsx! {
                                button {
                                    key: "{tab_key}",
                                    r#type: "button",
                                    class: if active {
                                        "h-8 px-3.5 rounded-[7px] bg-beet-surface-high border border-beet-border-default text-beet-text-primary text-[13px] font-semibold cursor-pointer"
                                    } else {
                                        "h-8 px-3.5 rounded-[7px] border border-transparent text-beet-text-secondary hover:text-beet-text-primary text-[13px] font-medium cursor-pointer"
                                    },
                                    onclick: move |_| active_tab.set(tab),
                                    "{label}"
                                }
                            }
                        }
                    }
                }

                if active_tab() == LibraryTab::Playlists {
                    PlaylistLibraryButtons {
                        disabled: if !has_server {
                            Some(t.library_desktop_connect_create_pl())
                        } else {
                            offline_only.then(|| t.library_desktop_offline_create_pl())
                        },
                        on_new: move |()| {
                            playlist_form.set(Some(PlaylistFormMode::Create {
                                initial_name: String::new(),
                                song_ids: Vec::new(),
                            }));
                        },
                        on_import: move |()| importing.set(true),
                    }
                }
            }

            // Tab Content
            match active_tab() {
                LibraryTab::Playlists => {
                    let overlaid_mixes = studio.overlaid_contextual_mixes();
                    rsx! {
                    div { class: "grid grid-cols-1 lg:grid-cols-3 gap-5",
                        // Left: Grouped Playlists List with 1-tap Offline Pinning
                        div { class: "space-y-4",
                            {
                                let classified: Vec<(&DesktopPlaylist, PlaylistCategory)> = playlists
                                    .iter()
                                    .map(|item| {
                                        let cat = classify_local_playlist_category(
                                            &item.playlist.kind,
                                            item.playlist.comment.as_deref(),
                                            item.playlist.is_smart,
                                        );
                                        (item, cat)
                                    })
                                    .collect();
                                let user_items: Vec<(&DesktopPlaylist, PlaylistCategory)> = classified
                                    .iter()
                                    .copied()
                                    .filter(|(_, cat)| !cat.is_soulbeet_mix())
                                    .collect();
                                let mut mix_items: Vec<(&DesktopPlaylist, PlaylistCategory)> = classified
                                    .iter()
                                    .copied()
                                    .filter(|(item, cat)| {
                                        if !cat.is_soulbeet_mix() {
                                            return false;
                                        }
                                        let is_prep = overlaid_mixes.iter().any(|m| {
                                            m.is_preparing()
                                                && (m.navidrome_playlist_id.as_deref()
                                                    == Some(item.playlist.id.as_str())
                                                    || item.playlist.slug.as_deref().is_some_and(|s| {
                                                        s.eq_ignore_ascii_case(&m.slug)
                                                    }))
                                        });
                                        !(*cat == PlaylistCategory::Seasonal
                                            && item.playlist.song_count <= 0
                                            && !is_prep)
                                    })
                                    .collect();
                                mix_items.sort_by_key(|(_, cat)| cat.sort_rank());
                                let synth_preparing_mixes: Vec<_> = overlaid_mixes
                                    .iter()
                                    .filter(|m| {
                                        m.is_preparing()
                                            && !mix_items.iter().any(|(item, _)| {
                                                m.navidrome_playlist_id.as_deref()
                                                    == Some(item.playlist.id.as_str())
                                                    || item.playlist.slug.as_deref().is_some_and(|s| {
                                                        s.eq_ignore_ascii_case(&m.slug)
                                                    })
                                            })
                                    })
                                    .cloned()
                                    .collect();
                                let active_pl_id = player.active_playlist_id();
                                let active_mix_slug = player.active_mix_slug();

                                if playlists.is_empty() && synth_preparing_mixes.is_empty() {
                                    rsx! {
                                        div { class: "space-y-[16px] rounded-[12px] bg-beet-surface border border-beet-border-subtle p-8 text-center text-[13px] text-beet-text-tertiary",
                                            p { "{t.library_desktop_no_playlists()}" }
                                            // Import Playlist stands above.
                                            WaysToStart {}
                                        }
                                    }
                                } else {
                                    rsx! {
                                        if !user_items.is_empty() {
                                            div { class: "space-y-2",
                                                p { class: "px-1 tabular-nums-mono text-[10px] font-semibold uppercase tracking-wider text-beet-text-tertiary",
                                                    "{t.nav_your_playlists()}"
                                                }
                                                for (item, category) in user_items.iter() {
                                                    {
                                                        let row_slug = resolve_playlist_mix_sleeve_slug(
                                                            item.playlist.slug.as_deref(),
                                                            &item.playlist.name,
                                                            item.playlist.comment.as_deref(),
                                                        );
                                                        let is_playing_pl = active_pl_id.as_deref()
                                                            == Some(item.playlist.id.as_str())
                                                            || row_slug.as_deref().is_some_and(|s| {
                                                                active_mix_slug.as_deref().is_some_and(|a| {
                                                                    normalize_mix_slug(a) == normalize_mix_slug(s)
                                                                })
                                                            });
                                                        rsx! {
                                                            DesktopPlaylistRow {
                                                                key: "pl-user-{item.playlist.id}",
                                                                item: (*item).clone(),
                                                                category: *category,
                                                                is_selected: selected_playlist.as_deref() == Some(item.playlist.id.as_str()),
                                                                is_playing_playlist: is_playing_pl,
                                                                on_select: move |pid| studio.selected_playlist_id.set(Some(pid)),
                                                                on_toggle_pin: move |(pid, pname, pinned)| {
                                                                    if pinned {
                                                                        studio.unpin_target_offline(PinTarget::Playlist(pid), pname);
                                                                    } else {
                                                                        studio.pin_target_offline(PinTarget::Playlist(pid), pname);
                                                                    }
                                                                },
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }

                                        if !mix_items.is_empty() || !synth_preparing_mixes.is_empty() {
                                            div { class: "space-y-2",
                                                p { class: "px-1 tabular-nums-mono text-[10px] font-semibold uppercase tracking-wider text-beet-text-tertiary",
                                                    "{t.library_discovery_and_mixes()}"
                                                }
                                                for (item, category) in mix_items.iter() {
                                                    {
                                                        let matched_mix = overlaid_mixes
                                                            .iter()
                                                            .find(|m| {
                                                                m.navidrome_playlist_id.as_deref()
                                                                    == Some(item.playlist.id.as_str())
                                                                    || item.playlist.slug.as_deref().is_some_and(|s| {
                                                                        s.eq_ignore_ascii_case(&m.slug)
                                                                    })
                                                            });
                                                        let mut row = (*item).clone();
                                                        if let Some(mix) = matched_mix {
                                                            row.playlist.name = ui::format_mix_title(mix);
                                                        }
                                                        let matched_prep = matched_mix.and_then(|m| {
                                                            ui::studio::i18n::format_mix_prep_status_localized(m, t)
                                                        });
                                                        let preparing_active = matched_mix
                                                            .is_some_and(|m| m.is_actively_preparing());
                                                        let preparing_queued = matched_mix
                                                            .is_some_and(|m| m.is_queued());
                                                        let row_slug = resolve_playlist_mix_sleeve_slug(
                                                            item.playlist.slug.as_deref(),
                                                            &item.playlist.name,
                                                            item.playlist.comment.as_deref(),
                                                        );
                                                        let is_playing_pl = active_pl_id.as_deref()
                                                            == Some(item.playlist.id.as_str())
                                                            || row_slug.as_deref().is_some_and(|s| {
                                                                active_mix_slug.as_deref().is_some_and(|a| {
                                                                    normalize_mix_slug(a) == normalize_mix_slug(s)
                                                                })
                                                            });
                                                        rsx! {
                                                            DesktopPlaylistRow {
                                                                key: "pl-mix-{item.playlist.id}",
                                                                item: row,
                                                                category: *category,
                                                                is_selected: selected_playlist.as_deref() == Some(item.playlist.id.as_str()),
                                                                is_playing_playlist: is_playing_pl,
                                                                preparing_label: matched_prep,
                                                                preparing_active,
                                                                preparing_queued,
                                                                on_select: move |pid| studio.selected_playlist_id.set(Some(pid)),
                                                                on_toggle_pin: move |(pid, pname, pinned)| {
                                                                    if pinned {
                                                                        studio.unpin_target_offline(PinTarget::Playlist(pid), pname);
                                                                    } else {
                                                                        studio.pin_target_offline(PinTarget::Playlist(pid), pname);
                                                                    }
                                                                },
                                                            }
                                                        }
                                                    }
                                                }
                                                for mix in synth_preparing_mixes.iter() {
                                                    {
                                                        let cat = match mix.kind {
                                                            shared::recommendation::ContextualMixKind::Seasonal => {
                                                                PlaylistCategory::Seasonal
                                                            }
                                                            shared::recommendation::ContextualMixKind::Rolling => {
                                                                PlaylistCategory::Discovery
                                                            }
                                                            shared::recommendation::ContextualMixKind::Moment => {
                                                                PlaylistCategory::MomentMix
                                                            }
                                                        };
                                                        let title = ui::studio::i18n::format_mix_title_localized(mix, t);
                                                        let prep_label = ui::studio::i18n::format_mix_prep_status_localized(mix, t)
                                                            .unwrap_or_else(|| t.nav_prep_preparing().to_string());
                                                        let is_active_prep = mix.is_actively_preparing();
                                                        let is_queued = mix.is_queued();
                                                        let (synth_border_cls, synth_dot_cls, synth_text_cls) =
                                                            if is_active_prep {
                                                                (
                                                                    "border-beet-accent/40 hover:border-beet-accent/55",
                                                                    "bg-beet-accent animate-pulse motion-reduce:animate-none",
                                                                    "text-beet-accent-text",
                                                                )
                                                            } else if is_queued {
                                                                (
                                                                    "border-beet-accent/30 hover:border-beet-accent/45",
                                                                    "bg-beet-accent",
                                                                    "text-beet-accent-text",
                                                                )
                                                            } else {
                                                                (
                                                                    "border-beet-border-default hover:border-beet-border-strong",
                                                                    "bg-beet-text-tertiary",
                                                                    "text-beet-text-secondary",
                                                                )
                                                            };
                                                        let synth_id = format!("mix:{}", mix.slug);
                                                        let tag_cls = match cat {
                                                            PlaylistCategory::Seasonal
                                                            | PlaylistCategory::Discovery => {
                                                                "bg-beet-accent-surface border-beet-accent/30 text-beet-accent-text"
                                                            }
                                                            PlaylistCategory::MomentMix => {
                                                                "bg-beet-leaf-surface border-beet-leaf-solid/30 text-beet-leaf-text"
                                                            }
                                                            PlaylistCategory::Smart
                                                            | PlaylistCategory::User => {
                                                                "bg-beet-surface-high border-beet-border-subtle text-beet-text-tertiary"
                                                            }
                                                        };
                                                        rsx! {
                                                            button {
                                                                key: "pl-mix-prep-{mix.slug}",
                                                                r#type: "button",
                                                                class: "w-full flex items-center justify-between gap-2 p-2.5 rounded-[10px] bg-beet-surface border {synth_border_cls} opacity-80 hover:opacity-100 text-left transition-[border-color,opacity] cursor-pointer",
                                                                onclick: move |_| studio.open_playlist_detail(synth_id.clone()),
                                                                div { class: "flex items-center gap-2.5 flex-1 min-w-0",
                                                                    div { class: "w-10 h-10 rounded-[8px] overflow-hidden border border-beet-border-subtle shrink-0 flex items-center justify-center",
                                                                        PlaylistArtwork {
                                                                            mix_slug: Some(mix.slug.clone()),
                                                                            cover_art_url: None,
                                                                            alt: title.clone(),
                                                                            svg_id_prefix: format!("desk-pl-prep-{}", mix.slug),
                                                                            icon_size: 18,
                                                                            is_active: false,
                                                                        }
                                                                    }
                                                                    div { class: "min-w-0 space-y-0.5",
                                                                        p { class: "text-[13px] font-semibold text-beet-text-primary truncate", "{title}" }
                                                                        div { class: "flex items-center gap-1.5 flex-wrap min-w-0",
                                                                            span { class: "inline-flex items-center gap-1.5 min-w-0 max-w-full tabular-nums-mono text-[10px] font-semibold {synth_text_cls}",
                                                                                span { class: "w-1.5 h-1.5 rounded-full {synth_dot_cls} shrink-0" }
                                                                                span { class: "truncate", "{prep_label}" }
                                                                            }
                                                                            if let Some(tag) = cat.badge_label_localized(t) {
                                                                                span { class: "px-1.5 py-0.5 rounded border tabular-nums-mono text-[9px] font-semibold tracking-wider {tag_cls}",
                                                                                    "{tag}"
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
                                }
                            }
                        }

                        // Right: Selected Playlist Detail & Tracks
                        div { class: "lg:col-span-2 space-y-3",
                            {
                                let pl_tracks = playlist_tracks_res.read().clone().unwrap_or_default();
                                if let Some(pl_item) = selected_playlist_item.clone() {
                                    let category = classify_local_playlist_category(
                                        &pl_item.playlist.kind,
                                        pl_item.playlist.comment.as_deref(),
                                        pl_item.playlist.is_smart,
                                    );
                                    let is_editable = !pl_item.playlist.is_smart && !category.is_soulbeet_mix();
                                    let pl_id = pl_item.playlist.id.clone();
                                    let matched_mix = overlaid_mixes.iter().find(|mix| {
                                        category.is_soulbeet_mix()
                                            && (mix.navidrome_playlist_id.as_deref() == Some(pl_id.as_str())
                                                || pl_item.playlist.slug.as_deref() == Some(mix.slug.as_str()))
                                    });
                                    let pl_name = matched_mix
                                        .map(ui::format_mix_title)
                                        .unwrap_or_else(|| pl_item.playlist.name.clone());
                                    let pl_comment = pl_item
                                        .playlist
                                        .comment
                                        .clone()
                                        .unwrap_or_default();
                                    let visible_comment = {
                                        let trimmed = pl_comment.trim();
                                        if trimmed.is_empty()
                                            || trimmed.to_ascii_lowercase().starts_with("soulbeet:")
                                        {
                                            None
                                        } else {
                                            Some(trimmed.to_string())
                                        }
                                    };
                                    let play_all = pl_tracks.clone();
                                    let shuffle_all = pl_tracks.clone();
                                    let pl_label_play = pl_name.clone();
                                    let pl_label_shuffle = pl_name.clone();
                                    let edit_id = pl_id.clone();
                                    let edit_name = pl_name.clone();
                                    let edit_comment = pl_comment.clone();
                                    let del_id = pl_id.clone();
                                    let del_name = pl_name.clone();
                                    let copy_name = pl_name.clone();
                                    let copy_comment = visible_comment.clone();
                                    let saved = pl_tracks.iter().filter(|t| t.is_offline_cached).count();
                                    let playable = if offline_only { saved } else { pl_tracks.len() };
                                    let song_ids: Vec<String> = pl_tracks
                                        .iter()
                                        .map(|t| t.id.clone())
                                        .filter(|id| !id.trim().is_empty())
                                        .collect();
                                    let refresh_slug = matched_mix.map(|mix| mix.slug.clone());
                                    let total_secs: u32 = pl_tracks
                                        .iter()
                                        .filter_map(|t| t.duration_secs)
                                        .sum();

                                    let mix_slug = resolve_playlist_mix_sleeve_slug(
                                        pl_item.playlist.slug.as_deref(),
                                        &pl_name,
                                        pl_item.playlist.comment.as_deref(),
                                    );
                                    let matched_preparing_mix = matched_mix.filter(|mix| mix.is_preparing());
                                    let src_slug_play = mix_slug.clone();
                                    let src_pid_play = pl_id.clone();
                                    let src_slug_shuffle = mix_slug.clone();
                                    let src_pid_shuffle = pl_id.clone();
                                    let src_slug_rows = mix_slug.clone();
                                    let src_pid_rows = pl_id.clone();
                                    let pl_cover_url = desktop_playlist_cover_url(&pl_item.playlist);

                                    rsx! {
                                        // Playlist Header Card
                                        div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-[24px]",
                                            div { class: "flex items-center gap-5",
                                                div { class: "w-20 h-20 sm:w-24 sm:h-24 rounded-[10px] overflow-hidden border border-beet-border-subtle shrink-0 flex items-center justify-center",
                                                    PlaylistArtwork {
                                                        mix_slug,
                                                        cover_art_url: pl_cover_url,
                                                        alt: pl_name.clone(),
                                                        svg_id_prefix: format!("desk-pl-hdr-{pl_id}"),
                                                        icon_size: 32,
                                                        is_active: true,
                                                    }
                                                }
                                                div { class: "flex-1 min-w-0 space-y-1",
                                                    div { class: "flex items-center gap-2 flex-wrap",
                                                        h3 { class: "text-[18px] font-bold text-beet-text-primary truncate",
                                                            "{pl_name}"
                                                        }
                                                        if let Some(tag) = category.badge_label_localized(t) {
                                                            span { class: "px-1.5 py-0.5 rounded bg-beet-surface-high border border-beet-border-subtle tabular-nums-mono text-[10px] font-semibold tracking-wider text-beet-text-tertiary",
                                                                "{tag}"
                                                            }
                                                        }
                                                    }
                                                    {
                                                        let track_count_label = t.library_track_count_upper(pl_tracks.len() as u64);
                                                        if pl_tracks.is_empty() {
                                                            if let Some(prep_mix) = matched_preparing_mix {
                                                                let prep_text = if prep_mix.is_actively_preparing() {
                                                                    ui::studio::i18n::format_mix_prep_status_localized(prep_mix, t)
                                                                        .unwrap_or_else(|| t.library_desktop_prep_upper().to_string())
                                                                } else if prep_mix.is_queued() {
                                                                    t.library_desktop_queued_prep_upper().to_string()
                                                                } else {
                                                                    t.library_desktop_awaiting_fill_upper().to_string()
                                                                };
                                                                let prep_cls = if prep_mix.is_actively_preparing() || prep_mix.is_queued() {
                                                                    "text-beet-accent-text"
                                                                } else {
                                                                    "text-beet-text-secondary"
                                                                };
                                                                rsx! {
                                                                    p { class: "tabular-nums-mono text-[11px] font-semibold uppercase tracking-wider {prep_cls}",
                                                                        "{prep_text}"
                                                                    }
                                                                }
                                                            } else {
                                                                rsx! {
                                                                    p { class: "tabular-nums-mono text-[11px] font-semibold uppercase tracking-wider text-beet-text-tertiary",
                                                                        "{track_count_label}"
                                                                    }
                                                                }
                                                            }
                                                        } else {
                                                            rsx! {
                                                                p { class: "tabular-nums-mono text-[11px] font-semibold uppercase tracking-wider text-beet-text-tertiary",
                                                                    if total_secs > 0 {
                                                                        "{track_count_label} · {format_duration(total_secs)}"
                                                                    } else {
                                                                        "{track_count_label}"
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    }
                                                    if let Some(ref desc) = visible_comment {
                                                        p { class: "text-[12px] text-beet-text-secondary",
                                                            "{desc}"
                                                        }
                                                    }
                                                    div { class: "pt-[12px]",
                                                        CollectionActions {
                                                            disabled: playable == 0,
                                                            on_play: move |()| {
                                                                studio.play_collection_from_source(
                                                                    player,
                                                                    play_all.clone(),
                                                                    0,
                                                                    &pl_label_play,
                                                                    src_slug_play.clone(),
                                                                    Some(src_pid_play.clone()),
                                                                );
                                                            },
                                                            on_shuffle: move |()| {
                                                                studio.shuffle_collection_from_source(
                                                                    player,
                                                                    shuffle_all.clone(),
                                                                    &pl_label_shuffle,
                                                                    src_slug_shuffle.clone(),
                                                                    Some(src_pid_shuffle.clone()),
                                                                );
                                                            },
                                                            extra: rsx! {
                                                                OfflineButton {
                                                                    target: PinTarget::Playlist(pl_id.clone()),
                                                                    name: pl_name.clone(),
                                                                    kept: pl_item.is_pinned,
                                                                    saved,
                                                                    total: pl_tracks.len(),
                                                                }
                                                            },
                                                            menu_label: if category.is_soulbeet_mix() {
                                                                t.mix_detail_actions_menu_aria().to_string()
                                                            } else {
                                                                t.library_playlist_actions().to_string()
                                                            },
                                                            busy: refresh_slug.is_some() && *studio.collections.refreshing_mix.read() == refresh_slug,
                                                            title: pl_name.clone(),
                                                            if category.is_soulbeet_mix() {
                                                                if let Some(slug) = refresh_slug.clone() {
                                                                    StudioMenuItem {
                                                                        icon: rsx! { IconRefreshCw { size: 16 } },
                                                                        label: t.mix_detail_refresh_mix(),
                                                                        disabled: !has_server || offline_only,
                                                                        on_pick: move |()| studio.refresh_mix(slug.clone()),
                                                                    }
                                                                }
                                                                StudioMenuItem {
                                                                    icon: rsx! { IconListPlus { size: 16 } },
                                                                    label: t.mix_detail_save_as_playlist(),
                                                                    disabled: !can_edit_playlists || song_ids.is_empty(),
                                                                    on_pick: move |()| {
                                                                        playlist_form.set(Some(PlaylistFormMode::Create {
                                                                            initial_name: copy_name.clone(),
                                                                            song_ids: song_ids.clone(),
                                                                        }));
                                                                    },
                                                                }
                                                            } else {
                                                                if is_editable {
                                                                    StudioMenuItem {
                                                                        icon: rsx! { IconPencil { size: 16 } },
                                                                        label: t.library_rename_edit(),
                                                                        disabled: !can_edit_playlists,
                                                                        on_pick: move |()| {
                                                                            playlist_form.set(Some(PlaylistFormMode::Edit {
                                                                                playlist_id: edit_id.clone(),
                                                                                initial_name: edit_name.clone(),
                                                                                initial_comment: edit_comment.clone(),
                                                                            }));
                                                                        },
                                                                    }
                                                                }
                                                                StudioMenuItem {
                                                                    icon: rsx! { IconCopy { size: 16 } },
                                                                    label: t.library_duplicate(),
                                                                    disabled: !can_edit_playlists,
                                                                    on_pick: move |()| {
                                                                        studio.create_playlist(
                                                                            t.library_copy_suffix(&copy_name),
                                                                            copy_comment.clone(),
                                                                            Some(false),
                                                                            Some(song_ids.clone()),
                                                                            true,
                                                                            None,
                                                                            None,
                                                                        );
                                                                    },
                                                                }
                                                                if is_editable {
                                                                    StudioMenuDivider {}
                                                                    StudioMenuItem {
                                                                        icon: rsx! { IconTrash2 { size: 16 } },
                                                                        label: t.library_delete_playlist(),
                                                                        tone: MenuTone::Danger,
                                                                        disabled: !can_edit_playlists,
                                                                        on_pick: move |()| delete_confirm.set(Some((del_id.clone(), del_name.clone()))),
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }

                                        if pl_tracks.is_empty() {
                                            if let Some(prep_mix) = matched_preparing_mix {
                                                if prep_mix.is_actively_preparing() {
                                                    {
                                                        let phase_detail = match prep_mix.preparation_phase {
                                                            Some(ProfilePhase::PullingCandidates) => {
                                                                t.library_desktop_prep_scanning().to_string()
                                                            }
                                                            Some(ProfilePhase::GeneratingRecommendations) => {
                                                                t.library_desktop_prep_curating().to_string()
                                                            }
                                                            Some(ProfilePhase::SearchingSoulseek) => {
                                                                t.library_desktop_prep_searching().to_string()
                                                            }
                                                            Some(ProfilePhase::Downloading) => {
                                                                match (prep_mix.preparation_current, prep_mix.preparation_total) {
                                                                    (Some(cur), Some(tot)) if tot > 0 => {
                                                                        t.library_desktop_prep_downloading_of(cur, tot)
                                                                    }
                                                                    _ => t.library_desktop_prep_downloading().to_string(),
                                                                }
                                                            }
                                                            Some(ProfilePhase::Importing) => {
                                                                match (prep_mix.preparation_current, prep_mix.preparation_total) {
                                                                    (Some(cur), Some(tot)) if tot > 0 => {
                                                                        t.library_desktop_prep_importing_of(cur, tot)
                                                                    }
                                                                    _ => t.library_desktop_prep_importing().to_string(),
                                                                }
                                                            }
                                                            _ => t.library_desktop_prep_tracks().to_string(),
                                                        };
                                                        let determinate_pct = match (
                                                            prep_mix.preparation_current,
                                                            prep_mix.preparation_total,
                                                        ) {
                                                            (Some(cur), Some(tot)) if tot > 0 => Some(
                                                                ((cur as f64 / tot as f64) * 100.0)
                                                                    .round()
                                                                    .clamp(4.0, 100.0)
                                                                    as u32,
                                                            ),
                                                            _ => None,
                                                        };
                                                        rsx! {
                                                            div { class: "rounded-[12px] bg-beet-surface border border-beet-accent/30 p-6 space-y-4",
                                                                div { class: "flex items-center justify-between gap-3 flex-wrap",
                                                                    div { class: "flex items-center gap-2.5 min-w-0",
                                                                        span { class: "w-2 h-2 rounded-full bg-beet-accent animate-pulse motion-reduce:animate-none shrink-0" }
                                                                        h4 { class: "text-[15px] font-semibold text-beet-text-primary",
                                                                            "{t.library_desktop_prep_mix_title()}"
                                                                        }
                                                                    }
                                                                    span { class: "tabular-nums-mono text-[11px] font-semibold uppercase tracking-wider text-beet-accent-text",
                                                                        if let Some(pct) = determinate_pct {
                                                                            "{phase_detail} · {pct}%"
                                                                        } else {
                                                                            "{phase_detail}"
                                                                        }
                                                                    }
                                                                }
                                                                div { class: "h-1.5 w-full rounded-full bg-beet-surface-high overflow-hidden",
                                                                    if let Some(pct) = determinate_pct {
                                                                        div {
                                                                            class: "h-full rounded-full bg-beet-accent-text transition-[width] duration-300",
                                                                            style: "width: {pct}%;",
                                                                        }
                                                                    } else {
                                                                        div {
                                                                            class: "h-full w-2/5 rounded-full bg-beet-accent-text animate-pulse motion-reduce:animate-none",
                                                                        }
                                                                    }
                                                                }
                                                                p { class: "text-[13px] text-beet-text-secondary",
                                                                    "{t.library_desktop_prep_mix_hint()}"
                                                                }
                                                            }
                                                        }
                                                    }
                                                } else if prep_mix.is_queued() {
                                                    div { class: "rounded-[12px] bg-beet-surface border border-beet-accent/30 p-6 space-y-2.5",
                                                        div { class: "flex items-center justify-between gap-3 flex-wrap",
                                                            div { class: "flex items-center gap-2.5 min-w-0",
                                                                span { class: "w-2 h-2 rounded-full bg-beet-accent shrink-0" }
                                                                h4 { class: "text-[15px] font-semibold text-beet-text-primary",
                                                                    "{t.library_desktop_queued_prep_title()}"
                                                                }
                                                            }
                                                            span { class: "tabular-nums-mono text-[11px] font-semibold uppercase tracking-wider text-beet-accent-text",
                                                                "{t.nav_prep_queued()}"
                                                            }
                                                        }
                                                        p { class: "text-[13px] text-beet-text-secondary",
                                                            "{t.library_desktop_queued_prep_hint()}"
                                                        }
                                                    }
                                                } else {
                                                    div { class: "rounded-[12px] bg-beet-surface border border-beet-border-default p-6 space-y-2.5",
                                                        div { class: "flex items-center justify-between gap-3 flex-wrap",
                                                            div { class: "flex items-center gap-2.5 min-w-0",
                                                                span { class: "w-2 h-2 rounded-full bg-beet-text-tertiary shrink-0" }
                                                                h4 { class: "text-[15px] font-semibold text-beet-text-primary",
                                                                    "{t.library_desktop_awaiting_title()}"
                                                                }
                                                            }
                                                            span { class: "tabular-nums-mono text-[11px] font-semibold uppercase tracking-wider text-beet-text-secondary",
                                                                "{t.nav_prep_pending()}"
                                                            }
                                                        }
                                                        p { class: "text-[13px] text-beet-text-secondary",
                                                            "{t.library_desktop_awaiting_hint()}"
                                                        }
                                                    }
                                                }
                                            } else {
                                                div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-8 text-center text-[13px] text-beet-text-tertiary",
                                                    "{t.library_desktop_empty_pl()}"
                                                }
                                            }
                                        } else {
                                            div { class: "space-y-1", role: "list",
                                                for (idx, track) in pl_tracks.iter().enumerate() {
                                                    {
                                                        let queue = pl_tracks.clone();
                                                        let src_slug_row = src_slug_rows.clone();
                                                        let src_pid_row = src_pid_rows.clone();
                                                        let t_star = track.clone();
                                                        let t_rate = track.clone();
                                                        let t_keep = track.clone();
                                                        let t_drop = track.clone();
                                                        let t_share = track.clone();
                                                        let t_inspect = track.clone();
                                                        let t_add_pl = track.clone();
                                                        let can_add_playlist = !track.is_discovery;
                                                        let remove_pid = pl_id.clone();
                                                        let remove_tid = track.id.clone();
                                                        let remove_title = track.title.clone();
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
                                                                key: "plt-{idx}-{track.id}",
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
                                                                        on_play: move |_| {
                                                                            player.play_queue(queue.clone(), idx);
                                                                            player.set_playback_source(
                                                                                src_slug_row.clone(),
                                                                                Some(src_pid_row.clone()),
                                                                            );
                                                                        },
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
                                                                        title: t.track_row_add_to_playlist(),
                                                                        aria_label: t.library_desktop_add_track_pl_aria(&track.title),
                                                                        class: "w-7 h-7 rounded-md inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-leaf-text hover:bg-beet-surface-high shrink-0 cursor-pointer transition-colors",
                                                                        onclick: move |_| studio.open_add_to_playlist(t_add_pl.clone()),
                                                                        IconListPlus { size: 14 }
                                                                    }
                                                                }
                                                                if is_editable {
                                                                    button {
                                                                        r#type: "button",
                                                                        disabled: !can_edit_playlists,
                                                                        title: t.track_row_remove_from_playlist(),
                                                                        aria_label: t.library_desktop_remove_track_pl_aria(&track.title),
                                                                        class: "w-7 h-7 rounded-md inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-crimson-text hover:bg-beet-crimson-surface disabled:opacity-40 disabled:cursor-not-allowed disabled:pointer-events-none shrink-0 cursor-pointer transition-colors",
                                                                        onclick: move |_| {
                                                                            studio.remove_track_from_playlist(
                                                                                remove_pid.clone(),
                                                                                remove_tid.clone(),
                                                                                remove_title.clone(),
                                                                            );
                                                                        },
                                                                        IconX { size: 13 }
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                } else {
                                    rsx! {
                                        div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-8 text-center text-[13px] text-beet-text-tertiary",
                                            "{t.library_desktop_select_pl_hint()}"
                                        }
                                    }
                                }
                            }
                        }
                    }
                    }
                }
                LibraryTab::Albums => rsx! {
                    if let Some(album_id) = selected_album.clone() {
                        div { class: "space-y-5",
                            button {
                                r#type: "button",
                                class: "inline-flex items-center gap-1.5 h-8 px-3 rounded-full bg-beet-surface border border-beet-border-subtle hover:border-beet-border-default text-beet-text-secondary hover:text-beet-text-primary text-[12px] font-medium cursor-pointer transition-colors",
                                onclick: move |_| studio.selected_album_id.set(None),
                                IconChevronLeft { size: 14 }
                                span { "{t.library_desktop_back_albums()}" }
                            }
                            LocalAlbumDetail {
                                album_id,
                                on_open_artist: move |(artist_id, _): (String, String)| {
                                    studio.open_artist_detail(artist_id);
                                },
                                on_gone: move |()| studio.selected_album_id.set(None),
                            }
                        }
                    } else {
                        {
                            let (read, albums) = listed(albums_res.read().as_ref(), offline_only, (studio.local_files_failed)());
                            rsx! {
                                if albums.is_empty() {
                                    NothingListed {
                                        read,
                                        failure: t.library_load_albums_failed(),
                                        trying: *albums_res.state().read() == UseResourceState::Pending,
                                        on_retry: move |()| albums_res.restart(),
                                        p {
                                            if offline_only {
                                                "{t.library_desktop_no_offline_tracks()}"
                                            } else {
                                                "{t.library_desktop_no_tracks_mirrored()}"
                                            }
                                        }
                                        WaysToStart { on_import_playlist: move |()| importing.set(true) }
                                    }
                                }
                                div { class: "grid grid-cols-2 sm:grid-cols-3 md:grid-cols-4 xl:grid-cols-5 gap-3",
                                    for (album, is_pinned) in albums.iter() {
                                        {
                                            let aid_open = album.id.clone();
                                            let aid_play = album.id.clone();
                                            let aid_pin = album.id.clone();
                                            let aname = album.name.clone();
                                            let aname_play = album.name.clone();
                                            let pinned = *is_pinned;
                                            rsx! {
                                                LocalAlbumCard {
                                                    key: "la-{album.id}",
                                                    album: album.clone(),
                                                    on_open: move |_| studio.selected_album_id.set(Some(aid_open.clone())),
                                                    on_play: move |_| {
                                                        play_local_album(
                                                            studio,
                                                            player,
                                                            aid_play.clone(),
                                                            aname_play.clone(),
                                                        );
                                                    },
                                                    action: Some(rsx! {
                                                        button {
                                                            r#type: "button",
                                                            title: if pinned { t.library_desktop_unpin_album() } else { t.library_desktop_pin_album() },
                                                            class: if pinned {
                                                                "w-7 h-7 rounded-md inline-flex items-center justify-center bg-beet-leaf-surface text-beet-leaf-text cursor-pointer shrink-0"
                                                            } else {
                                                                "w-7 h-7 rounded-md inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-leaf-text hover:bg-beet-surface-high cursor-pointer shrink-0"
                                                            },
                                                            onclick: move |evt| {
                                                                evt.stop_propagation();
                                                                if pinned {
                                                                    studio.unpin_target_offline(PinTarget::Album(aid_pin.clone()), aname.clone());
                                                                } else {
                                                                    studio.pin_target_offline(PinTarget::Album(aid_pin.clone()), aname.clone());
                                                                }
                                                            },
                                                            if pinned {
                                                                IconCloudCheck { size: 13 }
                                                            } else {
                                                                IconDownload { size: 13 }
                                                            }
                                                        }
                                                    }),
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                },
                LibraryTab::Artists => rsx! {
                    if selected_artist.is_some() {
                        {
                            let detail = artist_detail_res.read().clone().flatten();
                            if let Some((artist, artist_albums, artist_tracks)) = detail {
                                let art = desktop_cover_art_url(artist.cover_art_id.as_deref());
                                let play_tracks = artist_tracks.clone();
                                let shuffle_tracks = artist_tracks.clone();
                                let play_name = artist.name.clone();
                                let shuffle_name = artist.name.clone();
                                rsx! {
                                    div { class: "space-y-5",
                                        button {
                                            r#type: "button",
                                            class: "inline-flex items-center gap-1.5 h-8 px-3 rounded-full bg-beet-surface border border-beet-border-subtle hover:border-beet-border-default text-beet-text-secondary hover:text-beet-text-primary text-[12px] font-medium cursor-pointer transition-colors",
                                            onclick: move |_| studio.selected_artist_id.set(None),
                                            IconChevronLeft { size: 14 }
                                            span { "{t.library_desktop_back_artists()}" }
                                        }

                                        div { class: "rounded-[14px] bg-beet-surface border border-beet-border-subtle p-5 flex flex-col sm:flex-row items-start sm:items-center gap-5",
                                            div { class: "w-24 h-24 rounded-full overflow-hidden bg-beet-surface-high border border-beet-border-subtle shrink-0 flex items-center justify-center",
                                                CoverImage {
                                                    src: art,
                                                    alt: artist.name.clone(),
                                                    kind: ArtFallbackKind::Artist,
                                                    icon_size: 30,
                                                    rounded_full: true,
                                                }
                                            }
                                            div { class: "flex-1 min-w-0 space-y-2.5",
                                                div {
                                                    p { class: "tabular-nums-mono text-[10px] font-semibold uppercase tracking-wider text-beet-text-tertiary",
                                                        "{t.library_artist_upper()}"
                                                    }
                                                    h3 { class: "text-[22px] font-bold tracking-[-0.02em] text-beet-text-primary truncate",
                                                        "{artist.name}"
                                                    }
                                                    p { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary",
                                                        "{t.library_album_count_upper(artist_albums.len() as u64)} · {t.library_track_count_upper(artist_tracks.len() as u64)}"
                                                    }
                                                }
                                                div { class: "flex flex-wrap items-center gap-2",
                                                    button {
                                                        r#type: "button",
                                                        disabled: artist_tracks.is_empty(),
                                                        class: "inline-flex items-center gap-1.5 h-9 px-4 rounded-full bg-beet-leaf-solid text-beet-leaf-ink text-[13px] font-semibold hover:brightness-105 disabled:opacity-40 disabled:cursor-not-allowed disabled:pointer-events-none cursor-pointer",
                                                        onclick: move |_| studio.play_collection(player, play_tracks.clone(), 0, &play_name),
                                                        IconPlay { size: 13, filled: true }
                                                        span { "{t.share_play_all()}" }
                                                    }
                                                    button {
                                                        r#type: "button",
                                                        disabled: artist_tracks.is_empty(),
                                                        class: "inline-flex items-center gap-1.5 h-9 px-3.5 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:border-beet-leaf-solid/40 disabled:opacity-40 disabled:cursor-not-allowed disabled:pointer-events-none text-[12px] font-medium cursor-pointer",
                                                        onclick: move |_| studio.shuffle_collection(player, shuffle_tracks.clone(), &shuffle_name),
                                                        IconShuffle { size: 13 }
                                                        span { "{t.player_shuffle()}" }
                                                    }
                                                }
                                            }
                                        }

                                        if !artist_albums.is_empty() {
                                            section { class: "space-y-3",
                                                h4 { class: "text-[16px] font-semibold text-beet-text-primary",
                                                    "{t.library_desktop_albums_n(artist_albums.len())}"
                                                }
                                                div { class: "grid grid-cols-2 sm:grid-cols-3 md:grid-cols-4 xl:grid-cols-5 gap-3",
                                                    for (album, _) in artist_albums.iter() {
                                                        {
                                                            let aid_open = album.id.clone();
                                                            let aid_play = album.id.clone();
                                                            let aname_play = album.name.clone();
                                                            rsx! {
                                                                LocalAlbumCard {
                                                                    key: "art-alb-{album.id}",
                                                                    album: album.clone(),
                                                                    on_open: move |_| studio.open_album_detail(aid_open.clone()),
                                                                    on_play: move |_| {
                                                                        play_local_album(
                                                                            studio,
                                                                            player,
                                                                            aid_play.clone(),
                                                                            aname_play.clone(),
                                                                        );
                                                                    },
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }

                                        if !artist_tracks.is_empty() {
                                            section { class: "space-y-2",
                                                h4 { class: "text-[16px] font-semibold text-beet-text-primary",
                                                    "{t.library_desktop_tracks_n(artist_tracks.len())}"
                                                }
                                                div { class: "space-y-1", role: "list",
                                                    for (idx, track) in artist_tracks.iter().enumerate() {
                                                        {
                                                            let queue = artist_tracks.clone();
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
                                                                    key: "art-tr-{idx}-{track.id}",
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
                                                                            on_play: move |_| player.play_queue(queue.clone(), idx),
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
                                                                        title: t.track_row_add_to_playlist(),
                                                                        aria_label: t.library_desktop_add_track_pl_aria(&track.title),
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
                            } else {
                                rsx! {
                                    div { class: "space-y-4",
                                        button {
                                            r#type: "button",
                                            class: "inline-flex items-center gap-1.5 h-8 px-3 rounded-full bg-beet-surface border border-beet-border-subtle hover:border-beet-border-default text-beet-text-secondary hover:text-beet-text-primary text-[12px] font-medium cursor-pointer",
                                            onclick: move |_| studio.selected_artist_id.set(None),
                                            IconChevronLeft { size: 14 }
                                            span { "{t.library_desktop_back_artists()}" }
                                        }
                                        div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-8 text-center text-[13px] text-beet-text-tertiary",
                                            "{t.library_desktop_art_not_found()}"
                                        }
                                    }
                                }
                            }
                        }
                    } else {
                        {
                            let (read, artists) = listed(artists_res.read().as_ref(), offline_only, (studio.local_files_failed)());
                            if artists.is_empty() {
                                rsx! {
                                    NothingListed {
                                        read,
                                        failure: t.library_load_artists_failed(),
                                        trying: *artists_res.state().read() == UseResourceState::Pending,
                                        on_retry: move |()| artists_res.restart(),
                                        p { "{t.library_desktop_no_artists()}" }
                                        WaysToStart { on_import_playlist: move |()| importing.set(true) }
                                    }
                                }
                            } else {
                                rsx! {
                                    div { class: "grid grid-cols-2 sm:grid-cols-3 md:grid-cols-4 xl:grid-cols-5 gap-3",
                                        for artist in artists.iter() {
                                            {
                                                let arid = artist.id.clone();
                                                let art = desktop_cover_art_url(artist.cover_art_id.as_deref());
                                                let album_count_label = t.library_album_count_upper(artist.album_count.max(0) as u64);
                                                rsx! {
                                                    button {
                                                        key: "lar-{artist.id}",
                                                        r#type: "button",
                                                        class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle hover:border-beet-border-default p-3 flex flex-col items-center text-center gap-2.5 cursor-pointer transition-colors",
                                                        onclick: move |_| studio.selected_artist_id.set(Some(arid.clone())),
                                                        div { class: "w-20 h-20 rounded-full overflow-hidden bg-beet-surface-high border border-beet-border-subtle flex items-center justify-center",
                                                            CoverImage {
                                                                src: art,
                                                                alt: artist.name.clone(),
                                                                kind: ArtFallbackKind::Artist,
                                                                icon_size: 24,
                                                                rounded_full: true,
                                                            }
                                                        }
                                                        div { class: "w-full min-w-0",
                                                            p { class: "text-[13px] font-semibold text-beet-text-primary truncate", "{artist.name}" }
                                                            p { class: "tabular-nums-mono text-[10px] text-beet-text-tertiary mt-0.5",
                                                                "{album_count_label}"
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
                },
                LibraryTab::Tracks => rsx! {
                    LibrarySongsPanel { list: tracks, on_import_playlist: move |()| importing.set(true) }
                },
                LibraryTab::Starred => {
                    let starred_opt = starred_res.read().clone().flatten();
                    match starred_opt {
                        None => rsx! {
                            div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-8 text-center text-[13px] text-beet-text-tertiary",
                                "{t.modal_loading()}"
                            }
                        },
                        Some(starred) if starred.is_empty() => rsx! {
                            div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-8 text-center text-[13px] text-beet-text-secondary",
                                "{t.library_no_starred_yet()}"
                            }
                        },
                        Some(starred) => {
                            let starred_play = starred.clone();
                            let starred_shuffle = starred.clone();
                            rsx! {
                                div { class: "space-y-3",
                                    div { class: "flex flex-wrap items-center justify-between gap-2",
                                        p { class: "tabular-nums-mono text-[12px] text-beet-text-tertiary",
                                            "{t.library_starred_track_count(starred.len() as u64)}"
                                        }
                                        div { class: "flex items-center gap-2",
                                            button {
                                                r#type: "button",
                                                class: "inline-flex items-center gap-1.5 h-8 px-3.5 rounded-full bg-beet-leaf-solid text-beet-leaf-ink text-[12px] font-semibold hover:brightness-105 cursor-pointer",
                                                onclick: move |_| {
                                                    studio.play_starred(
                                                        player,
                                                        starred_play.to_vec(),
                                                        StarredPlay::All,
                                                        t,
                                                    );
                                                },
                                                IconPlay { size: 12, filled: true }
                                                span { "{t.share_play_all()}" }
                                            }
                                            button {
                                                r#type: "button",
                                                class: "inline-flex items-center gap-1.5 h-8 px-3 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:border-beet-leaf-solid/40 text-[12px] font-medium cursor-pointer",
                                                onclick: move |_| {
                                                    studio.play_starred(
                                                        player,
                                                        starred_shuffle.to_vec(),
                                                        StarredPlay::Shuffle,
                                                        t,
                                                    );
                                                },
                                                IconShuffle { size: 12 }
                                                span { "{t.player_shuffle()}" }
                                            }
                                        }
                                    }
                                    div { class: "space-y-1", role: "list", aria_label: t.library_starred_tracks_aria(),
                                        for (idx, track) in starred.iter().take(starred_limit()).enumerate() {
                                            {
                                                let all = starred.clone();
                                                let t_star = track.clone();
                                                let t_rate = track.clone();
                                                let t_keep = track.clone();
                                                let t_drop = track.clone();
                                                let t_share = track.clone();
                                                let t_inspect = track.clone();
                                                let t_pl = track.clone();
                                                let t_pl_menu = track.clone();
                                                let t_next = track.clone();
                                                let t_queue = track.clone();
                                                let can_enqueue = !offline_only || track.is_offline_cached;
                                                let on_play_next = can_enqueue.then(|| {
                                                    EventHandler::new(move |()| {
                                                        player.enqueue_next(t_next.clone());
                                                    })
                                                });
                                                let on_add_to_queue = can_enqueue.then(|| {
                                                    EventHandler::new(move |()| {
                                                        player.enqueue_last(t_queue.clone());
                                                    })
                                                });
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
                                                                on_play: move |_| {
                                                                    studio.play_collection(
                                                                        player,
                                                                        all.to_vec(),
                                                                        idx,
                                                                        t.library_tab_starred(),
                                                                    );
                                                                },
                                                                on_play_next,
                                                                on_add_to_queue,
                                                                on_add_to_playlist: move |_| {
                                                                    studio.open_add_to_playlist(t_pl_menu.clone());
                                                                },
                                                                on_artist_click: move |name: String| studio.open_artist_by_name(name),
                                                                on_album_click: move |name: String| studio.open_album_by_name(name),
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
                                                            title: t.track_row_add_to_playlist(),
                                                            aria_label: t.library_desktop_add_track_pl_aria(&track.title),
                                                            class: "w-7 h-7 rounded-md inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-leaf-text hover:bg-beet-surface-high shrink-0 cursor-pointer transition-colors",
                                                            onclick: move |_| studio.open_add_to_playlist(t_pl.clone()),
                                                            IconListPlus { size: 14 }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                        ui::TrackPageEnd { limit: starred_limit, total: starred.len(), page_size: TRACKS_PAGE_SIZE }
                                    }
                                }
                            }
                        }
                    }
                },
            }

            // Create / Edit Playlist Modal
            if let Some(mode) = playlist_form() {
                PlaylistEditorModal {
                    mode,
                    busy: playlist_mutating,
                    on_close: move |_| playlist_form.set(None),
                    on_save: move |(mode_out, name, comment, public): (PlaylistFormMode, String, String, Option<bool>)| {
                        let comment_opt = if comment.trim().is_empty() {
                            None
                        } else {
                            Some(comment.trim().to_string())
                        };
                        let close_editor = EventHandler::new(move |_| playlist_form.set(None));
                        match mode_out {
                            PlaylistFormMode::Create { song_ids, .. } => {
                                studio.create_playlist(
                                    name,
                                    comment_opt,
                                    public,
                                    (!song_ids.is_empty()).then_some(song_ids),
                                    true,
                                    Some(close_editor),
                                    None,
                                );
                            }
                            PlaylistFormMode::Edit { playlist_id, .. } => {
                                studio.update_playlist(
                                    playlist_id,
                                    Some(name),
                                    Some(comment.trim().to_string()),
                                    public,
                                    Some(close_editor),
                                );
                            }
                        }
                    },
                }
            }

            if importing() {
                PlaylistImportModal {
                    service: import_service.clone(),
                    on_close: move |()| importing.set(false),
                    on_view_activity: move |()| {
                        importing.set(false);
                        studio.active_section.set(StudioNavSection::Activity);
                    },
                }
            }

            // Delete Playlist Confirmation Modal
            if let Some((del_id, del_name)) = delete_confirm() {
                ConfirmModal {
                    message: t.library_desktop_confirm_delete_pl(&del_name),
                    confirm_label: if playlist_mutating {
                        t.modal_deleting().to_string()
                    } else {
                        t.library_delete_playlist().to_string()
                    },
                    danger: true,
                    on_confirm: move |_| {
                        let close_confirm = EventHandler::new(move |_| delete_confirm.set(None));
                        studio.delete_playlist(del_id.clone(), del_name.clone(), Some(close_confirm));
                    },
                    on_cancel: move |_| delete_confirm.set(None),
                }
            }
        }
    }
}

#[component]
fn PlaylistEditorModal(
    mode: PlaylistFormMode,
    busy: bool,
    on_close: EventHandler<()>,
    on_save: EventHandler<(PlaylistFormMode, String, String, Option<bool>)>,
) -> Element {
    let t = use_i18n();
    let (heading, submit_label, init_name, init_comment, is_create_mode) = match &mode {
        PlaylistFormMode::Create { initial_name, .. } => (
            t.playlists_new_title(),
            t.playlists_create_playlist(),
            initial_name.clone(),
            String::new(),
            true,
        ),
        PlaylistFormMode::Edit {
            initial_name,
            initial_comment,
            ..
        } => (
            t.playlists_edit_title(),
            t.playlists_save_changes(),
            initial_name.clone(),
            initial_comment.clone(),
            false,
        ),
    };

    let mut name = use_signal(move || init_name);
    let mut comment = use_signal(move || init_comment);
    let mut is_public = use_signal(|| false);
    let mut edit_public_choice = use_signal(|| None::<bool>);

    let mode_for_submit = mode.clone();
    let can_submit = !busy && !name().trim().is_empty();

    rsx! {
        Modal {
            on_close: move |_| on_close.call(()),
            header: rsx! {
                h2 { class: "text-base font-semibold text-beet-text-primary", "{heading}" }
            },
            footer: rsx! {
                div { class: "flex justify-end gap-2.5",
                    button {
                        r#type: "button",
                        class: "px-4 py-2 text-sm font-medium rounded-[10px] bg-beet-surface border border-beet-border-default text-beet-text-secondary hover:bg-beet-surface-high hover:text-beet-text-primary transition-colors cursor-pointer",
                        onclick: move |_| on_close.call(()),
                        "{t.modal_cancel()}"
                    }
                    button {
                        r#type: "button",
                        disabled: !can_submit,
                        class: "px-4 py-2 text-sm font-semibold rounded-[10px] bg-beet-leaf-solid text-beet-leaf-ink hover:brightness-105 disabled:opacity-40 disabled:cursor-not-allowed disabled:pointer-events-none transition-[filter] cursor-pointer",
                        onclick: move |_| {
                            let trimmed = name().trim().to_string();
                            if !trimmed.is_empty() {
                                let public_val = if is_create_mode {
                                    Some(is_public())
                                } else {
                                    edit_public_choice()
                                };
                                on_save.call((
                                    mode_for_submit.clone(),
                                    trimmed,
                                    comment(),
                                    public_val,
                                ));
                            }
                        },
                        if busy { "{t.modal_saving()}" } else { "{submit_label}" }
                    }
                }
            },
            div { class: "space-y-4",
                label { class: "block space-y-1.5",
                    span { class: "text-[12px] text-beet-text-secondary", "{t.playlists_name_label()}" }
                    input {
                        r#type: "text",
                        value: "{name}",
                        placeholder: t.library_desktop_pl_placeholder(),
                        disabled: busy,
                        class: "w-full h-10 px-3 rounded-[8px] bg-beet-surface border border-beet-border-default text-[14px] text-beet-text-primary placeholder:text-beet-text-disabled focus:border-beet-leaf-solid outline-none disabled:opacity-50",
                        oninput: move |evt| name.set(evt.value()),
                    }
                }
                label { class: "block space-y-1.5",
                    span { class: "text-[12px] text-beet-text-secondary", "{t.playlists_field_desc_optional()}" }
                    textarea {
                        rows: "3",
                        value: "{comment}",
                        placeholder: t.library_desktop_desc_placeholder(),
                        disabled: busy,
                        class: "w-full px-3 py-2 rounded-[8px] bg-beet-surface border border-beet-border-default text-[13px] text-beet-text-primary placeholder:text-beet-text-disabled focus:border-beet-leaf-solid outline-none resize-none disabled:opacity-50",
                        oninput: move |evt| comment.set(evt.value()),
                    }
                }
                if is_create_mode {
                    label { class: "inline-flex items-center gap-2.5 text-[13px] text-beet-text-secondary cursor-pointer",
                        input {
                            r#type: "checkbox",
                            checked: is_public(),
                            disabled: busy,
                            class: "accent-beet-leaf-solid cursor-pointer",
                            onchange: move |evt| is_public.set(evt.checked()),
                        }
                        span { "{t.playlists_public_desktop_label()}" }
                    }
                } else {
                    div { class: "space-y-1.5",
                        span { class: "block text-[12px] text-beet-text-secondary", "{t.playlists_visibility()}" }
                        div {
                            role: "group",
                            aria_label: t.playlists_visibility_aria(),
                            class: "inline-flex items-center gap-1 p-1 rounded-[10px] bg-beet-surface-low border border-beet-border-subtle",
                            for (choice, choice_key, label) in [
                                (None, "keep", t.playlists_vis_keep()),
                                (Some(false), "private", t.playlists_vis_private()),
                                (Some(true), "public", t.playlists_vis_public()),
                            ] {
                                {
                                    let active = edit_public_choice() == choice;
                                    let cls = if active {
                                        "bg-beet-surface-high border-beet-border-default text-beet-text-primary font-semibold"
                                    } else {
                                        "border-transparent text-beet-text-secondary hover:text-beet-text-primary font-medium"
                                    };
                                    rsx! {
                                        button {
                                            key: "{choice_key}",
                                            r#type: "button",
                                            disabled: busy,
                                            aria_pressed: if active { "true" } else { "false" },
                                            class: "h-7 px-3 rounded-[7px] border text-[12px] transition-colors cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed disabled:pointer-events-none {cls}",
                                            onclick: move |_| edit_public_choice.set(choice),
                                            "{label}"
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

#[component]
fn DesktopPlaylistRow(
    item: DesktopPlaylist,
    category: PlaylistCategory,
    is_selected: bool,
    #[props(default)] is_playing_playlist: bool,
    #[props(default)] preparing_label: Option<String>,
    #[props(default)] preparing_active: bool,
    #[props(default)] preparing_queued: bool,
    on_select: EventHandler<String>,
    on_toggle_pin: EventHandler<(String, String, bool)>,
) -> Element {
    let t = use_i18n();
    let pid_select = item.playlist.id.clone();
    let pid_pin = item.playlist.id.clone();
    let pname = item.playlist.name.clone();
    let is_pinned = item.is_pinned;
    let clean_prep = preparing_label
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let is_empty_preparing = clean_prep.is_some() && item.playlist.song_count <= 0;
    let (prep_border_cls, prep_dot_cls, prep_text_cls, prep_pill_cls) = if preparing_active {
        (
            "border-beet-accent/40 hover:border-beet-accent/55",
            "bg-beet-accent animate-pulse motion-reduce:animate-none",
            "text-beet-accent-text",
            "bg-beet-accent-surface border-beet-accent/40 text-beet-accent-text",
        )
    } else if preparing_queued {
        (
            "border-beet-accent/30 hover:border-beet-accent/45",
            "bg-beet-accent",
            "text-beet-accent-text",
            "bg-beet-accent-surface border-beet-accent/30 text-beet-accent-text",
        )
    } else {
        (
            "border-beet-border-default hover:border-beet-border-strong",
            "bg-beet-text-tertiary",
            "text-beet-text-secondary",
            "bg-beet-surface-high border-beet-border-default text-beet-text-secondary",
        )
    };

    let tag_cls = match category {
        PlaylistCategory::Seasonal | PlaylistCategory::Discovery => {
            "bg-beet-accent-surface border-beet-accent/30 text-beet-accent-text"
        }
        PlaylistCategory::MomentMix => {
            "bg-beet-leaf-surface border-beet-leaf-solid/30 text-beet-leaf-text"
        }
        PlaylistCategory::Smart | PlaylistCategory::User => {
            "bg-beet-surface-high border-beet-border-subtle text-beet-text-tertiary"
        }
    };

    rsx! {
        div {
            class: if is_selected {
                "flex items-center justify-between gap-2 p-2.5 rounded-[10px] bg-beet-surface-high border border-beet-leaf-solid/40".to_string()
            } else if is_empty_preparing {
                format!("flex items-center justify-between gap-2 p-2.5 rounded-[10px] bg-beet-surface border {prep_border_cls} opacity-80 hover:opacity-100 transition-[border-color,opacity]")
            } else {
                "flex items-center justify-between gap-2 p-2.5 rounded-[10px] bg-beet-surface border border-beet-border-subtle hover:border-beet-border-default".to_string()
            },
            button {
                r#type: "button",
                class: "flex items-center gap-2.5 flex-1 min-w-0 text-left cursor-pointer",
                onclick: move |_| on_select.call(pid_select.clone()),
                div { class: "w-10 h-10 rounded-[8px] overflow-hidden border border-beet-border-subtle shrink-0 flex items-center justify-center",
                    PlaylistArtwork {
                        mix_slug: resolve_playlist_mix_sleeve_slug(
                            item.playlist.slug.as_deref(),
                            &item.playlist.name,
                            item.playlist.comment.as_deref(),
                        ),
                        cover_art_url: desktop_playlist_cover_url(&item.playlist),
                        alt: item.playlist.name.clone(),
                        svg_id_prefix: format!("desk-pl-row-{}", item.playlist.id),
                        icon_size: 18,
                        is_active: is_playing_playlist,
                    }
                }
                div { class: "min-w-0 space-y-0.5",
                    p { class: "text-[13px] font-semibold text-beet-text-primary truncate", "{item.playlist.name}" }
                    div { class: "flex items-center gap-1.5 flex-wrap min-w-0",
                        if let Some(ref prep) = clean_prep {
                            if item.playlist.song_count <= 0 {
                                span { class: "inline-flex items-center gap-1.5 min-w-0 max-w-full tabular-nums-mono text-[10px] font-semibold {prep_text_cls}",
                                    span { class: "w-1.5 h-1.5 rounded-full {prep_dot_cls} shrink-0" }
                                    span { class: "truncate", "{prep}" }
                                }
                            } else {
                                span { class: "tabular-nums-mono text-[10px] text-beet-text-tertiary", "{t.library_track_count_upper(item.playlist.song_count.max(0) as u64)}" }
                                span { class: "inline-flex items-center gap-1 min-w-0 max-w-full px-1.5 py-0.5 rounded border {prep_pill_cls} tabular-nums-mono text-[9px] font-semibold",
                                    span { class: "w-1.5 h-1.5 rounded-full {prep_dot_cls} shrink-0" }
                                    span { class: "truncate", "{prep}" }
                                }
                            }
                        } else {
                            span { class: "tabular-nums-mono text-[10px] text-beet-text-tertiary", "{t.library_track_count_upper(item.playlist.song_count.max(0) as u64)}" }
                        }
                        if let Some(tag) = category.badge_label_localized(t) {
                            span { class: "px-1.5 py-0.5 rounded border tabular-nums-mono text-[9px] font-semibold tracking-wider {tag_cls}",
                                "{tag}"
                            }
                        }
                    }
                }
            }
            if !is_empty_preparing || is_pinned {
                button {
                    r#type: "button",
                    title: if is_pinned { t.library_desktop_unpin_offline() } else { t.library_desktop_pin_pl_offline() },
                    class: if is_pinned {
                        "inline-flex items-center gap-1 h-7 px-2.5 rounded-full bg-beet-leaf-surface border border-beet-leaf-solid/35 text-beet-leaf-text text-[11px] font-semibold cursor-pointer shrink-0"
                    } else {
                        "inline-flex items-center gap-1 h-7 px-2.5 rounded-full bg-beet-surface-high border border-beet-border-subtle text-beet-text-secondary hover:text-beet-leaf-text text-[11px] font-medium cursor-pointer shrink-0"
                    },
                    onclick: move |_| on_toggle_pin.call((pid_pin.clone(), pname.clone(), is_pinned)),
                    if is_pinned {
                        IconCloudCheck { size: 12 }
                        span { "{t.library_desktop_pinned_short()}" }
                    } else {
                        IconDownload { size: 12 }
                        span { "{t.library_desktop_pin_short()}" }
                    }
                }
            }
        }
    }
}
