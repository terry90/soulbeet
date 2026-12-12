//! Dedicated URL detail routes for Navidrome entities:
//! - `/playlist/:id` (`PlaylistDetailPage`) with full CRUD & track reordering
//! - `/album/:id` (`AlbumDetailPage`)
//! - `/artist/:id` (`ArtistDetailPage`)

use std::collections::HashMap;

use dioxus::prelude::*;
use shared::download::DownloadQuery;
use shared::metadata::{AlbumEdition, CatalogAlbumDetail};
use shared::recommendation::SeedRadioRequest;
use ui::{
    format_duration, friendly_error, resolve_playlist_mix_sleeve_slug, restore_focus_to_trigger,
    use_player, web_cover_art_url, ArtFallbackKind, ConfirmModal, CoverImage, IconChevronLeft,
    IconCopy, IconDisc3, IconDownload, IconListMusic, IconListPlus, IconLoader,
    IconMoreHorizontal, IconPencil, IconPlay, IconRadio, IconSearch, IconShare2, IconShuffle,
    IconTrash2, IconUser, IconX, MenuTriggerRef, PlayerTrack, PlaylistArtwork, ShareModalTarget,
    StudioMenu, TrackIndex, TrackRow, TrackRowState,
};

use crate::auth::use_auth;
use crate::navidrome_web::{
    fetch_album_detail, fetch_album_tracks, fetch_artist_detail, fetch_playlist_detail,
    SubsonicAlbumSummary, SubsonicArtistSummary, SubsonicPlaylistSummary,
};
use crate::views::search::AlbumEditionsPickerModal;
use crate::web_player::use_studio;
use crate::Route;

/// History-aware Back pill for detail views: navigates back through browser history when
/// the user arrived from another in-app view, and falls back to `fallback_route`
/// (defaulting to `Route::LibraryPage`) when opened via a direct deep link.
#[component]
pub(crate) fn DetailBackPill(
    #[props(default)] fallback_route: Option<Route>,
    #[props(default)] fallback_label: Option<&'static str>,
) -> Element {
    let nav = use_navigator();
    let back_history = try_use_context::<super::studio_shell::StudioBackHistory>();
    let has_in_app_back = back_history.is_some_and(|h| h.0.read().len() > 1);
    let fallback_label = fallback_label.unwrap_or("Library");
    let label = if has_in_app_back { "Back" } else { fallback_label };
    let aria = if has_in_app_back {
        "Go back".to_string()
    } else {
        format!("Back to {fallback_label}")
    };

    rsx! {
        button {
            r#type: "button",
            aria_label: "{aria}",
            class: "inline-flex items-center justify-center gap-1.5 min-h-[40px] sm:min-h-[36px] py-1.5 px-3.5 sm:px-3 rounded-full bg-beet-surface hover:bg-beet-surface-high border border-beet-border-subtle text-[13px] sm:text-[12px] font-medium text-beet-text-secondary hover:text-beet-text-primary transition-colors cursor-pointer",
            onclick: move |_| {
                if has_in_app_back {
                    nav.go_back();
                } else {
                    nav.push(
                        fallback_route
                            .clone()
                            .unwrap_or(Route::LibraryPage { tab: None }),
                    );
                }
            },
            IconChevronLeft { size: 15 }
            span { "{label}" }
        }
    }
}

/// Reusable detail-view shimmer skeleton: hero artwork square/circle, title/meta bars,
/// action pill placeholders, and 6 track-row shimmers using existing Studio surface tokens.
#[component]
pub(crate) fn DetailPageSkeleton(
    #[props(default)] round_art: bool,
    #[props(default = "Loading details".to_string())] label: String,
) -> Element {
    let art_shape = if round_art {
        "rounded-full"
    } else {
        "rounded-[12px]"
    };
    let row_widths = ["w-2/5", "w-1/2", "w-1/3", "w-3/5", "w-2/5", "w-1/2"];

    rsx! {
        div {
            role: "status",
            aria_label: "{label}",
            class: "space-y-6 animate-pulse motion-reduce:animate-none",
            section { class: "rounded-[16px] bg-beet-surface-low border border-beet-border-subtle p-5 sm:p-6 flex flex-col sm:flex-row items-start sm:items-end gap-5",
                div { class: "w-28 h-28 sm:w-36 sm:h-36 {art_shape} bg-beet-surface-high border border-beet-border-subtle shrink-0" }
                div { class: "flex-1 min-w-0 w-full space-y-3",
                    div { class: "h-4 w-24 rounded-full bg-beet-surface-high" }
                    div { class: "h-8 w-3/5 max-w-sm rounded-[8px] bg-beet-surface-high" }
                    div { class: "h-4 w-2/5 max-w-xs rounded-[6px] bg-beet-surface" }
                    div { class: "flex items-center gap-2.5 pt-1",
                        div { class: "h-10 w-24 rounded-full bg-beet-surface-high" }
                        div { class: "h-10 w-28 rounded-full bg-beet-surface" }
                    }
                }
            }
            div { class: "space-y-1.5",
                for (idx, w_cls) in row_widths.iter().enumerate() {
                    div {
                        key: "detail-skel-row-{idx}",
                        class: "flex items-center gap-3 px-3 py-2.5 rounded-[10px] bg-beet-surface-low/70 border border-beet-border-subtle/50",
                        div { class: "w-10 h-10 rounded-[6px] bg-beet-surface-high shrink-0" }
                        div { class: "flex-1 min-w-0 space-y-2",
                            div { class: "h-3.5 {w_cls} rounded bg-beet-surface-high" }
                            div { class: "h-3 w-1/4 rounded bg-beet-surface" }
                        }
                        div { class: "hidden sm:block w-10 h-3 rounded bg-beet-surface-high shrink-0" }
                    }
                }
            }
        }
    }
}

