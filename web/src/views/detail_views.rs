//! Dedicated URL detail routes for Navidrome entities:
//! - `/playlist/:id` (`PlaylistDetailPage`) with full CRUD & track reordering
//! - `/album/:id` (`AlbumDetailPage`)
//! - `/artist/:id` (`ArtistDetailPage`)

use std::collections::HashMap;
use std::rc::Rc;

use dioxus::prelude::*;
use shared::download::DownloadQuery;
use shared::metadata::{AlbumEdition, CatalogAlbumDetail};
use shared::recommendation::SeedRadioRequest;
use soulbeet_i18n::{use_i18n, use_locale_signal, Locale, Translator};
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

/// Dioxus reuses a detail component when only its route parameter changes.
#[derive(Clone, Copy)]
pub(super) struct DetailRoute {
    pub(super) target: Signal<String>,
    started: Signal<Option<String>>,
    request: Signal<u64>,
}

pub(super) fn use_detail_route(id: &str) -> DetailRoute {
    let mut route = DetailRoute {
        target: use_signal(|| id.to_owned()),
        started: use_signal(|| None),
        request: use_signal(|| 0),
    };
    if route.target.peek().as_str() != id {
        // Invalidate the previous fetch before the new route's effect runs.
        route.next_request();
        route.target.set(id.to_owned());
    }
    route
}

impl DetailRoute {
    /// Subscribe the load effect to navigation and distinguish it from a refresh.
    pub(super) fn start_load(mut self) -> (String, bool) {
        let target = (self.target)();
        let changed = self.started.peek().as_deref() != Some(target.as_str());
        if changed {
            self.started.set(Some(target.clone()));
        }
        (target, changed)
    }

    pub(super) fn show_placeholder(self, loading: bool) -> bool {
        // Read both the loading state (at the call site) and the effect's target
        // on every render. Short-circuiting either can strand the placeholder.
        self.started.read().as_deref() != Some(self.target.peek().as_str()) || loading
    }

    pub(super) fn next_request(mut self) -> u64 {
        let next = self.request.peek().wrapping_add(1);
        self.request.set(next);
        next
    }

    pub(super) fn is_current(self, request: u64) -> bool {
        *self.request.peek() == request
    }
}

/// History-aware Back pill for detail views: navigates back through browser history when
/// the user arrived from another in-app view, and falls back to `fallback_route`
/// (defaulting to `Route::LibraryPage`) when opened via a direct deep link.
#[component]
pub(crate) fn DetailBackPill(
    #[props(default)] fallback_route: Option<Route>,
    #[props(default)] fallback_label: Option<&'static str>,
) -> Element {
    let t = use_i18n();
    let nav = use_navigator();
    let back_history = try_use_context::<super::studio_shell::StudioBackHistory>();
    let has_in_app_back = back_history.is_some_and(|h| h.0.read().len() > 1);
    let fallback_label = fallback_label.unwrap_or_else(|| t.library_title());
    let label = if has_in_app_back {
        t.modal_back()
    } else {
        fallback_label
    };
    let aria = if has_in_app_back {
        t.library_go_back_aria().to_string()
    } else {
        t.library_back_to_aria(fallback_label)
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
    #[props(default)] label: String,
) -> Element {
    let t = use_i18n();
    let label = if label.is_empty() {
        t.library_loading_details_aria().to_string()
    } else {
        label
    };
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
    let t = use_i18n();
    let locale_sig = use_locale_signal();
    let auth = use_auth();
    let player = use_player();
    let mut studio = use_studio();
    let nav = use_navigator();

    let route = use_detail_route(&id);

    let mut summary = use_signal(|| None::<SubsonicPlaylistSummary>);
    let mut tracks = use_signal(Vec::<PlayerTrack>::new);
    let mut loading = use_signal(|| true);
    let mut error = use_signal(|| None::<String>);
    let mut menu_open = use_signal(|| false);
    let mut menu_trigger_el = use_signal(|| None::<MenuTriggerRef>);
    let mut confirm_delete_open = use_signal(|| false);
    let mut busy_mutation = use_signal(|| false);
    let mut reload_tick = use_signal(|| 0u64);

    use_effect(move || {
        let (pid, route_changed) = route.start_load();
        let _tick = reload_tick();
        let _pl_rev = (studio.playlists_rev)();
        let _lib_rev = (studio.library_rev)();
        // A pending edit will request a fresh read when it settles.
        if !route_changed && *busy_mutation.peek() {
            return;
        }
        let has_existing = !route_changed && summary.peek().is_some();
        if route_changed {
            summary.set(None);
            tracks.set(Vec::new());
            error.set(None);
            menu_open.set(false);
            confirm_delete_open.set(false);
            busy_mutation.set(false);
        }
        let next_req = route.next_request();
        let boot = studio.bootstrap.read().clone();
        let boot_loaded = (studio.bootstrap_loaded)();
        let t_eff = Translator::new(locale_sig.map(|s| *s.peek()).unwrap_or(Locale::En));
        let Some(boot) = boot else {
            if boot_loaded {
                if !has_existing {
                    error.set(Some(t_eff.library_err_server_config().to_string()));
                }
                loading.set(false);
            } else if !has_existing {
                loading.set(true);
            }
            return;
        };
        let Some(info) = boot.navidrome else {
            summary.set(None);
            tracks.set(Vec::new());
            error.set(Some(t_eff.library_connect_view_playlists().to_string()));
            loading.set(false);
            return;
        };
        if !has_existing {
            loading.set(true);
            error.set(None);
        }
        spawn(async move {
            match fetch_playlist_detail(&info, &pid).await {
                Ok(Some((mut pl, list))) => {
                    if route.is_current(next_req) {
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
                    if route.is_current(next_req) {
                        summary.set(None);
                        tracks.set(Vec::new());
                        error.set(Some(t_eff.library_playlist_not_found().to_string()));
                        loading.set(false);
                    }
                }
                Err(e) => {
                    if route.is_current(next_req) {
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
        let pid = route.target.peek().clone();
        let request = route.next_request();
        spawn(async move {
            match auth.call(api::delete_playlist(pid.clone())).await {
                Ok(()) => {
                    studio.playlists.write().retain(|p| p.id != pid);
                    studio.refresh_playlists();
                    studio.show_toast(t.library_playlist_deleted_toast());
                    if route.is_current(request) {
                        confirm_delete_open.set(false);
                        nav.push(Route::LibraryPage { tab: None });
                    }
                }
                Err(err) => {
                    studio.show_toast(t.library_err_delete_playlist(friendly_error(&err)));
                }
            }
            if route.is_current(request) {
                busy_mutation.set(false);
            }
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

    // Keep one snapshot for the whole page, including each row's play and
    // edit handlers. Capture the displayed order, before any optimistic move.
    let display_tracks = Rc::new(display_tracks);
    let shown = display_tracks.clone();
    let shown_id = id.clone();
    let edit_entry = use_callback(move |(from, to): (usize, Option<usize>)| {
        if *busy_mutation.peek() || *route.target.peek() != shown_id {
            return;
        }
        let expected: Vec<_> = shown.iter().map(|t| t.id.clone()).collect();
        if from >= expected.len()
            || to.is_some_and(|target| target >= expected.len())
            || !tracks.peek().iter().map(|t| &t.id).eq(expected.iter())
        {
            studio.show_toast(t.library_playlist_changed_toast());
            reload_tick += 1;
            return;
        }
        let before = tracks.peek().clone();
        let mut next = before.clone();
        let removed = if let Some(target) = to {
            next.swap(from, target);
            None
        } else {
            Some(next.remove(from).title)
        };
        let request = route.next_request();
        busy_mutation.set(true);
        tracks.set(next);
        let pid = shown_id.clone();
        spawn(async move {
            let result = auth
                .call(api::edit_playlist_entry(pid.clone(), expected, from, to))
                .await;
            let still_here = route.is_current(request);
            match result {
                Ok(updated) => {
                    studio.sync_playlist_count(&pid, updated.song_count);
                    studio.refresh_playlists();
                    if let Some(title) = removed {
                        studio.show_toast(t.library_removed_from_playlist_toast(&title));
                    }
                }
                Err(err) => {
                    if still_here {
                        tracks.set(before);
                    }
                    studio.show_toast(t.library_err_update_playlist(friendly_error(&err)));
                }
            }
            if still_here {
                busy_mutation.set(false);
                reload_tick += 1;
            }
        });
    });

    rsx! {
        div { class: "space-y-6",
            div { class: "flex items-center justify-between gap-2",
                DetailBackPill {}
            }

            if route.show_placeholder(loading() && summary.read().is_none()) {
                DetailPageSkeleton { label: t.library_loading_playlist_aria().to_string() }
            } else if let Some(err) = error() {
                div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-8 text-center space-y-2",
                    p { class: "text-[14px] font-semibold text-beet-text-primary",
                        "{t.library_err_load_playlist()}"
                    }
                    p { class: "text-[13px] text-beet-text-secondary", "{err}" }
                }
            } else if let Some(pl) = summary.read().clone() {
                {
                    let is_static_editable = !pl.is_smart && !pl.category.is_soulbeet_mix();
                    let can_edit_entries = is_static_editable && !offline_only && !busy_mutation();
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
                                        if let Some(tag) = pl.category.badge_label_localized(t) {
                                            "{t.library_tag_playlist_upper(tag)}"
                                        } else {
                                            "{t.library_playlist_upper()}"
                                        }
                                    }
                                    if pl.public {
                                        span { class: "tabular-nums-mono text-[10px] font-semibold uppercase tracking-wider px-2 py-0.5 rounded-full bg-beet-leaf-surface border border-beet-leaf-solid/25 text-beet-leaf-text",
                                            "{t.library_public_upper()}"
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

                                p { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary",
                                    "{t.library_track_count_upper(display_tracks.len() as u64)}"
                                    if total_secs > 0 {
                                        " · {format_duration(total_secs)}"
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
                                                player.play_queue(tracks_for_play.as_ref().clone(), 0);
                                                player.set_playback_source(
                                                    src_slug_play.clone(),
                                                    Some(src_pid_play.clone()),
                                                );
                                            }
                                        },
                                        IconPlay { size: 15, filled: true, class: "ml-0.5".to_string() }
                                        span { "{t.player_play()}" }
                                    }

                                    button {
                                        r#type: "button",
                                        disabled: display_tracks.is_empty(),
                                        class: "inline-flex items-center justify-center gap-1.5 min-h-[40px] py-2 px-4 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:bg-beet-surface-highest text-[13px] font-medium disabled:opacity-45 disabled:cursor-not-allowed disabled:pointer-events-none transition-colors cursor-pointer",
                                        onclick: move |_| {
                                            if !tracks_for_shuffle.is_empty() {
                                                player.play_queue_shuffled(tracks_for_shuffle.as_ref().clone());
                                                player.set_playback_source(
                                                    src_slug_shuffle.clone(),
                                                    Some(src_pid_shuffle.clone()),
                                                );
                                            }
                                        },
                                        IconShuffle { size: 14 }
                                        span { "{t.player_shuffle()}" }
                                    }

                                    // Overflow Menu (`Rename / Edit`, `Duplicate`, `Delete Playlist`)
                                    div {
                                        class: "relative",
                                        button {
                                            r#type: "button",
                                            aria_haspopup: "menu",
                                            aria_expanded: if menu_open() { "true" } else { "false" },
                                            aria_label: t.library_playlist_actions(),
                                            title: t.library_playlist_actions(),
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
                                                aria_label: t.library_playlist_options().to_string(),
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
                                                        span { "{t.library_rename_edit()}" }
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
                                                        let request = route.next_request();
                                                        let copy_name = t.library_copy_suffix(&pl_for_dup.name);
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
                                                                    studio.show_toast(t.library_duplicated_toast(&created.name));
                                                                    if route.is_current(request) {
                                                                        nav.push(Route::PlaylistDetailPage { id: created.id });
                                                                    }
                                                                }
                                                                Err(err) => {
                                                                    studio.show_toast(t.library_duplicate_failed(friendly_error(&err)));
                                                                }
                                                            }
                                                            if route.is_current(request) {
                                                                busy_mutation.set(false);
                                                            }
                                                        });
                                                    },
                                                    IconCopy { size: 14, class: "text-beet-text-secondary".to_string() }
                                                    span { "{t.library_duplicate()}" }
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
                                                        span { "{t.library_delete_playlist()}" }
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
                                "{t.library_playlist_empty_hint()}"
                            }
                        } else {
                            div { class: "space-y-1", role: "list", aria_label: t.library_playlist_tracks_aria(),
                                aria_busy: busy_mutation(),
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
                                        let row_state = if offline_only && !track.is_offline_cached {
                                            TrackRowState::OfflineUnavailable
                                        } else {
                                            TrackRowState::Owned {
                                                is_offline_cached: track.is_offline_cached,
                                                starred: track.starred,
                                                rating: track.rating,
                                            }
                                        };

                                        let on_move_up = (can_edit_entries && idx > 0).then(|| {
                                            EventHandler::new(move |()| edit_entry.call((idx, Some(idx - 1))))
                                        });
                                        let on_move_down = (can_edit_entries && idx + 1 < total_len).then(|| {
                                            EventHandler::new(move |()| edit_entry.call((idx, Some(idx + 1))))
                                        });
                                        let on_remove_from_playlist = can_edit_entries.then(|| {
                                            EventHandler::new(move |()| edit_entry.call((idx, None)))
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
                                                    player.play_queue(all.as_ref().clone(), idx);
                                                    player.set_playback_source(
                                                        src_slug_row.clone(),
                                                        Some(src_pid_row.clone()),
                                                    );
                                                },
                                                on_play_next: move |_| {
                                                    player.enqueue_next(t_next.clone());
                                                    studio.show_toast(t.library_playing_next_toast(&t_next.title));
                                                },
                                                on_add_to_queue: move |_| {
                                                    player.enqueue_last(t_queue.clone());
                                                    studio.show_toast(t.library_added_queue_toast(&t_queue.title));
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
                                message: t.library_confirm_delete_playlist(&pl.name),
                                confirm_label: t.library_delete_playlist().to_string(),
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
    let t = use_i18n();
    let locale_sig = use_locale_signal();
    let auth = use_auth();
    let player = use_player();
    let mut studio = use_studio();
    let nav = use_navigator();

    let route = use_detail_route(&id);

    let mut album = use_signal(|| None::<SubsonicAlbumSummary>);
    let mut tracks = use_signal(Vec::<PlayerTrack>::new);
    let mut loading = use_signal(|| true);
    let mut error = use_signal(|| None::<String>);
    let mut art_failed = use_signal(|| false);
    let mut album_menu_open = use_signal(|| false);
    let mut album_menu_trigger_el = use_signal(|| None::<MenuTriggerRef>);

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
        let (aid, route_changed) = route.start_load();
        let _lib_rev = (studio.library_rev)();
        let has_existing = !route_changed && album.peek().is_some();
        if route_changed {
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
        let next_req = route.next_request();
        let boot = studio.bootstrap.read().clone();
        let boot_loaded = (studio.bootstrap_loaded)();
        let t_eff = Translator::new(locale_sig.map(|s| *s.peek()).unwrap_or(Locale::En));
        let Some(boot) = boot else {
            if boot_loaded {
                if !has_existing {
                    error.set(Some(t_eff.library_err_server_config().to_string()));
                }
                loading.set(false);
            } else if !has_existing {
                loading.set(true);
            }
            return;
        };
        let Some(info) = boot.navidrome else {
            album.set(None);
            tracks.set(Vec::new());
            error.set(Some(t_eff.library_connect_view_albums().to_string()));
            loading.set(false);
            return;
        };
        if !has_existing {
            loading.set(true);
            error.set(None);
        }
        spawn(async move {
            match fetch_album_detail(&info, &aid).await {
                Ok(Some((alb, list))) => {
                    if route.is_current(next_req) {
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
                    if route.is_current(next_req) {
                        album.set(None);
                        tracks.set(Vec::new());
                        error.set(Some(t_eff.library_album_not_found().to_string()));
                        loading.set(false);
                    }
                }
                Err(e) => {
                    if route.is_current(next_req) {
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
        let current_album = (route.target)();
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

    rsx! {
        div { class: "space-y-6",
            DetailBackPill {}

            if route.show_placeholder(loading() && album.read().is_none()) {
                DetailPageSkeleton { label: t.library_loading_album_aria().to_string() }
            } else if let Some(err) = error() {
                div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-8 text-center space-y-2",
                    p { class: "text-[14px] font-semibold text-beet-text-primary",
                        "{t.library_err_load_album()}"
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
                                        alt: t.modal_cover_for(&alb.name),
                                        class: "w-full h-full object-cover",
                                        onerror: move |_| art_failed.set(true),
                                    }
                                } else {
                                    IconDisc3 { size: 42, class: "text-beet-text-disabled".to_string() }
                                }
                            }

                            div { class: "flex-1 min-w-0 space-y-2.5",
                                span { class: "tabular-nums-mono text-[10px] font-semibold uppercase tracking-wider px-2 py-0.5 rounded-full bg-beet-surface border border-beet-border-subtle text-beet-text-tertiary",
                                    "{t.library_album_upper()}"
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
                                        "· {t.library_track_count_upper(display_tracks.len() as u64)}"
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
                                        span { "{t.player_play()}" }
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
                                        span { "{t.player_shuffle()}" }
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
                                                aria_label: t.library_browse_editions_aria(),
                                                title: t.search_browse_editions_title(),
                                                onclick: move |_| {
                                                    open_editions.call((
                                                        ed_alb_id.clone(),
                                                        ed_alb_artist.clone(),
                                                        ed_alb_title.clone(),
                                                    ));
                                                },
                                                IconDisc3 { size: 14 }
                                                span { "{t.search_editions_btn()}" }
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
                                                    aria_label: t.library_album_actions(),
                                                    title: t.library_album_actions(),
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
                                                        aria_label: t.library_album_options().to_string(),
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
                                                                for track in tracks_for_queue.iter() {
                                                                    player.enqueue_last(track.clone());
                                                                }
                                                                studio.show_toast(t.share_added_n_queue(tracks_for_queue.len() as u64));
                                                            },
                                                            IconListMusic { size: 14, class: "text-beet-text-secondary".to_string() }
                                                            span { "{t.player_add_to_queue()}" }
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
                                                            span { "{t.track_row_add_to_playlist()}" }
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
                                                            span { "{t.share_title_album()}" }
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
                                                            span { class: "flex-1", "{t.search_editions_btn()}" }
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
                                                            span { "{t.guard_delete_album_btn()}" }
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
                                                "{t.library_selected_edition_upper()}"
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
                                                "· {t.player_track_count(u64::from(sel_ed.track_count))}"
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
                                                                .map(|track| track.to_track())
                                                                .collect();
                                                            let title_toast = album_model.title.clone();
                                                            spawn(async move {
                                                                let query = DownloadQuery::new(track_models).album(album_model);
                                                                match auth.call(api::auto_download(api::AutoDownloadRequest { query })).await {
                                                                    Ok(api::AutoDownloadResult::Accepted { .. }) => {
                                                                        studio.show_toast(t.search_queued_item_download(&title_toast));
                                                                        studio.open_downloads_drawer();
                                                                    }
                                                                    Ok(api::AutoDownloadResult::Error(f)) => {
                                                                        studio.show_toast(t.library_download_failed(&f.message));
                                                                    }
                                                                    Err(err) => {
                                                                        studio.show_toast(t.library_download_failed(friendly_error(&err)));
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
                                                        span { "{t.library_download_edition()}" }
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
                                            span { "{t.modal_close()}" }
                                        }
                                    }
                                }

                                if edition_detail_loading() {
                                    div { class: "py-6 flex items-center justify-center gap-2 text-beet-text-tertiary text-[12px]",
                                        IconLoader { size: 15, class: "text-beet-leaf-text".to_string() }
                                        span { "{t.library_loading_edition_tracks()}" }
                                    }
                                } else if let Some(ref err) = edition_detail_error() {
                                    p { class: "rounded-[8px] bg-beet-crimson-surface border border-beet-crimson-text/30 px-3.5 py-2.5 text-[12px] text-beet-crimson-text",
                                        "{err}"
                                    }
                                } else if let Some(det) = edition_detail.read().clone() {
                                    if det.tracks.is_empty() {
                                        p { class: "text-[12px] text-beet-text-tertiary py-3 text-center",
                                            "{t.library_no_edition_tracks()}"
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

                        div { class: "space-y-1", role: "list", aria_label: t.library_album_tracks_aria(),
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
                                                studio.show_toast(t.library_playing_next_toast(&t_next.title));
                                            },
                                            on_add_to_queue: move |_| {
                                                player.enqueue_last(t_queue.clone());
                                                studio.show_toast(t.library_added_queue_toast(&t_queue.title));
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
    let t = use_i18n();
    let locale_sig = use_locale_signal();
    let auth = use_auth();
    let player = use_player();
    let mut studio = use_studio();
    let nav = use_navigator();

    let route = use_detail_route(&id);

    let mut artist = use_signal(|| None::<SubsonicArtistSummary>);
    let mut albums = use_signal(Vec::<SubsonicAlbumSummary>::new);
    let mut loading = use_signal(|| true);
    let mut radio_busy = use_signal(|| false);
    let mut art_failed = use_signal(|| false);
    let mut error = use_signal(|| None::<String>);
    let mut open_album_menu = use_signal(|| None::<String>);
    let mut album_menu_triggers = use_hook(|| CopyValue::new(HashMap::<String, MenuTriggerRef>::new()));

    use_effect(move || {
        let (artist_id, route_changed) = route.start_load();
        let _lib_rev = (studio.library_rev)();
        let has_existing = !route_changed && artist.peek().is_some();
        if route_changed {
            artist.set(None);
            albums.set(Vec::new());
            error.set(None);
            art_failed.set(false);
            radio_busy.set(false);
            open_album_menu.set(None);
        }
        let next_req = route.next_request();
        let boot = studio.bootstrap.read().clone();
        let boot_loaded = (studio.bootstrap_loaded)();
        let t_eff = Translator::new(locale_sig.map(|s| *s.peek()).unwrap_or(Locale::En));
        let Some(boot) = boot else {
            if boot_loaded {
                if !has_existing {
                    error.set(Some(t_eff.library_err_server_config().to_string()));
                }
                loading.set(false);
            } else if !has_existing {
                loading.set(true);
            }
            return;
        };
        let Some(info) = boot.navidrome else {
            artist.set(None);
            albums.set(Vec::new());
            error.set(Some(t_eff.library_connect_view_artists().to_string()));
            loading.set(false);
            return;
        };
        if !has_existing {
            loading.set(true);
            error.set(None);
        }
        spawn(async move {
            match fetch_artist_detail(&info, &artist_id).await {
                Ok(Some((art, list))) => {
                    if route.is_current(next_req) {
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
                    if route.is_current(next_req) {
                        artist.set(None);
                        albums.set(Vec::new());
                        error.set(Some(t_eff.library_artist_not_found().to_string()));
                        loading.set(false);
                    }
                }
                Err(e) => {
                    if route.is_current(next_req) {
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
                    for track in &mut list {
                        studio.apply_curation_overrides(track);
                    }
                    player.play_queue(list, 0);
                    player.set_album_source(Some(album_id));
                }
                _ => {
                    studio.show_toast(t.library_no_playable_in(&album_name));
                }
            }
        });
    });

    rsx! {
        div { class: "space-y-6",
            DetailBackPill {}

            if route.show_placeholder(loading() && artist.read().is_none()) {
                DetailPageSkeleton {
                    round_art: true,
                    label: t.library_loading_artist_aria().to_string(),
                }
            } else if let Some(err) = error() {
                div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-8 text-center space-y-2",
                    p { class: "text-[14px] font-semibold text-beet-text-primary",
                        "{t.library_err_load_artist()}"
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
                                    "{t.library_artist_upper()}"
                                }
                                h1 { class: "text-2xl sm:text-[32px] font-bold tracking-[-0.025em] leading-[1.12] text-beet-text-primary break-words",
                                    "{art.name}"
                                }
                                p { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary",
                                    "{t.library_albums_in_library_upper(alb_list.len() as u64)}"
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
                                                            .map(|track| {
                                                                let cover_id = track
                                                                    .cover_art_id
                                                                    .clone()
                                                                    .filter(|s| !s.trim().is_empty())
                                                                    .unwrap_or_else(|| track.song_id.clone());
                                                                let cover = nav_info
                                                                    .as_ref()
                                                                    .map(|_| web_cover_art_url(&cover_id, 256));
                                                                let reason_label = track
                                                                    .reason_label
                                                                    .clone()
                                                                    .filter(|s| !s.trim().is_empty())
                                                                    .or_else(|| Some(ui::studio::i18n::format_candidate_reason_localized(&track.reason, t)));
                                                                let mut pt = PlayerTrack {
                                                                    id: track.song_id.clone(),
                                                                    title: track.title,
                                                                    artist: track.artist,
                                                                    album: track.album,
                                                                    cover_art_url: cover,
                                                                    cover_art_id: Some(cover_id),
                                                                    duration_secs: track.duration,
                                                                    starred: track.starred,
                                                                    rating: track.rating.unwrap_or(0).min(5),
                                                                    suffix: track.suffix,
                                                                    content_type: track.content_type,
                                                                    reason_label,
                                                                    replay_gain: track.replay_gain,
                                                                    origin: shared::endless::QueueItemOrigin::Manual,
                                                                    ..Default::default()
                                                                };
                                                                studio.apply_curation_overrides(&mut pt);
                                                                pt
                                                            })
                                                            .collect();
                                                        if queue.is_empty() {
                                                            studio.show_toast(t.library_radio_no_match(&artist_name));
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
                                                                        || queue.iter().any(|track| track.id.trim() == cur))
                                                            });
                                                            if matches_current {
                                                                let cur = current_track
                                                                    .as_ref()
                                                                    .map(|track| track.id.trim())
                                                                    .unwrap_or_default();
                                                                let upcoming: Vec<PlayerTrack> = queue
                                                                    .into_iter()
                                                                    .filter(|track| track.id.trim() != cur)
                                                                    .collect();
                                                                if upcoming.is_empty() {
                                                                    studio.show_toast(t.library_radio_no_more());
                                                                } else {
                                                                    let count = upcoming.len();
                                                                    player.replace_upcoming(upcoming);
                                                                    if player.remote_device_id().is_none() {
                                                                        studio.show_toast(t.library_radio_queued(
                                                                            count as u64,
                                                                            &artist_name,
                                                                        ));
                                                                    }
                                                                }
                                                            } else {
                                                                player.play_queue(queue, 0);
                                                                if player.remote_device_id().is_none() {
                                                                    studio.show_toast(t.library_radio_playing(&artist_name));
                                                                }
                                                            }
                                                        }
                                                    }
                                                    Err(err) => {
                                                        studio.show_toast(t.library_radio_failed(friendly_error(&err)));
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
                                        span { "{t.library_start_artist_radio()}" }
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
                                        span { "{t.library_search_catalog()}" }
                                    }
                                }
                            }
                        }

                        if alb_list.is_empty() {
                            div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-8 text-center text-[13px] text-beet-text-secondary",
                                "{t.library_no_artist_albums()}"
                            }
                        } else {
                            section { class: "space-y-3",
                                h2 { class: "text-[17px] font-semibold text-beet-text-primary",
                                    "{t.library_albums()}"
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
                                            let track_count_text = t.player_track_count(u64::from(alb.song_count));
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
                                                            aria_label: t.player_play_track_aria(&alb.name),
                                                            title: t.player_play_track_aria(&alb.name),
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
                                                                    "{yr} · {track_count_text}"
                                                                } else {
                                                                    "{track_count_text}"
                                                                }
                                                            }
                                                        }
                                                        div { class: "relative shrink-0",
                                                            button {
                                                                r#type: "button",
                                                                aria_haspopup: "menu",
                                                                aria_expanded: if is_menu_open { "true" } else { "false" },
                                                                aria_label: t.track_row_actions_for(&alb.name),
                                                                title: t.track_row_actions_for(&alb.name),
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
                                                                    aria_label: t.library_options_for(&alb.name),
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
                                                                        span { "{t.library_play_album()}" }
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
                                                                        span { "{t.guard_delete_album_btn()}" }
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

#[cfg(test)]
mod tests {
    use super::*;
    use futures::channel::oneshot;
    use std::cell::{Cell, RefCell};

    type Reply = oneshot::Sender<&'static str>;
    type Requests = Rc<RefCell<Vec<(String, Reply)>>>;

    #[component]
    fn DetailHarness(id: String) -> Element {
        let route = use_detail_route(&id);
        let requests = use_context::<Requests>();
        let rendered = use_context::<Rc<Cell<&'static str>>>();
        let mut loading = use_signal(|| true);
        let mut content = use_signal(|| "");
        use_effect(move || {
            let (target, _) = route.start_load();
            let request = route.next_request();
            loading.set(true);
            let (send, receive) = oneshot::channel();
            requests.borrow_mut().push((target, send));
            spawn(async move {
                let result = receive.await.unwrap();
                if route.is_current(request) {
                    content.set(result);
                    loading.set(false);
                }
            });
        });

        let shown = if route.show_placeholder(loading()) {
            "loading"
        } else {
            content()
        };
        rendered.set(shown);
        rsx! { p { "{shown}" } }
    }

    fn settle(dom: &mut VirtualDom) {
        // Flush the prop update, its queued effect and the resulting render.
        for _ in 0..3 {
            dom.render_immediate(&mut dioxus::core::NoOpMutations);
        }
    }

    #[test]
    fn switching_detail_routes_releases_the_placeholder_and_ignores_old_replies() {
        let mut dom = VirtualDom::new(|| {
            let id = use_context::<Signal<String>>();
            rsx! { DetailHarness { id: id() } }
        });
        let mut id = dom.in_scope(ScopeId::ROOT, || Signal::new("one".to_owned()));
        let requests = Requests::default();
        let rendered = Rc::new(Cell::new(""));
        dom.provide_root_context(id);
        dom.provide_root_context(requests.clone());
        dom.provide_root_context(rendered.clone());
        dom.rebuild_in_place();

        let mut visit = |dom: &mut VirtualDom, target: &str| {
            dom.in_scope(ScopeId::ROOT, || id.set(target.to_owned()));
            settle(dom);
            assert_eq!(rendered.get(), "loading");
            let (requested, reply) = requests.borrow_mut().pop().unwrap();
            assert_eq!(requested, target);
            assert!(requests.borrow().is_empty());
            reply
        };

        // No playback ticks or other unrelated changes to wake the component.
        for target in ["one", "two"] {
            visit(&mut dom, target).send(target).unwrap();
            settle(&mut dom);
            assert_eq!(rendered.get(), target);
        }

        // Even a previous visit to the same route must not replace its new data.
        let old = visit(&mut dom, "three");
        let intermediate = visit(&mut dom, "four");
        visit(&mut dom, "three").send("latest").unwrap();
        settle(&mut dom);
        assert_eq!(rendered.get(), "latest");
        old.send("outdated").unwrap();
        intermediate.send("failed").unwrap();
        settle(&mut dom);
        assert_eq!(rendered.get(), "latest");
    }
}