/// Full Playlist Detail view (`/playlist/:id`) with Play, Shuffle, Rename/Edit, Duplicate,
/// Delete (for static user playlists), and per-track Move Up / Move Down / Remove / Add to playlist.
#[component]
pub fn PlaylistDetailPage(id: String) -> Element {
    let auth = use_auth();
    let player = use_player();
    let mut studio = use_studio();
    let nav = use_navigator();

    let mut target_id = use_signal(|| id.clone());
    let route_just_changed = *target_id.peek() != id;
    if route_just_changed {
        target_id.set(id.clone());
    }

    let mut summary = use_signal(|| None::<SubsonicPlaylistSummary>);
    let mut tracks = use_signal(Vec::<PlayerTrack>::new);
    let mut loading = use_signal(|| true);
    let mut error = use_signal(|| None::<String>);
    let mut menu_open = use_signal(|| false);
    let mut menu_trigger_el = use_signal(|| None::<MenuTriggerRef>);
    let mut confirm_delete_open = use_signal(|| false);
    let mut busy_mutation = use_signal(|| false);
    let mut req_id = use_signal(|| 0u64);
    let mut reload_tick = use_signal(|| 0u64);
    let mut last_loaded_id = use_signal(|| None::<String>);

    use_effect(move || {
        let pid = target_id();
        let _tick = reload_tick();
        let _pl_rev = (studio.playlists_rev)();
        let _lib_rev = (studio.library_rev)();
        let route_changed = last_loaded_id.peek().as_deref() != Some(pid.as_str());
        let has_existing = !route_changed && summary.peek().is_some();
        if route_changed {
            last_loaded_id.set(Some(pid.clone()));
            summary.set(None);
            tracks.set(Vec::new());
            error.set(None);
            menu_open.set(false);
            confirm_delete_open.set(false);
            busy_mutation.set(false);
        }
        let boot = studio.bootstrap.read().clone();
        let boot_loaded = (studio.bootstrap_loaded)();
        let Some(boot) = boot else {
            if boot_loaded {
                if !has_existing {
                    error.set(Some(
                        "Failed to load server configuration. Try refreshing.".to_string(),
                    ));
                }
                loading.set(false);
            } else if !has_existing {
                loading.set(true);
            }
            return;
        };
        let Some(info) = boot.navidrome else {
            let next_req = req_id.peek().wrapping_add(1);
            req_id.set(next_req);
            summary.set(None);
            tracks.set(Vec::new());
            error.set(Some(
                "Connect Navidrome in Settings to view playlists.".to_string(),
            ));
            loading.set(false);
            return;
        };
        let next_req = req_id.peek().wrapping_add(1);
        req_id.set(next_req);
        if !has_existing {
            loading.set(true);
            error.set(None);
        }
        spawn(async move {
            match fetch_playlist_detail(&info, &pid).await {
                Ok(Some((mut pl, list))) => {
                    if *req_id.peek() == next_req {
                        let mixes = studio.contextual_mixes.peek().clone();
                        pl.category = ui::classify_playlist_category(
                            &pl.id,
                            Some(&pl.comment),
                            pl.is_smart,
                            &mixes,
                        );
                        studio.sync_playlist_count(&pid, list.len() as u32);
                        if summary.peek().as_ref() != Some(&pl) {
                            summary.set(Some(pl));
                        }
                        if *tracks.peek() != list {
                            tracks.set(list);
                        }
                        if error.peek().is_some() {
                            error.set(None);
                        }
                        if *loading.peek() {
                            loading.set(false);
                        }
                    }
                }
                Ok(None) => {
                    if *req_id.peek() == next_req {
                        summary.set(None);
                        tracks.set(Vec::new());
                        error.set(Some("Playlist not found.".to_string()));
                        loading.set(false);
                    }
                }
                Err(e) => {
                    if *req_id.peek() == next_req {
                        if !has_existing {
                            error.set(Some(e));
                        }
                        loading.set(false);
                    }
                }
            }
        });
    });

    // Reload metadata whenever global playlist edits finish (e.g. Rename modal closed).
    // Intentionally excludes `song_count` so optimistic track removals do not trigger a mid-flight reload.
    let mut prev_playlist_sig = use_signal(|| {
        let meta = studio
            .playlists
            .peek()
            .iter()
            .find(|p| p.id == id)
            .map(|p| (p.name.clone(), p.comment.clone(), p.public));
        (id.clone(), meta)
    });
    use_effect(use_reactive(&id, move |current_id| {
        let current_meta = studio
            .playlists
            .read()
            .iter()
            .find(|p| p.id == current_id)
            .map(|p| (p.name.clone(), p.comment.clone(), p.public));
        let (prev_id, prev_meta) = prev_playlist_sig.peek().clone();
        if prev_id != current_id {
            prev_playlist_sig.set((current_id, current_meta));
        } else if current_meta.is_some() && current_meta != prev_meta {
            prev_playlist_sig.set((current_id, current_meta));
            reload_tick += 1;
        }
    }));

    let handle_delete = move |_| {
        if busy_mutation() {
            return;
        }
        busy_mutation.set(true);
        let pid = target_id.peek().clone();
        spawn(async move {
            match auth.call(api::delete_playlist(pid.clone())).await {
                Ok(()) => {
                    confirm_delete_open.set(false);
                    studio.playlists.write().retain(|p| p.id != pid);
                    studio.refresh_playlists();
                    studio.show_toast("Playlist deleted");
                    nav.push(Route::LibraryPage { tab: None });
                }
                Err(err) => {
                    studio.show_toast(format!("Could not delete playlist: {}", friendly_error(&err)));
                }
            }
            busy_mutation.set(false);
        });
    };

    let offline_only = player.offline_only();
    let deleted_songs = studio.deleted_song_ids.read().clone();

    let display_tracks: Vec<PlayerTrack> = tracks
        .read()
        .iter()
        .filter(|t| !deleted_songs.iter().any(|d| d == &t.id))
        .cloned()
        .map(|mut t| {
            studio.apply_curation_overrides(&mut t);
            t
        })
        .collect();

    let is_stale = route_just_changed || last_loaded_id.read().as_deref() != Some(id.as_str());

    rsx! {
        div { class: "space-y-6",
            div { class: "flex items-center justify-between gap-2",
                DetailBackPill {}
            }

            if is_stale || (loading() && summary.read().is_none()) {
                DetailPageSkeleton { label: "Loading playlist".to_string() }
            } else if let Some(err) = error() {
                div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-8 text-center space-y-2",
                    p { class: "text-[14px] font-semibold text-beet-text-primary",
                        "Could not load playlist"
                    }
                    p { class: "text-[13px] text-beet-text-secondary", "{err}" }
                }
            } else if let Some(pl) = summary.read().clone() {
                {
                    let is_static_editable = !pl.is_smart && !pl.category.is_soulbeet_mix();
                    let total_secs: u32 = if pl.duration > 0 {
                        pl.duration
                    } else {
                        display_tracks.iter().filter_map(|t| t.duration_secs).sum()
                    };
                    let tracks_for_play = display_tracks.clone();
                    let tracks_for_shuffle = display_tracks.clone();
                    let pl_for_edit = pl.clone();
                    let pl_for_dup = pl.clone();
                    let dup_song_ids: Vec<String> = display_tracks
                        .iter()
                        .map(|t| t.id.clone())
                        .filter(|sid| !sid.is_empty())
                        .collect();

                    let mixes_snapshot = studio.contextual_mixes.read().clone();
                    let matched_slug = mixes_snapshot
                        .iter()
                        .find(|m| m.navidrome_playlist_id.as_deref() == Some(pl.id.as_str()))
                        .map(|m| m.slug.as_str());
                    let mix_slug = resolve_playlist_mix_sleeve_slug(
                        matched_slug,
                        &pl.name,
                        Some(&pl.comment),
                    );
                    let pl_cover_url = pl.cover_art_url(400);
                    let src_slug_play = mix_slug.clone();
                    let src_pid_play = pl.id.clone();
                    let src_slug_shuffle = mix_slug.clone();
                    let src_pid_shuffle = pl.id.clone();
                    let src_slug_rows = mix_slug.clone();
                    let src_pid_rows = pl.id.clone();

                    rsx! {
                        // Playlist Header
                        section { class: "rounded-[16px] bg-beet-surface-low border border-beet-border-subtle p-5 sm:p-6 flex flex-col sm:flex-row items-start sm:items-end gap-5",
                            div { class: "w-28 h-28 sm:w-36 sm:h-36 rounded-[12px] overflow-hidden border border-beet-border-subtle flex items-center justify-center shrink-0 shadow-xl",
                                PlaylistArtwork {
                                    mix_slug,
                                    cover_art_url: pl_cover_url,
                                    alt: pl.name.clone(),
                                    svg_id_prefix: format!("detail-pl-{}", pl.id),
                                    icon_size: 42,
                                    is_active: true,
                                }
                            }

                            div { class: "flex-1 min-w-0 space-y-2.5",
                                div { class: "flex flex-wrap items-center gap-2",
                                    span { class: "tabular-nums-mono text-[10px] font-semibold uppercase tracking-wider px-2 py-0.5 rounded-full bg-beet-surface border border-beet-border-subtle text-beet-text-tertiary",
                                        if let Some(tag) = pl.category.badge_label() {
                                            "{tag} PLAYLIST"
                                        } else {
                                            "PLAYLIST"
                                        }
                                    }
                                    if pl.public {
                                        span { class: "tabular-nums-mono text-[10px] font-semibold uppercase tracking-wider px-2 py-0.5 rounded-full bg-beet-leaf-surface border border-beet-leaf-solid/25 text-beet-leaf-text",
                                            "PUBLIC"
                                        }
                                    }
                                }

                                h1 { class: "text-2xl sm:text-[30px] font-bold tracking-[-0.025em] leading-[1.15] text-beet-text-primary break-words",
                                    "{pl.name}"
                                }

                                if !pl.comment.trim().is_empty() {
                                    p { class: "text-[13px] text-beet-text-secondary max-w-2xl",
                                        "{pl.comment}"
                                    }
                                }

                                {
                                    let track_word = if display_tracks.len() == 1 {
                                        "TRACK"
                                    } else {
                                        "TRACKS"
                                    };
                                    rsx! {
                                        p { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary",
                                            "{display_tracks.len()} {track_word}"
                                            if total_secs > 0 {
                                                " · {format_duration(total_secs)}"
                                            }
                                        }
                                    }
                                }

                                // Action Row: Play, Shuffle, `...` menu
                                div { class: "flex flex-wrap items-center gap-2.5 pt-1",
                                    button {
                                        r#type: "button",
                                        disabled: display_tracks.is_empty(),
                                        class: "inline-flex items-center justify-center gap-2 min-h-[40px] py-2 px-5 rounded-full border border-transparent bg-beet-leaf-solid text-beet-leaf-ink text-[14px] font-semibold hover:brightness-105 disabled:opacity-45 disabled:cursor-not-allowed disabled:pointer-events-none transition-[color,background-color,border-color,filter] cursor-pointer",
                                        onclick: move |_| {
                                            if !tracks_for_play.is_empty() {
                                                player.play_queue(tracks_for_play.clone(), 0);
                                                player.set_playback_source(
                                                    src_slug_play.clone(),
                                                    Some(src_pid_play.clone()),
                                                );
                                            }
                                        },
                                        IconPlay { size: 15, filled: true, class: "ml-0.5".to_string() }
                                        span { "Play" }
                                    }

                                    button {
                                        r#type: "button",
                                        disabled: display_tracks.is_empty(),
                                        class: "inline-flex items-center justify-center gap-1.5 min-h-[40px] py-2 px-4 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:bg-beet-surface-highest text-[13px] font-medium disabled:opacity-45 disabled:cursor-not-allowed disabled:pointer-events-none transition-colors cursor-pointer",
                                        onclick: move |_| {
                                            if !tracks_for_shuffle.is_empty() {
                                                player.play_queue_shuffled(tracks_for_shuffle.clone());
                                                player.set_playback_source(
                                                    src_slug_shuffle.clone(),
                                                    Some(src_pid_shuffle.clone()),
                                                );
                                            }
                                        },
                                        IconShuffle { size: 14 }
                                        span { "Shuffle" }
                                    }

                                    // Overflow Menu (`Rename / Edit`, `Duplicate`, `Delete Playlist`)
                                    div {
                                        class: "relative",
                                        button {
                                            r#type: "button",
                                            aria_haspopup: "menu",
                                            aria_expanded: if menu_open() { "true" } else { "false" },
                                            aria_label: "Playlist actions",
                                            title: "Playlist actions",
                                            class: "min-w-[40px] min-h-[40px] w-[40px] h-[40px] rounded-full inline-flex items-center justify-center bg-beet-surface-high border border-beet-border-default text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-highest transition-colors cursor-pointer",
                                            onmounted: move |evt| menu_trigger_el.set(Some(MenuTriggerRef(evt.data()))),
                                            onkeydown: move |evt: KeyboardEvent| {
                                                if evt.key() == Key::ArrowDown && !menu_open() {
                                                    evt.prevent_default();
                                                    menu_open.set(true);
                                                } else if evt.key() == Key::Escape && menu_open() {
                                                    evt.prevent_default();
                                                    menu_open.set(false);
                                                    restore_focus_to_trigger(menu_trigger_el.read().clone());
                                                }
                                            },
                                            onclick: move |_| menu_open.toggle(),
                                            IconMoreHorizontal { size: 18 }
                                        }

                                        if menu_open() {
                                            StudioMenu {
                                                aria_label: "Playlist options".to_string(),
                                                popover_class: "absolute left-0 sm:left-auto sm:right-0 top-full mt-2 z-50 w-52".to_string(),
                                                trigger_el: menu_trigger_el.read().clone(),
                                                on_close: move |_| menu_open.set(false),
                                                if is_static_editable {
                                                    button {
                                                        r#type: "button",
                                                        role: "menuitem",
                                                        class: "w-full flex items-center gap-2.5 px-3 py-2 rounded-[8px] min-h-[38px] text-[13px] text-beet-text-primary hover:bg-beet-surface-highest text-left cursor-pointer transition-colors",
                                                        onclick: move |_| {
                                                            menu_open.set(false);
                                                            studio.open_edit_playlist(
                                                                pl_for_edit.id.clone(),
                                                                pl_for_edit.name.clone(),
                                                                pl_for_edit.comment.clone(),
                                                                pl_for_edit.public,
                                                            );
                                                        },
                                                        IconPencil { size: 14, class: "text-beet-text-secondary".to_string() }
                                                        span { "Rename / Edit" }
                                                    }
                                                }
                                                button {
                                                    r#type: "button",
                                                    role: "menuitem",
                                                    disabled: busy_mutation(),
                                                    class: "w-full flex items-center gap-2.5 px-3 py-2 rounded-[8px] min-h-[38px] text-[13px] text-beet-text-primary hover:bg-beet-surface-highest text-left cursor-pointer transition-colors disabled:opacity-50 disabled:cursor-not-allowed disabled:pointer-events-none",
                                                    onclick: move |_| {
                                                        menu_open.set(false);
                                                        if busy_mutation() {
                                                            return;
                                                        }
                                                        busy_mutation.set(true);
                                                        let copy_name = format!("{} (Copy)", pl_for_dup.name);
                                                        let copy_comment = (!pl_for_dup.comment.is_empty()).then(|| pl_for_dup.comment.clone());
                                                        let ids = dup_song_ids.clone();
                                                        spawn(async move {
                                                            match auth
                                                                .call(api::create_playlist(
                                                                    copy_name,
                                                                    copy_comment,
                                                                    Some(false),
                                                                    Some(ids),
                                                                ))
                                                                .await
                                                            {
                                                                Ok(created) => {
                                                                    studio.refresh_playlists();
                                                                    studio.show_toast(format!("Duplicated as \"{}\"", created.name));
                                                                    nav.push(Route::PlaylistDetailPage { id: created.id });
                                                                }
                                                                Err(err) => {
                                                                    studio.show_toast(format!("Duplicate failed: {}", friendly_error(&err)));
                                                                }
                                                            }
                                                            busy_mutation.set(false);
                                                        });
                                                    },
                                                    IconCopy { size: 14, class: "text-beet-text-secondary".to_string() }
                                                    span { "Duplicate" }
                                                }
                                                if is_static_editable {
                                                    div { class: "my-1 border-t border-beet-border-subtle" }
                                                    button {
                                                        r#type: "button",
                                                        role: "menuitem",
                                                        class: "w-full flex items-center gap-2.5 px-3 py-2 rounded-[8px] min-h-[38px] text-[13px] text-beet-crimson-text hover:bg-beet-crimson-surface text-left cursor-pointer transition-colors",
                                                        onclick: move |_| {
                                                            menu_open.set(false);
                                                            confirm_delete_open.set(true);
                                                        },
                                                        IconTrash2 { size: 14 }
                                                        span { "Delete Playlist" }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        // Tracklist
                        if display_tracks.is_empty() {
                            div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-8 text-center text-[13px] text-beet-text-secondary",
                                "This playlist has no tracks yet. Use the ... menu on any track to add songs here."
                            }
                        } else {
                            div { class: "space-y-1", role: "list", aria_label: "Playlist tracks",
                                for (idx, track) in display_tracks.iter().enumerate() {
                                    {
                                        let all = display_tracks.clone();
                                        let total_len = display_tracks.len();
                                        let t_next = track.clone();
                                        let t_queue = track.clone();
                                        let t_pl = track.clone();
                                        let t_star = track.clone();
                                        let t_rate = track.clone();
                                        let t_share = track.clone();
                                        let t_inspect = track.clone();
                                        let t_drop = track.clone();
                                        let on_drop_library = (!offline_only).then(|| {
                                            EventHandler::new(move |()| {
                                                studio.drop_track(auth, player, t_drop.clone());
                                            })
                                        });
                                        let pid_up = pl.id.clone();
                                        let pid_down = pl.id.clone();
                                        let pid_rm = pl.id.clone();
                                        let rm_song_id = track.id.clone();
                                        let rm_title = track.title.clone();

                                        let row_state = if offline_only && !track.is_offline_cached {
                                            TrackRowState::OfflineUnavailable
                                        } else {
                                            TrackRowState::Owned {
                                                is_offline_cached: track.is_offline_cached,
                                                starred: track.starred,
                                                rating: track.rating,
                                            }
                                        };

                                        let on_move_up = (is_static_editable && idx > 0).then(|| {
                                            EventHandler::new(move |()| {
                                                if *busy_mutation.peek() {
                                                    return;
                                                }
                                                let mut next_list = tracks.peek().clone();
                                                if idx > 0 && idx < next_list.len() {
                                                    busy_mutation.set(true);
                                                    next_list.swap(idx, idx - 1);
                                                    let ids: Vec<String> = next_list.iter().map(|t| t.id.clone()).collect();
                                                    tracks.set(next_list);
                                                    let pid = pid_up.clone();
                                                    spawn(async move {
                                                        if let Err(err) = auth.call(api::set_playlist_tracks(pid.clone(), ids)).await {
                                                            studio.show_toast(format!("Reorder failed: {}", friendly_error(&err)));
                                                            if *target_id.peek() == pid {
                                                                reload_tick += 1;
                                                            }
                                                        }
                                                        if *target_id.peek() == pid {
                                                            busy_mutation.set(false);
                                                        }
                                                    });
                                                }
                                            })
                                        });

                                        let on_move_down = (is_static_editable && idx + 1 < total_len).then(|| {
                                            EventHandler::new(move |()| {
                                                if *busy_mutation.peek() {
                                                    return;
                                                }
                                                let mut next_list = tracks.peek().clone();
                                                if idx + 1 < next_list.len() {
                                                    busy_mutation.set(true);
                                                    next_list.swap(idx, idx + 1);
                                                    let ids: Vec<String> = next_list.iter().map(|t| t.id.clone()).collect();
                                                    tracks.set(next_list);
                                                    let pid = pid_down.clone();
                                                    spawn(async move {
                                                        if let Err(err) = auth.call(api::set_playlist_tracks(pid.clone(), ids)).await {
                                                            studio.show_toast(format!("Reorder failed: {}", friendly_error(&err)));
                                                            if *target_id.peek() == pid {
                                                                reload_tick += 1;
                                                            }
                                                        }
                                                        if *target_id.peek() == pid {
                                                            busy_mutation.set(false);
                                                        }
                                                    });
                                                }
                                            })
                                        });

                                        let on_remove_from_playlist = is_static_editable.then(|| {
                                            EventHandler::new(move |()| {
                                                if *busy_mutation.peek() {
                                                    return;
                                                }
                                                let sid = rm_song_id.clone();
                                                let title = rm_title.clone();
                                                let pid = pid_rm.clone();
                                                let mut next_list = tracks.peek().clone();
                                                if idx < next_list.len() && next_list[idx].id == sid {
                                                    busy_mutation.set(true);
                                                    next_list.remove(idx);
                                                    let remaining_count = next_list.len() as u32;
                                                    tracks.set(next_list);
                                                    spawn(async move {
                                                        match auth.call(api::remove_playlist_tracks(pid.clone(), vec![sid])).await {
                                                            Ok(updated) => {
                                                                studio.sync_playlist_count(&pid, updated.song_count.min(remaining_count));
                                                                studio.refresh_playlists();
                                                                studio.show_toast(format!("Removed \"{title}\" from playlist"));
                                                            }
                                                            Err(err) => {
                                                                studio.show_toast(format!("Remove failed: {}", friendly_error(&err)));
                                                                if *target_id.peek() == pid {
                                                                    reload_tick += 1;
                                                                }
                                                            }
                                                        }
                                                        if *target_id.peek() == pid {
                                                            busy_mutation.set(false);
                                                        }
                                                    });
                                                }
                                            })
                                        });

                                        let src_slug_row = src_slug_rows.clone();
                                        let src_pid_row = src_pid_rows.clone();
                                        rsx! {
                                            TrackRow {
                                                key: "pl-det-{idx}-{track.id}",
                                                track_number: Some((idx + 1) as u32),
                                                title: track.title.clone(),
                                                artist: track.artist.clone(),
                                                album: track.album.clone(),
                                                cover_art_url: track.cover_art_url.clone(),
                                                duration_secs: track.duration_secs,
                                                codec_badge: track.codec_badge.clone(),
                                                is_playing: player.is_track_playing(&track.id),
                                                state: row_state,
                                                on_play: move |_| {
                                                    player.play_queue(all.clone(), idx);
                                                    player.set_playback_source(
                                                        src_slug_row.clone(),
                                                        Some(src_pid_row.clone()),
                                                    );
                                                },
                                                on_play_next: move |_| {
                                                    player.enqueue_next(t_next.clone());
                                                    studio.show_toast(format!("Playing \"{}\" next", t_next.title));
                                                },
                                                on_add_to_queue: move |_| {
                                                    player.enqueue_last(t_queue.clone());
                                                    studio.show_toast(format!("Added \"{}\" to queue", t_queue.title));
                                                },
                                                on_add_to_playlist: move |_| {
                                                    studio.open_add_to_playlist(
                                                        t_pl.title.clone(),
                                                        vec![t_pl.id.clone()],
                                                    );
                                                },
                                                on_artist_click: move |artist| studio.navigate_to_artist(nav, artist),
                                                on_album_click: move |album| studio.navigate_to_album(nav, album),
                                                on_star: move |next| studio.star_track(auth, player, t_star.clone(), next),
                                                on_rate: move |r| studio.rate_track(auth, player, t_rate.clone(), r),
                                                on_share: move |_| studio.open_share_track(&t_share),
                                                on_inspect: move |_| studio.inspect_track(auth, t_inspect.clone()),
                                                on_drop: on_drop_library,
                                                on_move_up,
                                                on_move_down,
                                                on_remove_from_playlist,
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        if confirm_delete_open() {
                            ConfirmModal {
                                message: format!("Delete playlist \"{}\"? Your library files will not be deleted.", pl.name),
                                confirm_label: "Delete Playlist".to_string(),
                                danger: true,
                                on_confirm: handle_delete,
                                on_cancel: move |_| confirm_delete_open.set(false),
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Dedicated Album Detail route (`/album/:id`).
#[component]
pub fn AlbumDetailPage(id: String) -> Element {
    let auth = use_auth();
    let player = use_player();
    let mut studio = use_studio();
    let nav = use_navigator();

    let mut target_id = use_signal(|| id.clone());
    let route_just_changed = *target_id.peek() != id;
    if route_just_changed {
        target_id.set(id.clone());
    }

    let mut album = use_signal(|| None::<SubsonicAlbumSummary>);
    let mut tracks = use_signal(Vec::<PlayerTrack>::new);
    let mut loading = use_signal(|| true);
    let mut error = use_signal(|| None::<String>);
    let mut art_failed = use_signal(|| false);
    let mut album_menu_open = use_signal(|| false);
    let mut album_menu_trigger_el = use_signal(|| None::<MenuTriggerRef>);
    let mut req_id = use_signal(|| 0u64);
    let mut last_loaded_id = use_signal(|| None::<String>);

    // Release-group Editions Picker & switched-edition tracklist preview
    let mut editions_open = use_signal(|| false);
    let mut editions_loading = use_signal(|| false);
    let mut editions_list = use_signal(Vec::<AlbumEdition>::new);
    let mut editions_error = use_signal(|| None::<String>);
    let mut editions_req_id = use_signal(|| 0u64);
    let mut editions_loaded_for = use_signal(|| None::<String>);

    let mut active_edition = use_signal(|| None::<AlbumEdition>);
    let mut edition_detail = use_signal(|| None::<CatalogAlbumDetail>);
    let mut edition_detail_loading = use_signal(|| false);
    let mut edition_detail_error = use_signal(|| None::<String>);
    let mut edition_detail_req_id = use_signal(|| 0u64);
    let mut edition_downloading = use_signal(|| false);

    use_effect(move || {
        let aid = target_id();
        let _lib_rev = (studio.library_rev)();
        let route_changed = last_loaded_id.peek().as_deref() != Some(aid.as_str());
        let has_existing = !route_changed && album.peek().is_some();
        if route_changed {
            last_loaded_id.set(Some(aid.clone()));
            album.set(None);
            tracks.set(Vec::new());
            error.set(None);
            art_failed.set(false);
            album_menu_open.set(false);
            editions_open.set(false);
            editions_loading.set(false);
            editions_list.set(Vec::new());
            editions_error.set(None);
            editions_loaded_for.set(None);
            active_edition.set(None);
            edition_detail.set(None);
            edition_detail_loading.set(false);
            edition_detail_error.set(None);
            edition_downloading.set(false);
            let next_ed = editions_req_id.peek().wrapping_add(1);
            editions_req_id.set(next_ed);
            let next_ed_det = edition_detail_req_id.peek().wrapping_add(1);
            edition_detail_req_id.set(next_ed_det);
        }
        let boot = studio.bootstrap.read().clone();
        let boot_loaded = (studio.bootstrap_loaded)();
        let Some(boot) = boot else {
            if boot_loaded {
                if !has_existing {
                    error.set(Some(
                        "Failed to load server configuration. Try refreshing.".to_string(),
                    ));
                }
                loading.set(false);
            } else if !has_existing {
                loading.set(true);
            }
            return;
        };
        let Some(info) = boot.navidrome else {
            let next_req = req_id.peek().wrapping_add(1);
            req_id.set(next_req);
            album.set(None);
            tracks.set(Vec::new());
            error.set(Some(
                "Connect Navidrome in Settings to view albums.".to_string(),
            ));
            loading.set(false);
            return;
        };
        let next_req = req_id.peek().wrapping_add(1);
        req_id.set(next_req);
        if !has_existing {
            loading.set(true);
            error.set(None);
        }
        spawn(async move {
            match fetch_album_detail(&info, &aid).await {
                Ok(Some((alb, list))) => {
                    if *req_id.peek() == next_req {
                        if album.peek().as_ref() != Some(&alb) {
                            album.set(Some(alb));
                        }
                        if *tracks.peek() != list {
                            tracks.set(list);
                        }
                        if error.peek().is_some() {
                            error.set(None);
                        }
                        if *loading.peek() {
                            loading.set(false);
                        }
                    }
                }
                Ok(None) => {
                    if *req_id.peek() == next_req {
                        album.set(None);
                        tracks.set(Vec::new());
                        error.set(Some("Album not found.".to_string()));
                        loading.set(false);
                    }
                }
                Err(e) => {
                    if *req_id.peek() == next_req {
                        if !has_existing {
                            error.set(Some(e));
                        }
                        loading.set(false);
                    }
                }
            }
        });
    });

    let open_editions = use_callback(
        move |(ed_alb_id, ed_alb_artist, ed_alb_title): (String, String, String)| {
            editions_open.set(true);
            if editions_loaded_for.peek().as_deref() == Some(ed_alb_id.as_str()) {
                return;
            }
            let next_req = editions_req_id.peek().wrapping_add(1);
            editions_req_id.set(next_req);
            editions_loading.set(true);
            editions_error.set(None);
            spawn(async move {
                let res = auth
                    .call(api::find_album_editions(api::AlbumEditionsQuery {
                        id: None,
                        artist: Some(ed_alb_artist),
                        title: Some(ed_alb_title),
                    }))
                    .await;
                if *editions_req_id.peek() != next_req {
                    return;
                }
                match res {
                    Ok(list) => {
                        editions_loaded_for.set(Some(ed_alb_id));
                        editions_list.set(list);
                        editions_error.set(None);
                    }
                    Err(err) => {
                        editions_error.set(Some(friendly_error(&err)));
                    }
                }
                editions_loading.set(false);
            });
        },
    );

    use_effect(move || {
        let current_album = target_id();
        let deleted = studio.deleted_album_ids.read();
        if deleted.iter().any(|d| d == &current_album) {
            nav.replace(Route::LibraryPage { tab: None });
        }
    });

    let offline_only = player.offline_only();
    let deleted_songs = studio.deleted_song_ids.read().clone();
    let display_tracks: Vec<PlayerTrack> = tracks
        .read()
        .iter()
        .filter(|t| !deleted_songs.iter().any(|d| d == &t.id))
        .cloned()
        .map(|mut t| {
            studio.apply_curation_overrides(&mut t);
            t
        })
        .collect();

    let is_stale = route_just_changed || last_loaded_id.read().as_deref() != Some(id.as_str());

    rsx! {
        div { class: "space-y-6",
            DetailBackPill {}

            if is_stale || (loading() && album.read().is_none()) {
                DetailPageSkeleton { label: "Loading album".to_string() }
            } else if let Some(err) = error() {
                div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-8 text-center space-y-2",
                    p { class: "text-[14px] font-semibold text-beet-text-primary",
                        "Could not load album"
                    }
                    p { class: "text-[13px] text-beet-text-secondary", "{err}" }
                }
            } else if let Some(alb) = album.read().clone() {
                {
                    let total_secs: u32 = display_tracks.iter().filter_map(|t| t.duration_secs).sum();
                    let tracks_for_play = display_tracks.clone();
                    let tracks_for_shuffle = display_tracks.clone();
                    let tracks_for_queue = display_tracks.clone();
                    let alb_name = alb.name.clone();
                    let alb_id_play = alb.id.clone();
                    let alb_id_shuffle = alb.id.clone();
                    let alb_name_share = alb.name.clone();
                    let alb_id_share = alb.id.clone();
                    let alb_id_delete = alb.id.clone();
                    let alb_name_delete = alb.name.clone();
                    let alb_artist = alb.artist.clone();
                    let alb_artist_share = alb.artist.clone();
                    let alb_artist_delete = alb.artist.clone();
                    let alb_track_count = display_tracks.len();
                    let alb_ids: Vec<String> = display_tracks
                        .iter()
                        .map(|t| t.id.clone())
                        .filter(|sid| !sid.is_empty())
                        .collect();

                    rsx! {
                        section { class: "rounded-[16px] bg-beet-surface-low border border-beet-border-subtle p-5 sm:p-6 flex flex-col sm:flex-row items-start sm:items-end gap-5",
                            div { class: "w-32 h-32 sm:w-40 sm:h-40 rounded-[12px] overflow-hidden bg-beet-surface border border-beet-border-subtle flex items-center justify-center shrink-0 shadow-xl",
                                if let Some(url) = alb.cover_art_url.as_deref().filter(|_| !art_failed()) {
                                    img {
                                        src: "{url}",
                                        alt: "Cover for {alb.name}",
                                        class: "w-full h-full object-cover",
                                        onerror: move |_| art_failed.set(true),
                                    }
                                } else {
                                    IconDisc3 { size: 42, class: "text-beet-text-disabled".to_string() }
                                }
                            }

                            div { class: "flex-1 min-w-0 space-y-2.5",
                                span { class: "tabular-nums-mono text-[10px] font-semibold uppercase tracking-wider px-2 py-0.5 rounded-full bg-beet-surface border border-beet-border-subtle text-beet-text-tertiary",
                                    "ALBUM"
                                }
                                h1 { class: "text-2xl sm:text-[30px] font-bold tracking-[-0.025em] leading-[1.15] text-beet-text-primary break-words",
                                    "{alb.name}"
                                }
                                div { class: "flex flex-wrap items-center gap-2 text-[14px] text-beet-text-secondary",
                                    button {
                                        r#type: "button",
                                        class: "font-semibold text-beet-text-primary hover:text-beet-leaf-text hover:underline cursor-pointer",
                                        onclick: move |_| studio.navigate_to_artist(nav, alb_artist.clone()),
                                        "{alb.artist}"
                                    }
                                    if let Some(yr) = alb.year {
                                        span { class: "tabular-nums-mono text-[12px] text-beet-text-tertiary", "· {yr}" }
                                    }
                                    span { class: "tabular-nums-mono text-[12px] text-beet-text-tertiary",
                                        if display_tracks.len() == 1 {
                                            "· 1 TRACK"
                                        } else {
                                            "· {display_tracks.len()} TRACKS"
                                        }
                                    }
                                    if total_secs > 0 {
                                        span { class: "tabular-nums-mono text-[12px] text-beet-text-tertiary",
                                            "· {format_duration(total_secs)}"
                                        }
                                    }
                                }

                                div { class: "flex flex-wrap items-center gap-2.5 pt-1",
                                    button {
                                        r#type: "button",
                                        disabled: display_tracks.is_empty(),
                                        class: "inline-flex items-center justify-center gap-2 min-h-[40px] py-2 px-5 rounded-full border border-transparent bg-beet-leaf-solid text-beet-leaf-ink text-[14px] font-semibold hover:brightness-105 disabled:opacity-45 disabled:cursor-not-allowed disabled:pointer-events-none transition-[color,background-color,border-color,filter] cursor-pointer",
                                        onclick: move |_| {
                                            if !tracks_for_play.is_empty() {
                                                player.play_queue(tracks_for_play.clone(), 0);
                                                player.set_album_source(Some(alb_id_play.clone()));
                                            }
                                        },
                                        IconPlay { size: 15, filled: true, class: "ml-0.5".to_string() }
                                        span { "Play" }
                                    }
                                    button {
                                        r#type: "button",
                                        disabled: display_tracks.is_empty(),
                                        class: "inline-flex items-center justify-center gap-1.5 min-h-[40px] py-2 px-4 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:bg-beet-surface-highest text-[13px] font-medium disabled:opacity-45 disabled:cursor-not-allowed disabled:pointer-events-none transition-colors cursor-pointer",
                                        onclick: move |_| {
                                            if !tracks_for_shuffle.is_empty() {
                                                player.play_queue_shuffled(tracks_for_shuffle.clone());
                                                player.set_album_source(Some(alb_id_shuffle.clone()));
                                            }
                                        },
                                        IconShuffle { size: 14 }
                                        span { "Shuffle" }
                                    }
                                    {
                                        let ed_alb_id = alb.id.clone();
                                        let ed_alb_artist = alb.artist.clone();
                                        let ed_alb_title = alb.name.clone();
                                        let ed_alb_id_menu = alb.id.clone();
                                        let ed_alb_artist_menu = alb.artist.clone();
                                        let ed_alb_title_menu = alb.name.clone();
                                        let ed_count = editions_list.read().len();
                                        rsx! {
                                            button {
                                                r#type: "button",
                                                disabled: offline_only,
                                                class: "hidden sm:inline-flex items-center justify-center gap-1.5 min-h-[40px] py-2 px-4 rounded-full bg-beet-accent-surface hover:bg-beet-accent-surface/80 border border-beet-accent/35 hover:border-beet-accent/60 text-beet-accent-text text-[13px] font-medium disabled:opacity-45 disabled:cursor-not-allowed disabled:pointer-events-none transition-colors cursor-pointer",
                                                aria_label: "Browse album editions",
                                                title: "Browse pressings and switch edition",
                                                onclick: move |_| {
                                                    open_editions.call((
                                                        ed_alb_id.clone(),
                                                        ed_alb_artist.clone(),
                                                        ed_alb_title.clone(),
                                                    ));
                                                },
                                                IconDisc3 { size: 14 }
                                                span { "Editions" }
                                                if ed_count > 0 {
                                                    span { class: "tabular-nums-mono text-[10px] opacity-85",
                                                        "{ed_count}"
                                                    }
                                                }
                                            }

                                            // Overflow Menu (`Add to Queue`, `Add to Playlist`, `Share Album`, mobile `Editions`)
                                            div {
                                                class: "relative",
                                                button {
                                                    r#type: "button",
                                                    aria_haspopup: "menu",
                                                    aria_expanded: if album_menu_open() { "true" } else { "false" },
                                                    aria_label: "Album actions",
                                                    title: "Album actions",
                                                    class: "min-w-[40px] min-h-[40px] w-[40px] h-[40px] rounded-full inline-flex items-center justify-center bg-beet-surface-high border border-beet-border-default text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-highest transition-colors cursor-pointer",
                                                    onmounted: move |evt| album_menu_trigger_el.set(Some(MenuTriggerRef(evt.data()))),
                                                    onkeydown: move |evt: KeyboardEvent| {
                                                        if evt.key() == Key::ArrowDown && !album_menu_open() {
                                                            evt.prevent_default();
                                                            album_menu_open.set(true);
                                                        } else if evt.key() == Key::Escape && album_menu_open() {
                                                            evt.prevent_default();
                                                            album_menu_open.set(false);
                                                            restore_focus_to_trigger(album_menu_trigger_el.read().clone());
                                                        }
                                                    },
                                                    onclick: move |_| album_menu_open.toggle(),
                                                    IconMoreHorizontal { size: 18 }
                                                }

                                                if album_menu_open() {
                                                    StudioMenu {
                                                        aria_label: "Album options".to_string(),
                                                        popover_class: "absolute left-0 sm:left-auto sm:right-0 top-full mt-2 z-50 w-52".to_string(),
                                                        trigger_el: album_menu_trigger_el.read().clone(),
                                                        on_close: move |_| album_menu_open.set(false),
                                                        button {
                                                            r#type: "button",
                                                            role: "menuitem",
                                                            disabled: display_tracks.is_empty(),
                                                            class: "w-full flex items-center gap-2.5 px-3 py-2 rounded-[8px] min-h-[38px] text-[13px] text-beet-text-primary hover:bg-beet-surface-highest text-left cursor-pointer transition-colors disabled:opacity-45 disabled:cursor-not-allowed disabled:pointer-events-none",
                                                            onclick: move |_| {
                                                                album_menu_open.set(false);
                                                                for t in tracks_for_queue.iter() {
                                                                    player.enqueue_last(t.clone());
                                                                }
                                                                studio.show_toast(format!("Added {} tracks to queue", tracks_for_queue.len()));
                                                            },
                                                            IconListMusic { size: 14, class: "text-beet-text-secondary".to_string() }
                                                            span { "Add to Queue" }
                                                        }
                                                        button {
                                                            r#type: "button",
                                                            role: "menuitem",
                                                            disabled: alb_ids.is_empty(),
                                                            class: "w-full flex items-center gap-2.5 px-3 py-2 rounded-[8px] min-h-[38px] text-[13px] text-beet-text-primary hover:bg-beet-surface-highest text-left cursor-pointer transition-colors disabled:opacity-45 disabled:cursor-not-allowed disabled:pointer-events-none",
                                                            onclick: move |_| {
                                                                album_menu_open.set(false);
                                                                studio.open_add_to_playlist(alb_name.clone(), alb_ids.clone());
                                                            },
                                                            IconListPlus { size: 14, class: "text-beet-text-secondary".to_string() }
                                                            span { "Add to Playlist" }
                                                        }
                                                        button {
                                                            r#type: "button",
                                                            role: "menuitem",
                                                            disabled: display_tracks.is_empty(),
                                                            class: "w-full flex items-center gap-2.5 px-3 py-2 rounded-[8px] min-h-[38px] text-[13px] text-beet-text-primary hover:bg-beet-surface-highest text-left cursor-pointer transition-colors disabled:opacity-45 disabled:cursor-not-allowed disabled:pointer-events-none",
                                                            onclick: move |_| {
                                                                album_menu_open.set(false);
                                                                studio.open_share_modal(ShareModalTarget::Album {
                                                                    album_id: alb_id_share.clone(),
                                                                    title: alb_name_share.clone(),
                                                                    artist: alb_artist_share.clone(),
                                                                    track_count: alb_track_count,
                                                                });
                                                            },
                                                            IconShare2 { size: 14, class: "text-beet-text-secondary".to_string() }
                                                            span { "Share Album" }
                                                        }
                                                        button {
                                                            r#type: "button",
                                                            role: "menuitem",
                                                            disabled: offline_only,
                                                            class: "sm:hidden w-full flex items-center gap-2.5 px-3 py-2 rounded-[8px] min-h-[38px] text-[13px] text-beet-accent-text hover:bg-beet-surface-highest text-left cursor-pointer transition-colors disabled:opacity-45 disabled:cursor-not-allowed disabled:pointer-events-none",
                                                            onclick: move |_| {
                                                                album_menu_open.set(false);
                                                                open_editions.call((
                                                                    ed_alb_id_menu.clone(),
                                                                    ed_alb_artist_menu.clone(),
                                                                    ed_alb_title_menu.clone(),
                                                                ));
                                                            },
                                                            IconDisc3 { size: 14 }
                                                            span { class: "flex-1", "Editions" }
                                                            if ed_count > 0 {
                                                                span { class: "tabular-nums-mono text-[10px] opacity-85",
                                                                    "{ed_count}"
                                                                }
                                                            }
                                                        }
                                                        div { class: "my-1 border-t border-beet-border-subtle" }
                                                        button {
                                                            r#type: "button",
                                                            role: "menuitem",
                                                            disabled: offline_only || display_tracks.is_empty(),
                                                            class: "w-full flex items-center gap-2.5 px-3 py-2 rounded-[8px] min-h-[38px] text-[13px] text-beet-crimson-text hover:bg-beet-crimson-surface text-left cursor-pointer transition-colors disabled:opacity-45 disabled:cursor-not-allowed disabled:pointer-events-none",
                                                            onclick: move |_| {
                                                                album_menu_open.set(false);
                                                                studio.drop_album(
                                                                    auth,
                                                                    alb_id_delete.clone(),
                                                                    alb_name_delete.clone(),
                                                                    alb_artist_delete.clone(),
                                                                );
                                                            },
                                                            IconTrash2 { size: 14 }
                                                            span { "Delete Album" }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        // Switched Edition Tracklist Panel (when user picks an alternate pressing)
                        if let Some(sel_ed) = active_edition.read().clone() {
                            section { class: "rounded-[16px] bg-beet-surface-low border border-beet-accent/35 p-4 sm:p-5 space-y-4",
                                div { class: "flex flex-wrap items-start justify-between gap-3 border-b border-beet-border-subtle pb-3.5",
                                    div { class: "min-w-0 space-y-1",
                                        div { class: "flex flex-wrap items-center gap-2",
                                            span { class: "tabular-nums-mono text-[10px] font-semibold uppercase tracking-wider px-2 py-0.5 rounded-full bg-beet-accent-surface border border-beet-accent/35 text-beet-accent-text",
                                                "SELECTED EDITION"
                                            }
                                            if let Some(ref yr) = sel_ed.year {
                                                span { class: "tabular-nums-mono text-[11px] text-beet-text-secondary", "{yr}" }
                                            }
                                            if let Some(ref country) = sel_ed.country {
                                                span { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary", "· {country}" }
                                            }
                                            if let Some(ref fmt) = sel_ed.format {
                                                span { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary", "· {fmt}" }
                                            }
                                            span { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary",
                                                "· {sel_ed.track_count} tracks"
                                            }
                                        }
                                        h2 { class: "text-[17px] font-semibold text-beet-text-primary break-words",
                                            "{sel_ed.title}"
                                        }
                                        if let Some(ref disambig) = sel_ed.disambiguation {
                                            p { class: "text-[12px] text-beet-accent-text",
                                                "{disambig}"
                                            }
                                        }
                                    }
                                    div { class: "flex items-center gap-2 shrink-0",
                                        if let Some(det) = edition_detail.read().clone() {
                                            {
                                                let det_dl = det.clone();
                                                let busy = edition_downloading();
                                                rsx! {
                                                    button {
                                                        r#type: "button",
                                                        disabled: busy,
                                                        class: "inline-flex items-center justify-center gap-1.5 min-h-[36px] py-1.5 px-4 rounded-full border border-transparent bg-beet-leaf-solid text-beet-leaf-ink text-[12px] font-semibold hover:brightness-105 disabled:opacity-50 transition-[filter] cursor-pointer",
                                                        onclick: move |_| {
                                                            if *edition_downloading.peek() {
                                                                return;
                                                            }
                                                            edition_downloading.set(true);
                                                            let album_model = det_dl.album.to_album();
                                                            let track_models: Vec<_> = det_dl
                                                                .tracks
                                                                .iter()
                                                                .map(|t| t.to_track())
                                                                .collect();
                                                            let title_toast = album_model.title.clone();
                                                            spawn(async move {
                                                                let query = DownloadQuery::new(track_models).album(album_model);
                                                                match auth.call(api::auto_download(api::AutoDownloadRequest { query })).await {
                                                                    Ok(api::AutoDownloadResult::Accepted { .. }) => {
                                                                        studio.show_toast(format!("Queued download for \"{title_toast}\""));
                                                                        studio.downloads_drawer_open.set(true);
                                                                    }
                                                                    Ok(api::AutoDownloadResult::Error(f)) => {
                                                                        studio.show_toast(format!("Download failed: {}", f.message));
                                                                    }
                                                                    Err(err) => {
                                                                        studio.show_toast(format!("Download failed: {}", friendly_error(&err)));
                                                                    }
                                                                }
                                                                edition_downloading.set(false);
                                                            });
                                                        },
                                                        if busy {
                                                            IconLoader { size: 13 }
                                                        } else {
                                                            IconDownload { size: 13 }
                                                        }
                                                        span { "Download Edition" }
                                                    }
                                                }
                                            }
                                        }
                                        button {
                                            r#type: "button",
                                            class: "inline-flex items-center justify-center gap-1 min-h-[36px] py-1.5 px-3 rounded-full bg-beet-surface hover:bg-beet-surface-high border border-beet-border-subtle text-[12px] text-beet-text-secondary hover:text-beet-text-primary transition-colors cursor-pointer",
                                            onclick: move |_| {
                                                active_edition.set(None);
                                                edition_detail.set(None);
                                                edition_detail_error.set(None);
                                            },
                                            IconX { size: 13 }
                                            span { "Close" }
                                        }
                                    }
                                }

                                if edition_detail_loading() {
                                    div { class: "py-6 flex items-center justify-center gap-2 text-beet-text-tertiary text-[12px]",
                                        IconLoader { size: 15, class: "text-beet-leaf-text".to_string() }
                                        span { "Loading edition tracklist..." }
                                    }
                                } else if let Some(ref err) = edition_detail_error() {
                                    p { class: "rounded-[8px] bg-beet-crimson-surface border border-beet-crimson-text/30 px-3.5 py-2.5 text-[12px] text-beet-crimson-text",
                                        "{err}"
                                    }
                                } else if let Some(det) = edition_detail.read().clone() {
                                    if det.tracks.is_empty() {
                                        p { class: "text-[12px] text-beet-text-tertiary py-3 text-center",
                                            "No audio tracks listed for this edition."
                                        }
                                    } else {
                                        ul { class: "list-none p-0 space-y-1",
                                            for (idx, trk) in det.tracks.iter().enumerate() {
                                                li {
                                                    key: "ed-trk-{trk.id}-{idx}",
                                                    class: "flex items-center justify-between gap-3 px-2.5 py-1.5 rounded-[8px] bg-beet-surface/60 text-[13px]",
                                                    div { class: "flex items-center gap-2.5 min-w-0",
                                                        TrackIndex {
                                                            number: (idx + 1) as u32,
                                                            class: "text-[11px]".to_string(),
                                                        }
                                                        span { class: "text-beet-text-primary truncate", "{trk.title}" }
                                                    }
                                                    if let Some(ref dur) = trk.duration {
                                                        span { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary shrink-0",
                                                            "{dur}"
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        if editions_open() {
                            AlbumEditionsPickerModal {
                                album_title: alb.name.clone(),
                                album_artist: alb.artist.clone(),
                                active_edition_id: active_edition.read().as_ref().map(|e| e.id.clone()),
                                editions: editions_list.read().clone(),
                                loading: editions_loading(),
                                error: editions_error(),
                                on_select: move |edition: AlbumEdition| {
                                    editions_open.set(false);
                                    let edition_id = edition.id.clone();
                                    active_edition.set(Some(edition));
                                    edition_detail.set(None);
                                    edition_detail_error.set(None);
                                    edition_detail_loading.set(true);
                                    let next_req = edition_detail_req_id.peek().wrapping_add(1);
                                    edition_detail_req_id.set(next_req);
                                    spawn(async move {
                                        let res = auth
                                            .call(api::find_catalog_album(api::AlbumQuery { id: edition_id }))
                                            .await;
                                        if *edition_detail_req_id.peek() != next_req {
                                            return;
                                        }
                                        match res {
                                            Ok(det) => {
                                                edition_detail.set(Some(det));
                                                edition_detail_error.set(None);
                                            }
                                            Err(err) => {
                                                edition_detail_error.set(Some(friendly_error(&err)));
                                            }
                                        }
                                        edition_detail_loading.set(false);
                                    });
                                },
                                on_close: move |_| editions_open.set(false),
                            }
                        }

                        div { class: "space-y-1", role: "list", aria_label: "Album tracks",
                            for (idx, track) in display_tracks.iter().enumerate() {
                                {
                                    let all = display_tracks.clone();
                                    let row_album_id = alb.id.clone();
                                    let t_next = track.clone();
                                    let t_queue = track.clone();
                                    let t_pl = track.clone();
                                    let t_star = track.clone();
                                    let t_rate = track.clone();
                                    let t_share = track.clone();
                                    let t_inspect = track.clone();
                                    let t_drop = track.clone();
                                    let on_drop_library = (!offline_only).then(|| {
                                        EventHandler::new(move |()| {
                                            studio.drop_track(auth, player, t_drop.clone());
                                        })
                                    });
                                    let row_state = if offline_only && !track.is_offline_cached {
                                        TrackRowState::OfflineUnavailable
                                    } else {
                                        TrackRowState::Owned {
                                            is_offline_cached: track.is_offline_cached,
                                            starred: track.starred,
                                            rating: track.rating,
                                        }
                                    };
                                    rsx! {
                                        TrackRow {
                                            key: "alb-det-{idx}-{track.id}",
                                            track_number: Some((idx + 1) as u32),
                                            title: track.title.clone(),
                                            artist: track.artist.clone(),
                                            album: track.album.clone(),
                                            cover_art_url: track.cover_art_url.clone(),
                                            duration_secs: track.duration_secs,
                                            codec_badge: track.codec_badge.clone(),
                                            is_playing: player.is_track_playing(&track.id),
                                            state: row_state,
                                            on_play: move |_| {
                                                player.play_queue(all.clone(), idx);
                                                player.set_album_source(Some(row_album_id.clone()));
                                            },
                                            on_play_next: move |_| {
                                                player.enqueue_next(t_next.clone());
                                                studio.show_toast(format!("Playing \"{}\" next", t_next.title));
                                            },
                                            on_add_to_queue: move |_| {
                                                player.enqueue_last(t_queue.clone());
                                                studio.show_toast(format!("Added \"{}\" to queue", t_queue.title));
                                            },
                                            on_add_to_playlist: move |_| {
                                                studio.open_add_to_playlist(t_pl.title.clone(), vec![t_pl.id.clone()]);
                                            },
                                            on_artist_click: move |artist| studio.navigate_to_artist(nav, artist),
                                            on_star: move |next| studio.star_track(auth, player, t_star.clone(), next),
                                            on_rate: move |r| studio.rate_track(auth, player, t_rate.clone(), r),
                                            on_share: move |_| studio.open_share_track(&t_share),
                                            on_inspect: move |_| studio.inspect_track(auth, t_inspect.clone()),
                                            on_drop: on_drop_library,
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

/// Dedicated Artist Detail route (`/artist/:id`).
#[component]
pub fn ArtistDetailPage(id: String) -> Element {
    let auth = use_auth();
    let player = use_player();
    let mut studio = use_studio();
    let nav = use_navigator();

    let mut target_id = use_signal(|| id.clone());
    let route_just_changed = *target_id.peek() != id;
    if route_just_changed {
        target_id.set(id.clone());
    }

    let mut artist = use_signal(|| None::<SubsonicArtistSummary>);
    let mut albums = use_signal(Vec::<SubsonicAlbumSummary>::new);
    let mut loading = use_signal(|| true);
    let mut radio_busy = use_signal(|| false);
    let mut art_failed = use_signal(|| false);
    let mut error = use_signal(|| None::<String>);
    let mut req_id = use_signal(|| 0u64);
    let mut last_loaded_id = use_signal(|| None::<String>);
    let mut open_album_menu = use_signal(|| None::<String>);
    let mut album_menu_triggers = use_hook(|| CopyValue::new(HashMap::<String, MenuTriggerRef>::new()));

    use_effect(move || {
        let artist_id = target_id();
        let _lib_rev = (studio.library_rev)();
        let route_changed = last_loaded_id.peek().as_deref() != Some(artist_id.as_str());
        let has_existing = !route_changed && artist.peek().is_some();
        if route_changed {
            last_loaded_id.set(Some(artist_id.clone()));
            artist.set(None);
            albums.set(Vec::new());
            error.set(None);
            art_failed.set(false);
            radio_busy.set(false);
            open_album_menu.set(None);
        }
        let boot = studio.bootstrap.read().clone();
        let boot_loaded = (studio.bootstrap_loaded)();
        let Some(boot) = boot else {
            if boot_loaded {
                if !has_existing {
                    error.set(Some(
                        "Failed to load server configuration. Try refreshing.".to_string(),
                    ));
                }
                loading.set(false);
            } else if !has_existing {
                loading.set(true);
            }
            return;
        };
        let Some(info) = boot.navidrome else {
            let next_req = req_id.peek().wrapping_add(1);
            req_id.set(next_req);
            artist.set(None);
            albums.set(Vec::new());
            error.set(Some(
                "Connect Navidrome in Settings to view artists.".to_string(),
            ));
            loading.set(false);
            return;
        };
        let next_req = req_id.peek().wrapping_add(1);
        req_id.set(next_req);
        if !has_existing {
            loading.set(true);
            error.set(None);
        }
        spawn(async move {
            match fetch_artist_detail(&info, &artist_id).await {
                Ok(Some((art, list))) => {
                    if *req_id.peek() == next_req {
                        if artist.peek().as_ref() != Some(&art) {
                            artist.set(Some(art));
                        }
                        if *albums.peek() != list {
                            albums.set(list);
                        }
                        if error.peek().is_some() {
                            error.set(None);
                        }
                        if *loading.peek() {
                            loading.set(false);
                        }
                    }
                }
                Ok(None) => {
                    if *req_id.peek() == next_req {
                        artist.set(None);
                        albums.set(Vec::new());
                        error.set(Some("Artist not found.".to_string()));
                        loading.set(false);
                    }
                }
                Err(e) => {
                    if *req_id.peek() == next_req {
                        if !has_existing {
                            error.set(Some(e));
                        }
                        loading.set(false);
                    }
                }
            }
        });
    });

    let play_album = use_callback(move |(album_id, album_name): (String, String)| {
        let Some(info) = studio.navidrome_info() else {
            return;
        };
        spawn(async move {
            match fetch_album_tracks(&info, &album_id).await {
                Ok(mut list) if !list.is_empty() => {
                    for t in &mut list {
                        studio.apply_curation_overrides(t);
                    }
                    player.play_queue(list, 0);
                    player.set_album_source(Some(album_id));
                }
                _ => {
                    studio.show_toast(format!("No playable tracks found in {album_name}"));
                }
            }
        });
    });

    let is_stale = route_just_changed || last_loaded_id.read().as_deref() != Some(id.as_str());

    rsx! {
        div { class: "space-y-6",
            DetailBackPill {}

            if is_stale || (loading() && artist.read().is_none()) {
                DetailPageSkeleton {
                    round_art: true,
                    label: "Loading artist".to_string(),
                }
            } else if let Some(err) = error() {
                div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-8 text-center space-y-2",
                    p { class: "text-[14px] font-semibold text-beet-text-primary",
                        "Could not load artist"
                    }
                    p { class: "text-[13px] text-beet-text-secondary", "{err}" }
                }
            } else if let Some(art) = artist.read().clone() {
                {
                    let art_name_radio = art.name.clone();
                    let art_name_search = art.name.clone();
                    let offline_only = player.offline_only();
                    let deleted_albums = studio.deleted_album_ids.read().clone();
                    let alb_list: Vec<SubsonicAlbumSummary> = albums
                        .read()
                        .iter()
                        .filter(|a| !deleted_albums.iter().any(|d| d == &a.id))
                        .cloned()
                        .collect();

                    rsx! {
                        section { class: "rounded-[16px] bg-beet-surface-low border border-beet-border-subtle p-5 sm:p-6 flex flex-col sm:flex-row items-start sm:items-center gap-5",
                            div { class: "w-28 h-28 sm:w-32 sm:h-32 rounded-full overflow-hidden bg-beet-surface border border-beet-border-subtle flex items-center justify-center shrink-0 shadow-xl",
                                if let Some(url) = art.cover_art_url.as_deref().filter(|_| !art_failed()) {
                                    img {
                                        src: "{url}",
                                        alt: "{art.name}",
                                        class: "w-full h-full object-cover",
                                        onerror: move |_| art_failed.set(true),
                                    }
                                } else {
                                    IconUser { size: 38, class: "text-beet-text-disabled".to_string() }
                                }
                            }

                            div { class: "flex-1 min-w-0 space-y-2.5",
                                span { class: "tabular-nums-mono text-[10px] font-semibold uppercase tracking-wider px-2 py-0.5 rounded-full bg-beet-surface border border-beet-border-subtle text-beet-text-tertiary",
                                    "ARTIST"
                                }
                                h1 { class: "text-2xl sm:text-[32px] font-bold tracking-[-0.025em] leading-[1.12] text-beet-text-primary break-words",
                                    "{art.name}"
                                }
                                p { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary",
                                    if alb_list.len() == 1 {
                                        "1 ALBUM IN LIBRARY"
                                    } else {
                                        "{alb_list.len()} ALBUMS IN LIBRARY"
                                    }
                                }

                                div { class: "flex flex-wrap items-center gap-2.5 pt-1",
                                    button {
                                        r#type: "button",
                                        disabled: radio_busy(),
                                        class: "inline-flex items-center justify-center gap-2 min-h-[40px] py-2 px-5 rounded-full border border-transparent bg-beet-leaf-solid text-beet-leaf-ink text-[14px] font-semibold hover:brightness-105 disabled:opacity-45 disabled:cursor-not-allowed disabled:pointer-events-none transition-[color,background-color,border-color,filter] cursor-pointer",
                                        onclick: move |_| {
                                            if radio_busy() {
                                                return;
                                            }
                                            radio_busy.set(true);
                                            let artist_name = art_name_radio.clone();
                                            spawn(async move {
                                                let req = SeedRadioRequest {
                                                    seed_song_id: None,
                                                    seed_artist: Some(artist_name.clone()),
                                                    seed_track: None,
                                                    seed_artist_mbid: None,
                                                    limit: Some(25),
                                                };
                                                match auth.call(api::start_seed_radio(req)).await {
                                                    Ok(res) => {
                                                        let nav_info = studio.navidrome_info();
                                                        let queue: Vec<PlayerTrack> = res
                                                            .owned_tracks
                                                            .into_iter()
                                                            .map(|t| {
                                                                let cover_id = t
                                                                    .cover_art_id
                                                                    .clone()
                                                                    .filter(|s| !s.trim().is_empty())
                                                                    .unwrap_or_else(|| t.song_id.clone());
                                                                let cover = nav_info
                                                                    .as_ref()
                                                                    .map(|_| web_cover_art_url(&cover_id, 256));
                                                                let reason_label = t
                                                                    .reason_label
                                                                    .clone()
                                                                    .filter(|s| !s.trim().is_empty())
                                                                    .or_else(|| Some(ui::format_candidate_reason(&t.reason)));
                                                                let mut pt = PlayerTrack {
                                                                    id: t.song_id.clone(),
                                                                    title: t.title,
                                                                    artist: t.artist,
                                                                    album: t.album,
                                                                    cover_art_url: cover,
                                                                    cover_art_id: Some(cover_id),
                                                                    duration_secs: t.duration,
                                                                    starred: t.starred,
                                                                    rating: t.rating.unwrap_or(0).min(5),
                                                                    suffix: t.suffix,
                                                                    content_type: t.content_type,
                                                                    reason_label,
                                                                    replay_gain: t.replay_gain,
                                                                    origin: shared::endless::QueueItemOrigin::Manual,
                                                                    ..Default::default()
                                                                };
                                                                studio.apply_curation_overrides(&mut pt);
                                                                pt
                                                            })
                                                            .collect();
                                                        if queue.is_empty() {
                                                            studio.show_toast(format!("No tracks matched {artist_name} radio."));
                                                        } else {
                                                            let current_track = player
                                                                .state_signal()
                                                                .peek()
                                                                .current_track
                                                                .clone();
                                                            let matches_current = current_track.as_ref().is_some_and(|ct| {
                                                                let cur = ct.id.trim();
                                                                !cur.is_empty()
                                                                    && (ct.artist.trim().eq_ignore_ascii_case(artist_name.trim())
                                                                        || queue.iter().any(|t| t.id.trim() == cur))
                                                            });
                                                            if matches_current {
                                                                let cur = current_track
                                                                    .as_ref()
                                                                    .map(|t| t.id.trim())
                                                                    .unwrap_or_default();
                                                                let upcoming: Vec<PlayerTrack> = queue
                                                                    .into_iter()
                                                                    .filter(|t| t.id.trim() != cur)
                                                                    .collect();
                                                                if upcoming.is_empty() {
                                                                    studio.show_toast("No additional tracks found for radio");
                                                                } else {
                                                                    let count = upcoming.len();
                                                                    player.replace_upcoming(upcoming);
                                                                    if player.remote_device_id().is_none() {
                                                                        studio.show_toast(format!(
                                                                            "{artist_name} radio queued ({count} tracks)"
                                                                        ));
                                                                    }
                                                                }
                                                            } else {
                                                                player.play_queue(queue, 0);
                                                                if player.remote_device_id().is_none() {
                                                                    studio.show_toast(format!("Playing {artist_name} radio"));
                                                                }
                                                            }
                                                        }
                                                    }
                                                    Err(err) => {
                                                        studio.show_toast(format!("Radio failed: {}", friendly_error(&err)));
                                                    }
                                                }
                                                radio_busy.set(false);
                                            });
                                        },
                                        if radio_busy() {
                                            IconLoader { size: 15 }
                                        } else {
                                            IconRadio { size: 15 }
                                        }
                                        span { "Start Artist Radio" }
                                    }
                                    button {
                                        r#type: "button",
                                        class: "inline-flex items-center justify-center gap-1.5 min-h-[40px] py-2 px-4 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:bg-beet-surface-highest text-[13px] font-medium transition-colors cursor-pointer",
                                        onclick: move |_| {
                                            nav.push(Route::SearchPage {
                                                query: crate::views::SearchRouteQuery::with_query(
                                                    art_name_search.clone(),
                                                ),
                                            });
                                        },
                                        IconSearch { size: 14 }
                                        span { "Search Catalog" }
                                    }
                                }
                            }
                        }

                        if alb_list.is_empty() {
                            div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-8 text-center text-[13px] text-beet-text-secondary",
                                "No albums found in your library for this artist."
                            }
                        } else {
                            section { class: "space-y-3",
                                h2 { class: "text-[17px] font-semibold text-beet-text-primary",
                                    "Albums"
                                }
                                div { class: "grid grid-cols-2 sm:grid-cols-3 lg:grid-cols-4 gap-4",
                                    for alb in alb_list {
                                        {
                                            let aid_play = alb.id.clone();
                                            let aname_play = alb.name.clone();
                                            let aid_mount = alb.id.clone();
                                            let aid_menu_btn = alb.id.clone();
                                            let aid_menu_key = alb.id.clone();
                                            let aid_menu_play = alb.id.clone();
                                            let aname_menu_play = alb.name.clone();
                                            let aid_del = alb.id.clone();
                                            let aname_del = alb.name.clone();
                                            let aartist_del = alb.artist.clone();
                                            let is_menu_open = open_album_menu.read().as_deref() == Some(alb.id.as_str());
                                            let trigger_ref = album_menu_triggers.read().get(&alb.id).cloned();
                                            let track_word = if alb.song_count == 1 { "track" } else { "tracks" };
                                            rsx! {
                                                article {
                                                    key: "art-alb-{alb.id}",
                                                    class: "group relative rounded-[12px] bg-beet-surface hover:bg-beet-surface-high border border-beet-border-subtle hover:border-beet-border-default p-3 text-left transition-colors space-y-2.5",
                                                    div { class: "aspect-square rounded-[8px] overflow-hidden bg-beet-surface-low flex items-center justify-center relative",
                                                        CoverImage {
                                                            src: alb.cover_art_url.clone(),
                                                            alt: alb.name.clone(),
                                                            kind: ArtFallbackKind::Album,
                                                            icon_size: 28,
                                                        }
                                                        button {
                                                            r#type: "button",
                                                            aria_label: format!("Play {}", alb.name),
                                                            title: format!("Play {}", alb.name),
                                                            class: "hidden [@media(hover:hover)]:md:flex absolute bottom-2 right-2 z-10 min-w-[36px] min-h-[36px] w-[36px] h-[36px] rounded-full bg-beet-leaf-solid text-beet-leaf-ink items-center justify-center opacity-0 group-hover:opacity-100 focus-visible:opacity-100 hover:scale-105 transition-[opacity,transform] shadow-lg cursor-pointer",
                                                            onclick: move |_| {
                                                                play_album.call((aid_play.clone(), aname_play.clone()));
                                                            },
                                                            IconPlay { size: 15, filled: true, class: "ml-0.5".to_string() }
                                                        }
                                                    }
                                                    div { class: "flex items-start justify-between gap-1.5",
                                                        div { class: "min-w-0 flex-1",
                                                            Link {
                                                                to: Route::AlbumDetailPage { id: alb.id.clone() },
                                                                class: "block text-[14px] font-semibold text-beet-text-primary truncate rounded-[4px] after:absolute after:inset-0 after:content-[''] after:rounded-[12px]",
                                                                "{alb.name}"
                                                            }
                                                            p { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary truncate",
                                                                if let Some(yr) = alb.year {
                                                                    "{yr} · {alb.song_count} {track_word}"
                                                                } else {
                                                                    "{alb.song_count} {track_word}"
                                                                }
                                                            }
                                                        }
                                                        div { class: "relative shrink-0",
                                                            button {
                                                                r#type: "button",
                                                                aria_haspopup: "menu",
                                                                aria_expanded: if is_menu_open { "true" } else { "false" },
                                                                aria_label: format!("Actions for {}", alb.name),
                                                                title: format!("Actions for {}", alb.name),
                                                                class: "relative z-10 min-w-[32px] min-h-[32px] w-[32px] h-[32px] rounded-[8px] inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface-highest transition-colors cursor-pointer",
                                                                onmounted: move |evt| {
                                                                    album_menu_triggers.write().insert(aid_mount.clone(), MenuTriggerRef(evt.data()));
                                                                },
                                                                onkeydown: move |evt: KeyboardEvent| {
                                                                    if evt.key() == Key::ArrowDown && !is_menu_open {
                                                                        evt.prevent_default();
                                                                        open_album_menu.set(Some(aid_menu_key.clone()));
                                                                    } else if evt.key() == Key::Escape && is_menu_open {
                                                                        evt.prevent_default();
                                                                        open_album_menu.set(None);
                                                                        restore_focus_to_trigger(album_menu_triggers.read().get(&aid_menu_key).cloned());
                                                                    }
                                                                },
                                                                onclick: move |_| {
                                                                    if open_album_menu.peek().as_deref() == Some(aid_menu_btn.as_str()) {
                                                                        open_album_menu.set(None);
                                                                    } else {
                                                                        open_album_menu.set(Some(aid_menu_btn.clone()));
                                                                    }
                                                                },
                                                                IconMoreHorizontal { size: 16 }
                                                            }
                                                            if is_menu_open {
                                                                StudioMenu {
                                                                    aria_label: format!("Options for {}", alb.name),
                                                                    popover_class: "absolute right-0 top-full mt-1 z-50 w-44".to_string(),
                                                                    trigger_el: trigger_ref,
                                                                    on_close: move |_| open_album_menu.set(None),
                                                                    button {
                                                                        r#type: "button",
                                                                        role: "menuitem",
                                                                        class: "w-full flex items-center gap-2.5 px-2.5 py-2 rounded-[8px] min-h-[38px] text-[13px] text-beet-text-primary hover:bg-beet-surface-highest text-left cursor-pointer transition-colors",
                                                                        onclick: move |_| {
                                                                            open_album_menu.set(None);
                                                                            play_album.call((aid_menu_play.clone(), aname_menu_play.clone()));
                                                                        },
                                                                        IconPlay { size: 14, class: "text-beet-text-secondary".to_string() }
                                                                        span { "Play Album" }
                                                                    }
                                                                    div { class: "my-1 border-t border-beet-border-subtle" }
                                                                    button {
                                                                        r#type: "button",
                                                                        role: "menuitem",
                                                                        disabled: offline_only,
                                                                        class: "w-full flex items-center gap-2.5 px-2.5 py-2 rounded-[8px] min-h-[38px] text-[13px] text-beet-crimson-text hover:bg-beet-crimson-surface text-left cursor-pointer transition-colors disabled:opacity-45 disabled:cursor-not-allowed disabled:pointer-events-none",
                                                                        onclick: move |_| {
                                                                            open_album_menu.set(None);
                                                                            studio.drop_album(
                                                                                auth,
                                                                                aid_del.clone(),
                                                                                aname_del.clone(),
                                                                                aartist_del.clone(),
                                                                            );
                                                                        },
                                                                        IconTrash2 { size: 14 }
                                                                        span { "Delete Album" }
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
        }
    }
}
