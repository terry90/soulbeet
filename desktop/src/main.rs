//! Soulbeet Desktop Studio: native offline-first Linux, macOS & Windows music player.
//!
//! Combines `dioxus-desktop`, in-process `client-core` (local SQLite mirror + FTS5 + offline
//! LRU cache + mutation outbox + Connect WS), native `libmpv` (gapless + ReplayGain + live
//! audio telemetry), `souvlaki` (Linux MPRIS2 / macOS MediaPlayer Now Playing / Windows SMTC),
//! and the floating `360×110px` always-on-top Mini-Player window.

mod album_editions;
mod assets;
mod audio_mpv;
mod auth_handoff;
mod desktop_state;
mod local_album;
mod media_controls;
mod mini_player;
mod offline_button;
mod playback_cause;
mod source_picks;
mod vibe_api;
mod views;
mod window_chrome;

#[cfg(any(target_os = "macos", test))]
mod macos_menu_bar;

use std::collections::HashSet;

use client_core::{ShareTrackEntry, ShareTracksRequest, ShareTracksResponse};
use dioxus::prelude::*;
use dioxus_desktop::{Config, LogicalSize, WindowBuilder};
use shared::client::ConnectDevice;
use soulbeet_i18n::{use_i18n, Translator};
use tracing_subscriber::EnvFilter;
use ui::{
    classify_local_playlist_category, use_player, AlbumDeleteGuardModal, CommandPalette, DrawerTab,
    IconCheck, IconDisc3, IconListMusic, IconLoader, IconMusic, IconPlus, IconShare2, Modal,
    MultiListenerGuardModal, PaletteCategory, PaletteCommand, PickNoticeCard, ShareButton,
    ShareModalTarget, ShortcutsModal, StudioMobileNav, StudioNavSection, StudioPlayerBar,
    StudioRightDrawer, StudioSidebar, StudioTopBar, UndoSnackbar,
};

use crate::assets::StudioAssets;
use crate::audio_mpv::ensure_c_numeric_locale;
use crate::desktop_state::{
    fail_closed_guard_preview, use_desktop_studio, DesktopConfig, DesktopStudioProvider,
    PlaylistAddition,
};
use crate::views::settings::{settings_commands, SettingsTarget};
use crate::views::{
    ActivityTab, ActivityView, DesktopTransfersDrawer, DiscoverView, HomeView, LibraryView,
    SearchView, SettingsView, SetupView,
};
use crate::window_chrome::DesktopWindowFrame;

fn main() {
    ensure_c_numeric_locale();
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("desktop=info,client_core=info,warn"));
    let _ = tracing_subscriber::fmt().with_env_filter(filter).try_init();

    // The macOS app menu is installed by `macos_menu_bar::use_macos_app_menu`.
    let cfg = Config::new()
        .with_menu(None)
        .with_window(
            WindowBuilder::new()
                .with_title("Soulbeet")
                .with_inner_size(LogicalSize::new(1360.0, 860.0))
                .with_min_inner_size(LogicalSize::new(960.0, 640.0))
                .with_decorations(false),
        )
        .with_background_color((15, 5, 24, 255));
    // A left click on the menu bar status item opens its menu; it must not also raise the
    // window ("Show Soulbeet" in that menu does that).
    #[cfg(target_os = "macos")]
    let cfg = cfg.with_tray_icon_show_window_on_click(false);
    #[cfg(all(target_os = "macos", feature = "macos-smoke"))]
    let cfg = macos_menu_bar::with_smoke_hide(cfg);

    dioxus::LaunchBuilder::desktop().with_cfg(cfg).launch(App);
}

#[component]
fn App() -> Element {
    let (initial_preference, initial_locale) = use_hook(|| {
        let cfg = DesktopConfig::load_from_disk();
        let pref = cfg.locale_preference();
        let effective = ui::LocaleContext::resolve_effective(pref, ui::detect_system_locale());
        (pref, effective)
    });

    rsx! {
        StudioAssets {}
        ui::LocaleProvider {
            initial_locale,
            initial_preference,
            DesktopLocaleEffects {}
            DesktopStudioProvider {
                DesktopRoot {}
            }
        }
    }
}

#[component]
fn DesktopLocaleEffects() -> Element {
    let locale_ctx = ui::use_locale_context();

    use_effect(move || {
        let active = (locale_ctx.locale)();
        let lang = active.bcp47();
        let dir = active.dir().as_str();
        document::eval(&format!(
            "document.documentElement.lang = {lang:?}; document.documentElement.dir = {dir:?};"
        ));
    });

    rsx! {}
}

/// Top-level gate component: strictly obeys Dioxus 0.7 Rules of Hooks by isolating all Studio
/// hooks inside [`DesktopShell`] rather than after an early return.
#[component]
fn DesktopRoot() -> Element {
    let studio = use_desktop_studio();
    // App menu with Quit (Cmd+Q), mounted here so it works on the setup screen too.
    #[cfg(target_os = "macos")]
    macos_menu_bar::use_macos_app_menu(studio);
    let cfg = studio.config.read();
    let is_configured = cfg.is_configured();
    let oled_mode = cfg.oled_mode;
    drop(cfg);

    rsx! {
        DesktopWindowFrame { oled_mode, show_brand_logo: !is_configured,
            if !is_configured {
                SetupView {}
            } else {
                DesktopShell {}
            }
        }
    }
}

#[component]
fn DesktopShell() -> Element {
    let t = use_i18n();
    let mut studio = use_desktop_studio();
    let player = use_player();
    views::home::use_resume_recorder(studio, player);
    let mut transfers_open = use_signal(|| false);
    let picks = source_picks::use_source_picks(transfers_open);
    views::search::use_search_place();
    // Menu bar status item and app menu "Mini Player" (Shift+Cmd+M). Unconditional on every
    // render: the cfg is compile time, so the hook order never changes.
    #[cfg(target_os = "macos")]
    macos_menu_bar::use_macos_menu_bar(studio, player);
    let cfg = studio.config.read().clone();

    let active_section = (studio.active_section)();
    let active_drawer = (studio.active_drawer)();
    let offline_only = player.offline_only();
    let sync_st = studio.sync_status.read().clone();
    let transfers_snap = studio.transfers_snapshot.read().clone();
    let total_active_badge =
        sync_st.pending_outbox_count + transfers_snap.active_count as usize;
    let needs_attention_badge = transfers_snap.needs_attention_count as usize;
    let sidebar_playlists = studio.sidebar_playlists();
    let connect_devices = studio.connect_devices.read().clone();
    let controlled_device_id = studio.controlled_device_id.read().clone();
    let mini_open = (studio.mini_player_open)();
    let pending_drop_active = studio.pending_drops.read().active().cloned();
    let guard_modal_track = studio.guard_modal_track.read().clone();
    let guard_preview = studio.guard_preview.read().clone();
    let guard_loading = (studio.guard_loading)();
    let inspected_track = studio.inspected_track.read().clone();
    let lyrics = desktop_state::lyrics::use_desktop_lyrics(studio, player);
    let sound_profile = studio.inspector_sound_profile.read().clone();
    let sound_profile_loading = (studio.inspector_sound_profile_loading)();
    let sound_profile_error = studio.inspector_sound_profile_error.read().clone();
    let sound_profile_offline = (studio.inspector_sound_profile_offline)();
    let mut save_queue_ids = use_signal(|| None::<Vec<String>>);
    let mut shortcuts_open = use_signal(|| false);
    let mut settings_target = use_signal(|| None::<SettingsTarget>);
    let mut transfers_toggle = use_signal(|| None);
    let navigate = use_callback(move |section: StudioNavSection| {
        settings_target.set(None);
        studio.activity_tab.set(ActivityTab::default());
        studio.active_section.set(section);
    });

    // Auto-fetch Track Sound Profile (online with offline client-core fallback) whenever
    // the Inspector tab is open and the target track changes.
    let mut last_sp_offline = use_signal(|| offline_only);
    use_effect(move || {
        let mut st = studio;
        let tab = (st.active_drawer)();
        let inspected = st.inspected_track.read().clone();
        let current = player.current_track();
        let offline = player.offline_only();
        let target = inspected.or(current);

        if tab != Some(DrawerTab::Inspector) {
            return;
        }
        let Some(track) = target else {
            return;
        };
        if track.is_discovery || track.id.is_empty() {
            return;
        }
        let offline_changed = *last_sp_offline.peek() != offline;
        if offline_changed {
            last_sp_offline.set(offline);
        }
        if offline_changed
            || st.inspector_sound_profile_song_id.peek().as_deref() != Some(track.id.as_str())
        {
            st.fetch_track_sound_profile(track.id, offline);
        }
    });

    let mut palette_commands = build_palette_commands_localized(
        offline_only,
        mini_open,
        cfg.replaygain,
        &connect_devices,
        &cfg.device_id,
        controlled_device_id.as_deref(),
        t,
    );

    let has_server = studio.has_soulbeet_server();
    palette_commands.extend(settings_commands(
        t,
        has_server,
        has_server && studio.discovery_history.read().is_some(),
    ));

    // Clean up window keyboard listener when DesktopShell unmounts (e.g. on Disconnect).
    use_drop(move || {
        document::eval(
            r#"
            if (window.__soulbeetKeyHandler) {
                window.removeEventListener("keydown", window.__soulbeetKeyHandler);
                window.__soulbeetKeyHandler = null;
            }
            "#,
        );
    });

    // Global desktop keyboard shortcut bridge: always replaces any prior listener cleanly so
    // shortcuts continue working across Disconnect -> Reconnect transitions.
    use_future(move || {
        let mut st = studio;
        async move {
            let mut eval = document::eval(
                r#"
                if (window.__soulbeetKeyHandler) {
                    window.removeEventListener("keydown", window.__soulbeetKeyHandler);
                }
                window.__soulbeetKeyHandler = (evt) => {
                    if (evt.defaultPrevented) return;
                    const active = document.activeElement;
                    const tag = active ? active.tagName : "BODY";
                    const role = active ? active.getAttribute("role") : null;
                    const lowerRole = role ? role.toLowerCase() : "";
                    const editable = !!(active && active.isContentEditable);
                    const nativeDialogOpen = !!document.querySelector("dialog[open]");
                    const dialogOpen = nativeDialogOpen
                        || !!document.querySelector('[role="dialog"][aria-modal="true"]:not([inert])');
                    const ctrlOrMeta = !!(evt.ctrlKey || evt.metaKey);
                    const key = evt.key || "";

                    const handled = (ctrlOrMeta && key.toLowerCase() === "k")
                        || key === "Escape"
                        || (!ctrlOrMeta && !evt.altKey && (
                            key === " "
                            || key === "ArrowLeft"
                            || key === "ArrowRight"
                            || key === "ArrowUp"
                            || key === "ArrowDown"
                            || key === "/"
                            || key === "?"
                            || "sSpPxXlLqQiIrRmM12345".includes(key)
                        ));
                    if (!handled) return;

                    const upperTag = (tag || "").toUpperCase();
                    const isEscape = key === "Escape";
                    const isCmdK = ctrlOrMeta && key.toLowerCase() === "k";
                    if (!isEscape && !isCmdK) {
                        if (
                            dialogOpen
                            || editable
                            || upperTag === "INPUT"
                            || upperTag === "TEXTAREA"
                            || upperTag === "SELECT"
                            || lowerRole === "combobox"
                            || lowerRole === "listbox"
                            || lowerRole === "option"
                        ) {
                            return;
                        }
                        if (key === " " && (upperTag === "BUTTON" || upperTag === "A" || lowerRole === "button")) {
                            return;
                        }
                    }

                    if (key === "/") {
                        evt.preventDefault();
                        const searchEl = document.querySelector('input[type="search"], input[data-search-input="true"]');
                        if (searchEl && typeof searchEl.focus === "function") {
                            searchEl.focus();
                            return;
                        }
                    }

                    if (
                        key === " "
                        || key === "ArrowLeft"
                        || key === "ArrowRight"
                        || key === "ArrowUp"
                        || key === "ArrowDown"
                        || key === "?"
                        || isCmdK
                    ) {
                        evt.preventDefault();
                    }
                    dioxus.send({
                        key,
                        ctrl: ctrlOrMeta,
                        shift: !!evt.shiftKey,
                        alt: !!evt.altKey,
                        tag,
                        role,
                        editable,
                        dialog_open: dialogOpen,
                        native_dialog_open: nativeDialogOpen,
                    });
                };
                window.addEventListener("keydown", window.__soulbeetKeyHandler);
                "#,
            );

            while let Ok(val) = eval.recv::<serde_json::Value>().await {
                let key = val.get("key").and_then(|v| v.as_str()).unwrap_or("");
                let ctrl = val.get("ctrl").and_then(|v| v.as_bool()).unwrap_or(false);
                let shift = val.get("shift").and_then(|v| v.as_bool()).unwrap_or(false);
                let alt = val.get("alt").and_then(|v| v.as_bool()).unwrap_or(false);
                let tag = val.get("tag").and_then(|v| v.as_str()).unwrap_or("BODY");
                let role = val.get("role").and_then(|v| v.as_str());
                let editable = val.get("editable").and_then(|v| v.as_bool()).unwrap_or(false);
                let dialog_open = val
                    .get("dialog_open")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let native_dialog_open = val
                    .get("native_dialog_open")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let cmdk_open = *st.cmdk_open.peek();

                if ui::should_ignore_shortcut_target(
                    tag,
                    role,
                    editable,
                    dialog_open,
                    cmdk_open,
                    key,
                    ctrl,
                ) {
                    continue;
                }

                if ctrl && key.eq_ignore_ascii_case("k") {
                    st.cmdk_open.toggle();
                    continue;
                }
                if key == "Escape" {
                    if *shortcuts_open.peek() {
                        shortcuts_open.set(false);
                    } else if *st.cmdk_open.peek() {
                        st.cmdk_open.set(false);
                    } else if st.share_modal.peek().is_some() {
                        if !*st.share_submitting.peek() {
                            st.share_modal.set(None);
                        }
                    } else if st.guard_modal_track.peek().is_some() {
                        st.guard_modal_track.set(None);
                    } else if *transfers_open.peek() {
                        // A dialog over the drawer closes by itself.
                        if !native_dialog_open {
                            transfers_open.set(false);
                        }
                    } else if !dialog_open && st.active_drawer.peek().is_some() {
                        st.active_drawer.set(None);
                    }
                    continue;
                }
                if ctrl || alt {
                    continue;
                }

                match key {
                    "?" => shortcuts_open.toggle(),
                    "/" => st.active_section.set(StudioNavSection::Search),
                    " " => player.toggle_play_pause(),
                    "ArrowUp" => {
                        let cur = player.state_signal().peek().volume;
                        player.set_volume((cur + 0.05).clamp(0.0, 1.0));
                    }
                    "ArrowDown" => {
                        let cur = player.state_signal().peek().volume;
                        player.set_volume((cur - 0.05).clamp(0.0, 1.0));
                    }
                    "ArrowLeft" => {
                        if shift {
                            player.previous();
                        } else {
                            let cur = *player.position_signal().peek();
                            player.seek((cur - 5.0).max(0.0));
                        }
                    }
                    "ArrowRight" => {
                        if shift {
                            player.next();
                        } else {
                            let cur = *player.position_signal().peek();
                            player.seek(cur + 5.0);
                        }
                    }
                    "m" | "M" => player.toggle_mute(),
                    "l" | "L" => st.toggle_drawer(DrawerTab::Lyrics),
                    "q" | "Q" => st.toggle_drawer(DrawerTab::Queue),
                    "i" | "I" => st.toggle_drawer(DrawerTab::Inspector),
                    "s" | "S" => {
                        if let Some(track) = player.current_track() {
                            let next = !track.starred;
                            st.star_track(player, track, next);
                        }
                    }
                    "p" | "P" => {
                        if let Some(track) = player.current_track() {
                            if track.is_discovery {
                                st.keep_track(player, track);
                            }
                        }
                    }
                    "x" | "X" => {
                        if let Some(track) = player.current_track() {
                            st.drop_track(player, track);
                        }
                    }
                    "r" | "R" => {
                        if let Some(track) = player.current_track() {
                            st.start_local_radio(player, track);
                        }
                    }
                    "1" | "2" | "3" | "4" | "5" => {
                        if let (Some(track), Ok(rating)) = (player.current_track(), key.parse::<u8>())
                        {
                            st.rate_track(player, track, rating);
                        }
                    }
                    _ => {}
                }
            }
        }
    });

    rsx! {
        div {
            class: "flex-1 min-h-0 w-full bg-beet-canvas text-beet-text-primary flex flex-col overflow-hidden",

            // Main 3-Pane Studio Area
            div { class: "flex-1 flex min-h-0 overflow-hidden",
                // Left 240px Sidebar Rail
                StudioSidebar {
                    active: active_section,
                    on_navigate: navigate,
                    offline_only,
                    on_toggle_offline: move |next| player.set_offline_only(next),
                    show_offline_toggle: true,
                    active_transfers_count: total_active_badge,
                    needs_attention_count: needs_attention_badge,
                    playlists: sidebar_playlists,
                    on_select_playlist: move |pid| {
                        studio.open_playlist_detail(pid);
                    },
                    username: Some(cfg.device_name.clone()),
                    on_logout: move |_| studio.disconnect_server(player),
                }

                // Center Stage (Sticky Top Bar + Scrolling View)
                div { class: "relative flex-1 flex flex-col min-w-0 min-h-0 overflow-hidden",
                    StudioTopBar {
                        active: active_section,
                        offline_only,
                        on_toggle_offline: move |next| player.set_offline_only(next),
                        show_offline_toggle: true,
                        hide_search_bar: active_section == StudioNavSection::Search,
                        on_open_palette: move |_| studio.cmdk_open.set(true),
                        on_open_downloads: move |_| transfers_open.toggle(),
                        on_downloads_toggle_mounted: move |toggle| transfers_toggle.set(Some(toggle)),
                        on_open_settings: Some(EventHandler::new(move |_| {
                            settings_target.set(None);
                            studio.active_section.set(StudioNavSection::Settings);
                        })),
                        on_logout: Some(EventHandler::new(move |_| studio.disconnect_server(player))),
                        // What the drawer lists. Changes that wait for the server are on the page.
                        active_transfers_count: transfers_snap.active_count as usize,
                        needs_attention_count: needs_attention_badge,
                        culture_badge: Some(t.library_desktop_volume_badge(
                            localized_replaygain_label(cfg.replaygain, t),
                        )),
                        culture_tooltip: Some(t.library_desktop_volume_tooltip().to_string()),
                        on_open_culture: Some(EventHandler::new(move |_| {
                            settings_target.set(Some(SettingsTarget::Volume));
                            studio.active_section.set(StudioNavSection::Settings);
                        })),
                    }

                    main { class: "flex-1 overflow-y-auto studio-scrollbar",
                        match active_section {
                            StudioNavSection::Home => rsx! { HomeView {} },
                            StudioNavSection::Discover => rsx! { DiscoverView {} },
                            StudioNavSection::Search => rsx! { SearchView {} },
                            StudioNavSection::Library => rsx! { LibraryView {} },
                            StudioNavSection::Activity => rsx! { ActivityView {} },
                            StudioNavSection::Settings => rsx! { SettingsView { target: settings_target } },
                        }
                    }

                    div {
                        class: "absolute right-[24px] w-[384px] z-40",
                        // Above the bar of the page, which is only there with the page.
                        style: if active_section == StudioNavSection::Search {
                            "bottom: {picks.pick.bar_height() + 16.0}px"
                        } else {
                            "bottom: 16px"
                        },
                        PickNoticeCard {
                            notice: picks.notice,
                            on_view_transfers: move |_| picks.view_transfers(),
                        }
                    }
                }

                // Collapsible 320px Right Contextual Drawer (Queue / Lyrics / Inspector)
                StudioRightDrawer {
                    active_tab: active_drawer,
                    on_select_tab: move |tab| studio.active_drawer.set(Some(tab)),
                    on_close: move |_| studio.active_drawer.set(None),
                    inspected_track,
                    lyrics: lyrics.lines,
                    lyrics_loading: lyrics.loading,
                    lyrics_fetched: lyrics.fetched,
                    lyrics_error: lyrics.error,
                    on_fetch_lyrics: lyrics.refresh,
                    guard_preview: guard_preview.clone(),
                    guard_loading,
                    on_refresh_guard: move |song_id| studio.audit_delete_guard(song_id),
                    on_open_guard_modal: move |track: ui::PlayerTrack| {
                        let id = track.id.clone();
                        studio.guard_preview.set(Some(fail_closed_guard_preview(
                            id.clone(),
                            t.guard_inspecting_protection().into(),
                        )));
                        studio.guard_modal_track.set(Some(track));
                        studio.audit_delete_guard(id);
                    },
                    on_keep: move |track| studio.keep_track(player, track),
                    on_drop: move |track| studio.drop_track(player, track),
                    on_rate: move |(track, rating)| studio.rate_track(player, track, rating),
                    on_start_radio: move |track| studio.start_local_radio(player, track),
                    on_share: move |track| studio.open_share_track(&track),
                    on_play_inspected: Some(EventHandler::new(move |track: ui::PlayerTrack| {
                        player.play_track(track);
                    })),
                    on_play_next_inspected: Some(EventHandler::new(move |track: ui::PlayerTrack| {
                        player.enqueue_next(track);
                    })),
                    on_add_to_queue_inspected: Some(EventHandler::new(
                        move |track: ui::PlayerTrack| {
                            player.enqueue_last(track);
                        },
                    )),
                    on_artist_click: Some(EventHandler::new(move |artist: String| {
                        studio.open_artist_by_name(artist);
                    })),
                    on_album_click: Some(EventHandler::new(move |album: String| {
                        studio.open_album_by_name(album);
                    })),
                    on_save_queue_as_playlist: Some(EventHandler::new(move |_| {
                        let st = player.snapshot();
                        let ids: Vec<String> = st
                            .effective_queue_indices()
                            .into_iter()
                            .filter_map(|i| st.queue.get(i).map(|t| t.id.clone()))
                            .filter(|id| !id.trim().is_empty())
                            .collect();
                        if ids.is_empty() {
                            studio.notices.show(t.playlists_no_playable_queue().into());
                        } else {
                            save_queue_ids.set(Some(ids));
                        }
                    })),
                    on_toggle_endless: Some(EventHandler::new(move |enabled| {
                        studio.toggle_endless(player, enabled);
                    })),
                    on_change_endless_feel: Some(EventHandler::new(move |feel| {
                        studio.set_endless_feel(player, feel);
                    })),
                    on_refresh_endless: Some(EventHandler::new(move |_| {
                        studio.refresh_endless(player);
                    })),
                    sound_profile,
                    sound_profile_loading,
                    sound_profile_error,
                    sound_profile_offline,
                    cover_art_mode: ui::CoverArtMode::Desktop,
                    on_retry_sound_profile: Some(EventHandler::new(move |song_id: String| {
                        studio.fetch_track_sound_profile(song_id, player.offline_only());
                    })),
                    on_play_similar: Some(EventHandler::new(move |sim| {
                        studio.play_similar_track(player, sim, false);
                    })),
                    on_play_next_similar: Some(EventHandler::new(move |sim| {
                        studio.play_similar_track(player, sim, true);
                    })),
                    on_drift_from_here: Some(EventHandler::new(move |(track, similar)| {
                        studio.drift_from_track(player, track, similar);
                    })),
                    on_jump_to_style: Some(EventHandler::new(move |style: String| {
                        studio.vibe_editing_mix.set(None);
                        studio.vibe_initial_filter.set(Some(shared::vibe::VibeFilter {
                            styles: vec![style],
                            ..Default::default()
                        }));
                        studio.discover_panel.set(ui::DiscoverSubPanel::PlayAMood);
                        studio.active_section.set(StudioNavSection::Discover);
                    })),
                }
            }

            DesktopTransfersDrawer {
                is_open: transfers_open,
                return_focus_to: transfers_toggle,
                on_open_activity: move |()| studio.open_activity(ActivityTab::Transfers),
            }

            // Persistent 84px Studio Bottom Player Bar (+ Desktop Mini-Player Pop-Out)
            StudioPlayerBar {
                preview_can_count: (studio.preview_can_count)(),
                active_drawer_tab: active_drawer,
                on_toggle_drawer: move |tab| studio.toggle_drawer(tab),
                on_inspect_current: Some(EventHandler::new(move |_| {
                    let showing_current_inspector = *studio.active_drawer.peek()
                        == Some(DrawerTab::Inspector)
                        && studio.inspected_track.peek().is_none();
                    if showing_current_inspector {
                        studio.active_drawer.set(None);
                    } else {
                        studio.inspected_track.set(None);
                        studio.active_drawer.set(Some(DrawerTab::Inspector));
                        if let Some(cur) = player.current_track() {
                            if !cur.id.is_empty() {
                                studio.audit_delete_guard(cur.id);
                            }
                        }
                    }
                })),
                on_artist_click: Some(EventHandler::new(move |artist: String| {
                    studio.open_artist_by_name(artist);
                })),
                on_album_click: Some(EventHandler::new(move |album: String| {
                    studio.open_album_by_name(album);
                })),
                connect_devices,
                connect_status: (studio.connect_status)(),
                local_device_id: cfg.device_id.clone(),
                controlled_device_id: controlled_device_id.clone(),
                acquiring_in_flight: sync_st.syncing,
                on_keep: move |track| studio.keep_track(player, track),
                on_drop: move |track| studio.drop_track(player, track),
                on_star: move |(track, starred)| studio.star_track(player, track, starred),
                on_rate: move |(track, rating)| studio.rate_track(player, track, rating),
                on_start_radio: move |track| studio.start_local_radio(player, track),
                on_share: move |track| studio.open_share_track(&track),
                on_claim_active_device: Some(EventHandler::new(move |_| {
                    studio.claim_connect_active(player);
                })),
                on_transfer_to_device: Some(EventHandler::new(move |dev_id| {
                    studio.transfer_playback_to(player, dev_id);
                })),
                on_control_device: Some(EventHandler::new(move |dev_id| {
                    studio.set_controlled_device(player, dev_id);
                })),
                on_rename_device: Some(EventHandler::new(move |name| {
                    studio.rename_connect_device(name);
                })),
                on_open_settings: move |_| {
                    settings_target.set(None);
                    studio.active_section.set(StudioNavSection::Settings);
                },
                mini_player_open: mini_open,
                on_toggle_mini_player: Some(EventHandler::new(move |_| {
                    studio.toggle_mini_player(player);
                })),
            }

            // Compact Mobile Navigation on narrow windows (< 1024px, below Player Bar)
            StudioMobileNav {
                active: active_section,
                on_navigate: navigate,
            }

            // Keep the actionable Undo control separate from passive confirmations.
            if let Some(pending) = pending_drop_active {
                {
                    let key_id = pending.key.clone();
                    let msg = pending.snackbar_message();
                    rsx! {
                        div { class: "fixed bottom-[152px] lg:bottom-24 left-1/2 -translate-x-1/2 z-50 px-4 w-full max-w-md",
                            UndoSnackbar {
                                message: msg,
                                duration_ms: 5000,
                                key_id: Some(key_id.clone()),
                                on_undo: move |_| studio.undo_active_drop(),
                                on_dismiss: move |_| studio.expire_active_drop(key_id.clone()),
                            }
                        }
                    }
                }
            }
            ui::FloatingNotice { notices: studio.notices }

            // Shared Add-to-Playlist Picker Modal
            if let Some(songs) = studio.collections.add_to_playlist.read().clone() {
                AddToPlaylistModal {
                    songs,
                    on_close: move |_| studio.collections.add_to_playlist.set(None),
                }
            }
            if let Some(deletion) = studio.collections.album_deletion.read().clone() {
                AlbumDeleteGuardModal {
                    deletion,
                    on_confirm: move |_| studio.confirm_album_deletion(player),
                    on_cancel: move |_| studio.collections.album_deletion.set(None),
                }
            }

            // Track / Album Sharing Modal
            if let Some(target) = studio.share_modal.read().clone() {
                {
                    let modal_key = share_modal_target_key(&target);
                    rsx! {
                        DesktopShareModal {
                            key: "{modal_key}",
                            target,
                            on_close: move |_| {
                                if !*studio.share_submitting.peek() {
                                    studio.share_modal.set(None);
                                }
                            },
                        }
                    }
                }
            }

            // Save Queue as Playlist Modal
            if let Some(ids) = save_queue_ids.read().clone() {
                SaveQueuePlaylistModal {
                    song_ids: ids,
                    on_close: move |_| save_queue_ids.set(None),
                }
            }

            // Multi-Listener Delete Guard Sheet for permanent library removals (FAIL-CLOSED while loading/error!)
            if let Some(track) = guard_modal_track {
                {
                    let track_confirm = track.clone();
                    // Nothing found yet while the server checks the song.
                    let preview = (!guard_loading).then(|| {
                        guard_preview
                            .filter(|p| p.song_id == track.id)
                            .unwrap_or_else(|| {
                                fail_closed_guard_preview(
                                    track.id.clone(),
                                    t.guard_verifying_protection().into(),
                                )
                            })
                    });
                    let found = preview.clone();
                    rsx! {
                        MultiListenerGuardModal {
                            preview,
                            track_title: track.title.clone(),
                            track_artist: Some(track.artist.clone()),
                            on_confirm: move |_| {
                                if let Some(preview) = found.clone() {
                                    studio.confirm_library_remove(player, track_confirm.clone(), preview);
                                }
                            },
                            on_cancel: move |_| studio.guard_modal_track.set(None),
                        }
                    }
                }
            }

            // Accessible Ctrl+K Command Palette
            CommandPalette {
                is_open: (studio.cmdk_open)(),
                commands: palette_commands,
                on_select: move |cmd_id: String| {
                    match cmd_id.as_str() {
                        "nav.home" => studio.active_section.set(StudioNavSection::Home),
                        "nav.discover" => {
                            studio.discover_panel.set(ui::DiscoverSubPanel::ForYou);
                            studio.active_section.set(StudioNavSection::Discover);
                        }
                        "discover.mood" => {
                            studio.discover_panel.set(ui::DiscoverSubPanel::PlayAMood);
                            studio.active_section.set(StudioNavSection::Discover);
                        }
                        "discover.living_mixes" => {
                            studio.discover_panel.set(ui::DiscoverSubPanel::LivingMixes);
                            studio.active_section.set(StudioNavSection::Discover);
                        }
                        "discover.your_sound" => {
                            studio.discover_panel.set(ui::DiscoverSubPanel::YourSound);
                            studio.active_section.set(StudioNavSection::Discover);
                        }
                        "nav.search" => studio.active_section.set(StudioNavSection::Search),
                        "nav.library" => studio.active_section.set(StudioNavSection::Library),
                        "nav.activity" => studio.open_activity(ActivityTab::Transfers),
                        "nav.settings" => {
                            settings_target.set(None);
                            studio.active_section.set(StudioNavSection::Settings);
                        }
                        "ui.shortcuts" => shortcuts_open.set(true),
                        "play.toggle" => player.toggle_play_pause(),
                        "play.next" => player.next(),
                        "play.prev" => player.previous(),
                        "play.mute" => player.toggle_mute(),
                        "play.mini" => studio.toggle_mini_player(player),
                        "play.replaygain" => {
                            let next = studio.config.peek().replaygain.cycle();
                            studio.set_replaygain(next);
                        }
                        "mode.offline" => player.toggle_offline_only(),
                        "sync.now" => studio.sync_now(false),
                        "drawer.queue" => studio.toggle_drawer(DrawerTab::Queue),
                        "drawer.lyrics" => studio.toggle_drawer(DrawerTab::Lyrics),
                        "drawer.inspector" => studio.toggle_drawer(DrawerTab::Inspector),
                        "connect.claim" => studio.claim_connect_active(player),
                        "connect.local" => studio.set_controlled_device(player, None),
                        other => {
                            if let Some(target) = SettingsTarget::command(other) {
                                settings_target.set(Some(target));
                                studio.active_section.set(StudioNavSection::Settings);
                            } else if let Some(dev_id) = other.strip_prefix("connect.control:") {
                                studio.set_controlled_device(player, Some(dev_id.to_string()));
                            } else if let Some(dev_id) = other.strip_prefix("connect.transfer:") {
                                studio.transfer_playback_to(player, dev_id.to_string());
                            }
                        }
                    }
                },
                on_search_query: Some(EventHandler::new(move |q: String| {
                    studio.search_seed_query.set(q);
                    studio.active_section.set(StudioNavSection::Search);
                })),
                on_close: move |_| studio.cmdk_open.set(false),
            }

            // Keyboard Shortcuts Reference Modal (`?`)
            ShortcutsModal {
                is_open: shortcuts_open(),
                on_close: move |_| shortcuts_open.set(false),
            }
        }
    }
}

fn localized_replaygain_label(mode: audio_mpv::ReplayGainMode, t: Translator) -> &'static str {
    match mode {
        audio_mpv::ReplayGainMode::Track => t.settings_audio_rg_track(),
        audio_mpv::ReplayGainMode::Album => t.settings_audio_rg_album(),
        audio_mpv::ReplayGainMode::Off => t.settings_audio_rg_off(),
    }
}

#[cfg(test)]
fn build_palette_commands(
    offline_only: bool,
    mini_open: bool,
    rg: audio_mpv::ReplayGainMode,
    connect_devices: &[ConnectDevice],
    local_device_id: &str,
    controlled_device_id: Option<&str>,
) -> Vec<PaletteCommand> {
    build_palette_commands_localized(
        offline_only,
        mini_open,
        rg,
        connect_devices,
        local_device_id,
        controlled_device_id,
        Translator(soulbeet_i18n::Locale::En),
    )
}

fn build_palette_commands_localized(
    offline_only: bool,
    mini_open: bool,
    rg: audio_mpv::ReplayGainMode,
    connect_devices: &[ConnectDevice],
    local_device_id: &str,
    controlled_device_id: Option<&str>,
    t: Translator,
) -> Vec<PaletteCommand> {
    let mut commands = vec![
        PaletteCommand {
            id: "nav.home".into(),
            label: t.palette_go_home().into(),
            subtitle: Some(t.palette_go_home_desktop_sub().into()),
            category: PaletteCategory::Navigation,
            shortcut: None,
            keywords: vec!["jump".into(), "start".into()],
        },
        PaletteCommand {
            id: "nav.discover".into(),
            label: t.palette_go_discover().into(),
            subtitle: Some(t.palette_go_discover_desktop_sub().into()),
            category: PaletteCategory::Navigation,
            shortcut: None,
            keywords: vec!["radar".into(), "seasonal".into(), "triage".into()],
        },
        PaletteCommand {
            id: "discover.mood".into(),
            label: t.palette_play_mood().into(),
            subtitle: Some(t.palette_play_mood_sub().into()),
            category: PaletteCategory::Mixes,
            shortcut: None,
            keywords: vec![
                "mood".into(),
                "vibe".into(),
                "mixer".into(),
                "tempo".into(),
                "energy".into(),
            ],
        },
        PaletteCommand {
            id: "discover.living_mixes".into(),
            label: t.palette_living_mixes().into(),
            subtitle: Some(t.palette_living_mixes_sub().into()),
            category: PaletteCategory::Mixes,
            shortcut: None,
            keywords: vec![
                "living".into(),
                "mixes".into(),
                "schedule".into(),
                "weather".into(),
                "studio".into(),
            ],
        },
        PaletteCommand {
            id: "discover.your_sound".into(),
            label: t.palette_your_sound().into(),
            subtitle: Some(t.palette_your_sound_sub().into()),
            category: PaletteCategory::Mixes,
            shortcut: None,
            keywords: vec![
                "portrait".into(),
                "taste".into(),
                "eras".into(),
                "rising".into(),
                "stats".into(),
            ],
        },
        PaletteCommand {
            id: "nav.search".into(),
            label: t.palette_go_search().into(),
            subtitle: Some(t.palette_go_search_desktop_sub().into()),
            category: PaletteCategory::Navigation,
            shortcut: Some("/".into()),
            keywords: vec!["find".into(), "catalog".into()],
        },
        PaletteCommand {
            id: "nav.library".into(),
            label: t.palette_go_library_desktop().into(),
            subtitle: Some(t.palette_go_library_desktop_sub().into()),
            category: PaletteCategory::Navigation,
            shortcut: None,
            keywords: vec!["cache".into(), "pin".into()],
        },
        PaletteCommand {
            id: "nav.activity".into(),
            label: t.palette_go_activity().into(),
            subtitle: Some(t.palette_go_activity_desktop_sub().into()),
            category: PaletteCategory::Navigation,
            shortcut: None,
            keywords: vec!["outbox".into(), "sync".into()],
        },
        PaletteCommand {
            id: "nav.settings".into(),
            label: t.palette_go_settings().into(),
            subtitle: Some(t.palette_go_settings_desktop_sub().into()),
            category: PaletteCategory::Navigation,
            shortcut: None,
            keywords: vec!["audio".into(), "oled".into()],
        },
        PaletteCommand {
            id: "ui.shortcuts".into(),
            label: t.palette_show_shortcuts().into(),
            subtitle: Some(t.palette_show_shortcuts_sub().into()),
            category: PaletteCategory::Navigation,
            shortcut: Some("?".into()),
            keywords: vec!["keys".into(), "help".into(), "hotkeys".into()],
        },
        PaletteCommand {
            id: "play.toggle".into(),
            label: t.palette_play_pause().into(),
            subtitle: None,
            category: PaletteCategory::Playback,
            shortcut: Some("Space".into()),
            keywords: vec!["resume".into()],
        },
        PaletteCommand {
            id: "play.next".into(),
            label: t.palette_next_track().into(),
            subtitle: None,
            category: PaletteCategory::Playback,
            shortcut: Some("Shift+→".into()),
            keywords: vec!["skip".into()],
        },
        PaletteCommand {
            id: "play.prev".into(),
            label: t.palette_prev_track().into(),
            subtitle: None,
            category: PaletteCategory::Playback,
            shortcut: Some("Shift+←".into()),
            keywords: vec!["back".into()],
        },
        PaletteCommand {
            id: "play.mini".into(),
            label: if mini_open {
                t.palette_close_mini_player().into()
            } else {
                t.palette_open_mini_player().into()
            },
            subtitle: Some(t.palette_mini_player_sub().into()),
            category: PaletteCategory::Playback,
            shortcut: None,
            keywords: vec!["pip".into(), "float".into(), "compact".into()],
        },
        PaletteCommand {
            id: "play.replaygain".into(),
            label: t.palette_cycle_replaygain(localized_replaygain_label(rg, t)),
            subtitle: Some(t.palette_cycle_replaygain_sub().into()),
            category: PaletteCategory::Playback,
            shortcut: None,
            keywords: vec!["loudness".into(), "replaygain".into()],
        },
        PaletteCommand {
            id: "mode.offline".into(),
            label: if offline_only {
                t.palette_disable_offline().into()
            } else {
                t.palette_enable_offline().into()
            },
            subtitle: Some(t.palette_offline_sub().into()),
            category: PaletteCategory::Playback,
            shortcut: None,
            keywords: vec!["airplane".into(), "cache".into()],
        },
        PaletteCommand {
            id: "sync.now".into(),
            label: t.palette_sync_now().into(),
            subtitle: Some(t.palette_sync_now_sub().into()),
            category: PaletteCategory::Curation,
            shortcut: None,
            keywords: vec!["refresh".into(), "sync".into()],
        },
        PaletteCommand {
            id: "drawer.queue".into(),
            label: t.palette_toggle_queue().into(),
            subtitle: None,
            category: PaletteCategory::Playback,
            shortcut: Some("Q".into()),
            keywords: vec![],
        },
        PaletteCommand {
            id: "drawer.lyrics".into(),
            label: t.palette_toggle_lyrics().into(),
            subtitle: None,
            category: PaletteCategory::Playback,
            shortcut: Some("L".into()),
            keywords: vec![],
        },
        PaletteCommand {
            id: "drawer.inspector".into(),
            label: t.palette_toggle_inspector().into(),
            subtitle: Some(t.palette_toggle_inspector_desktop_sub().into()),
            category: PaletteCategory::Curation,
            shortcut: Some("I".into()),
            keywords: vec!["codec".into(), "flac".into()],
        },
    ];

    let remote_active = connect_devices
        .iter()
        .any(|d| d.is_active && d.device_id != local_device_id);
    if remote_active || controlled_device_id.is_some() {
        commands.push(PaletteCommand {
            id: "connect.claim".into(),
            label: t.palette_connect_play_here().into(),
            subtitle: Some(t.palette_connect_play_here_desktop_sub().into()),
            category: PaletteCategory::Playback,
            shortcut: None,
            keywords: vec![
                "connect".into(),
                "local".into(),
                "claim".into(),
                "device".into(),
            ],
        });
    }
    if controlled_device_id.is_some() {
        commands.push(PaletteCommand {
            id: "connect.local".into(),
            label: t.palette_connect_return_local().into(),
            subtitle: Some(t.palette_connect_return_local_desktop_sub().into()),
            category: PaletteCategory::Playback,
            shortcut: None,
            keywords: vec![
                "connect".into(),
                "local".into(),
                "disconnect".into(),
                "remote".into(),
            ],
        });
    }

    for dev in connect_devices
        .iter()
        .filter(|d| d.device_id != local_device_id)
    {
        let dev_kw = dev.name.to_lowercase();
        let is_controlled = controlled_device_id == Some(dev.device_id.as_str());
        commands.push(PaletteCommand {
            id: format!("connect.control:{}", dev.device_id),
            label: t.palette_connect_control_device(&dev.name),
            subtitle: Some(if is_controlled {
                t.palette_connect_controlling_sub().into()
            } else {
                t.palette_connect_control_desktop_sub().into()
            }),
            category: PaletteCategory::Playback,
            shortcut: None,
            keywords: vec![
                "connect".into(),
                "remote".into(),
                "control".into(),
                dev_kw.clone(),
            ],
        });
        commands.push(PaletteCommand {
            id: format!("connect.transfer:{}", dev.device_id),
            label: t.palette_connect_transfer_device(&dev.name),
            subtitle: Some(t.palette_connect_transfer_desktop_sub().into()),
            category: PaletteCategory::Playback,
            shortcut: None,
            keywords: vec![
                "connect".into(),
                "transfer".into(),
                "handoff".into(),
                "cast".into(),
                dev_kw,
            ],
        });
    }

    commands
}

#[component]
fn AddToPlaylistModal(songs: PlaylistAddition, on_close: EventHandler<()>) -> Element {
    let t = use_i18n();
    let mut studio = use_desktop_studio();
    let player = use_player();
    let offline_only = player.offline_only();
    let has_server = studio
        .config
        .read()
        .soulbeet_base_url
        .as_deref()
        .is_some_and(|u| !u.trim().is_empty());
    let mut filter_text = use_signal(String::new);
    let mut new_name = use_signal(String::new);
    let mutating = (studio.playlist_mutating)();
    let can_edit = !offline_only && has_server && !mutating;

    let editable_playlists: Vec<_> = studio
        .playlists
        .read()
        .iter()
        .filter(|item| {
            let cat = classify_local_playlist_category(
                &item.playlist.kind,
                item.playlist.comment.as_deref(),
                item.playlist.is_smart,
            );
            !item.playlist.is_smart && !cat.is_soulbeet_mix()
        })
        .cloned()
        .collect();

    let query = filter_text().trim().to_ascii_lowercase();
    let filtered_playlists: Vec<_> = if query.is_empty() {
        editable_playlists.clone()
    } else {
        editable_playlists
            .iter()
            .filter(|p| p.playlist.name.to_ascii_lowercase().contains(&query))
            .cloned()
            .collect()
    };

    let ids_create = songs.song_ids.clone();

    rsx! {
        Modal {
            on_close: move |_| on_close.call(()),
            header: rsx! {
                div { class: "min-w-0",
                    h2 { class: "text-base font-semibold text-beet-text-primary truncate",
                        "{t.track_row_add_to_playlist()}"
                    }
                    p { class: "text-[12px] text-beet-text-secondary truncate mt-0.5",
                        "{songs.title} · {songs.artist}"
                    }
                }
            },
            div { class: "space-y-4",
                if !has_server {
                    div { class: "p-3 rounded-[10px] bg-beet-crimson-surface border border-beet-crimson-text/30 text-[12px] text-beet-crimson-text",
                        "{t.playlists_connect_edit_hint()}"
                    }
                } else if offline_only {
                    div { class: "p-3 rounded-[10px] bg-beet-surface-high border border-beet-border-default text-[12px] text-beet-text-secondary",
                        "{t.playlists_offline_add_hint()}"
                    }
                }

                // Quick create new playlist with this track
                div { class: "space-y-2",
                    p { class: "tabular-nums-mono text-[10px] font-semibold uppercase tracking-wider text-beet-text-tertiary",
                        "{t.playlists_quick_create()}"
                    }
                    div { class: "flex items-center gap-2",
                        input {
                            r#type: "text",
                            value: "{new_name}",
                            placeholder: t.playlists_new_name_placeholder(),
                            disabled: !can_edit,
                            class: "flex-1 h-9 px-3 rounded-[8px] bg-beet-surface border border-beet-border-default text-[13px] text-beet-text-primary placeholder:text-beet-text-disabled focus:border-beet-leaf-solid outline-none disabled:opacity-50",
                            oninput: move |evt| new_name.set(evt.value()),
                        }
                        button {
                            r#type: "button",
                            disabled: !can_edit || new_name().trim().is_empty(),
                            class: "inline-flex items-center gap-1.5 h-9 px-3.5 rounded-[8px] bg-beet-leaf-solid text-beet-leaf-ink text-[12px] font-semibold hover:brightness-105 disabled:opacity-40 disabled:cursor-not-allowed disabled:pointer-events-none cursor-pointer shrink-0",
                            onclick: move |_| {
                                let name = new_name().trim().to_string();
                                if !name.is_empty() {
                                    studio.create_playlist(
                                        name,
                                        None,
                                        Some(false),
                                        Some(ids_create.clone()),
                                        false,
                                        Some(on_close),
                                    );
                                }
                            },
                            IconPlus { size: 13 }
                            span { if mutating { "{t.modal_saving()}" } else { "{t.playlists_create_and_add()}" } }
                        }
                    }
                }

                // Existing editable playlists
                div { class: "space-y-2",
                    div { class: "flex items-center justify-between gap-2",
                        p { class: "tabular-nums-mono text-[10px] font-semibold uppercase tracking-wider text-beet-text-tertiary",
                            "{t.playlists_your_playlists_count(editable_playlists.len())}"
                        }
                    }

                    if editable_playlists.len() > 5 {
                        input {
                            r#type: "text",
                            value: "{filter_text}",
                            placeholder: t.playlists_filter_placeholder(),
                            class: "w-full h-8 px-3 rounded-[8px] bg-beet-surface border border-beet-border-subtle text-[12px] text-beet-text-primary placeholder:text-beet-text-disabled focus:border-beet-leaf-solid outline-none",
                            oninput: move |evt| filter_text.set(evt.value()),
                        }
                    }

                    if filtered_playlists.is_empty() {
                        p { class: "text-[12px] text-beet-text-tertiary py-3 text-center",
                            if editable_playlists.is_empty() {
                                "{t.playlists_no_editable()}"
                            } else {
                                "{t.playlists_no_match_filter()}"
                            }
                        }
                    } else {
                        div { class: "space-y-1.5 max-h-64 overflow-y-auto studio-scrollbar",
                            for item in filtered_playlists.iter() {
                                {
                                    let pid = item.playlist.id.clone();
                                    let pname = item.playlist.name.clone();
                                    let ids = songs.song_ids.clone();
                                    rsx! {
                                        button {
                                            key: "pick-pl-{item.playlist.id}",
                                            r#type: "button",
                                            disabled: !can_edit,
                                            class: "w-full flex items-center justify-between gap-3 px-3 py-2 rounded-[10px] bg-beet-surface border border-beet-border-subtle hover:border-beet-leaf-solid/40 hover:bg-beet-surface-high text-left disabled:opacity-40 disabled:cursor-not-allowed disabled:pointer-events-none cursor-pointer transition-colors",
                                            onclick: move |_| {
                                                studio.add_tracks_to_playlist(
                                                    pid.clone(),
                                                    pname.clone(),
                                                    ids.clone(),
                                                    Some(on_close),
                                                );
                                            },
                                            div { class: "flex items-center gap-2.5 min-w-0",
                                                IconListMusic { size: 14, class: "text-beet-text-tertiary shrink-0".to_string() }
                                                span { class: "text-[13px] font-medium text-beet-text-primary truncate",
                                                    "{item.playlist.name}"
                                                }
                                            }
                                            span { class: "tabular-nums-mono text-[10px] text-beet-text-tertiary shrink-0",
                                                "{t.library_track_count_upper(item.playlist.song_count.max(0) as u64)}"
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

#[component]
fn SaveQueuePlaylistModal(song_ids: Vec<String>, on_close: EventHandler<()>) -> Element {
    let t = use_i18n();
    let mut studio = use_desktop_studio();
    let player = use_player();
    let offline_only = player.offline_only();
    let has_server = studio
        .config
        .read()
        .soulbeet_base_url
        .as_deref()
        .is_some_and(|u| !u.trim().is_empty());
    let mut name = use_signal(move || t.playlists_queue_playlist_default().to_string());
    let mut is_public = use_signal(|| false);
    let mutating = (studio.playlist_mutating)();
    let can_submit = !offline_only && has_server && !mutating && !name().trim().is_empty();
    let track_count = song_ids.len();

    rsx! {
        Modal {
            on_close: move |_| on_close.call(()),
            header: rsx! {
                div { class: "min-w-0",
                    h2 { class: "text-base font-semibold text-beet-text-primary",
                        "{t.playlists_save_queue_title()}"
                    }
                    p { class: "text-[12px] text-beet-text-secondary mt-0.5",
                        "{t.playlists_tracks_in_queue(track_count as u64)}"
                    }
                }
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
                                studio.create_playlist(
                                    trimmed,
                                    None,
                                    Some(is_public()),
                                    Some(song_ids.clone()),
                                    false,
                                    Some(on_close),
                                );
                            }
                        },
                        if mutating { "{t.modal_saving()}" } else { "{t.playlists_save_playlist_btn()}" }
                    }
                }
            },
            div { class: "space-y-4",
                if !has_server {
                    div { class: "p-3 rounded-[10px] bg-beet-crimson-surface border border-beet-crimson-text/30 text-[12px] text-beet-crimson-text",
                        "{t.playlists_connect_save_hint()}"
                    }
                } else if offline_only {
                    div { class: "p-3 rounded-[10px] bg-beet-surface-high border border-beet-border-default text-[12px] text-beet-text-secondary",
                        "{t.playlists_offline_save_hint()}"
                    }
                }

                label { class: "block space-y-1.5",
                    span { class: "text-[12px] text-beet-text-secondary", "{t.playlists_name_label()}" }
                    input {
                        r#type: "text",
                        value: "{name}",
                        placeholder: t.playlists_queue_playlist_default(),
                        disabled: mutating,
                        class: "w-full h-10 px-3 rounded-[8px] bg-beet-surface border border-beet-border-default text-[14px] text-beet-text-primary placeholder:text-beet-text-disabled focus:border-beet-leaf-solid outline-none disabled:opacity-50",
                        oninput: move |evt| name.set(evt.value()),
                    }
                }

                label { class: "inline-flex items-center gap-2.5 text-[13px] text-beet-text-secondary cursor-pointer",
                    input {
                        r#type: "checkbox",
                        checked: is_public(),
                        disabled: mutating,
                        class: "accent-beet-leaf-solid cursor-pointer",
                        onchange: move |evt| is_public.set(evt.checked()),
                    }
                    span { "{t.playlists_public_desktop_label()}" }
                }
            }
        }
    }
}

/// Formats a single share entry into a human-friendly outcome message.
pub(crate) fn format_share_entry_summary_localized(entry: &ShareTrackEntry, t: Translator) -> String {
    match entry.status.as_str() {
        "shared" => {
            let mode_detail = match entry.link_mode.as_deref() {
                Some("hardlink") | Some("reflink") => t.share_mode_no_extra(),
                Some("copy") => t.share_mode_copied(),
                Some(other) => other,
                None => t.share_mode_linked(),
            };
            t.share_outcome_shared(&entry.recipient_username, mode_detail)
        }
        "would_share" => t.share_outcome_would_share(&entry.recipient_username),
        "already_in_library" => t.share_outcome_already(&entry.recipient_username),
        _ => {
            let reason = entry
                .error
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| t.share_outcome_failed_fallback());
            format!("{}: {reason}", entry.recipient_username)
        }
    }
}

#[cfg(test)]
pub(crate) fn format_share_entry_summary(entry: &ShareTrackEntry) -> String {
    format_share_entry_summary_localized(entry, Translator(soulbeet_i18n::Locale::En))
}

/// Aggregated per-recipient summary when sharing multiple tracks (e.g. a whole album).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RecipientBatchSummary {
    pub username: String,
    pub shared: usize,
    pub already_in_library: usize,
    pub failed: usize,
    pub link_modes: Vec<String>,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

pub(crate) fn summarize_by_recipient(entries: &[ShareTrackEntry]) -> Vec<RecipientBatchSummary> {
    let mut out: Vec<RecipientBatchSummary> = Vec::new();
    for entry in entries {
        let bucket = match out
            .iter_mut()
            .find(|b| b.username == entry.recipient_username)
        {
            Some(existing) => existing,
            None => {
                out.push(RecipientBatchSummary {
                    username: entry.recipient_username.clone(),
                    shared: 0,
                    already_in_library: 0,
                    failed: 0,
                    link_modes: Vec::new(),
                    errors: Vec::new(),
                    warnings: Vec::new(),
                });
                out.last_mut().expect("just pushed")
            }
        };
        match entry.status.as_str() {
            "shared" | "would_share" => {
                bucket.shared += 1;
                if let Some(ref mode) = entry.link_mode {
                    if !bucket.link_modes.iter().any(|m| m == mode) {
                        bucket.link_modes.push(mode.clone());
                    }
                }
            }
            "already_in_library" => bucket.already_in_library += 1,
            _ => {
                bucket.failed += 1;
                if let Some(ref err) = entry.error {
                    let msg = format!("{}: {err}", entry.title);
                    if !bucket.errors.iter().any(|e| e == &msg) {
                        bucket.errors.push(msg);
                    }
                }
            }
        }
        for w in &entry.warnings {
            if !bucket.warnings.iter().any(|existing| existing == w) {
                bucket.warnings.push(w.clone());
            }
        }
    }
    out
}

pub(crate) fn format_recipient_batch_line_localized(
    summary: &RecipientBatchSummary,
    t: Translator,
) -> String {
    let mut parts = Vec::new();
    if summary.shared > 0 {
        let mode_label = match summary.link_modes.as_slice() {
            [only] if only == "hardlink" || only == "reflink" => {
                format!(" ({})", t.share_mode_no_extra())
            }
            [only] if only == "copy" => format!(" ({})", t.share_mode_copied()),
            [] => String::new(),
            modes => {
                let labels: Vec<&str> = modes
                    .iter()
                    .map(|m| match m.as_str() {
                        "hardlink" => t.share_mode_linked(),
                        "reflink" => t.share_mode_instant_copy(),
                        "copy" => t.share_mode_copied(),
                        other => other,
                    })
                    .collect();
                format!(" ({})", labels.join(", "))
            }
        };
        parts.push(t.share_batch_shared(summary.shared as u64, &mode_label));
    }
    if summary.already_in_library > 0 {
        parts.push(t.share_batch_already(summary.already_in_library));
    }
    if summary.failed > 0 {
        parts.push(t.share_batch_failed(summary.failed));
    }
    if parts.is_empty() {
        t.share_batch_no_changes(&summary.username)
    } else {
        format!("{}: {}", summary.username, parts.join(", "))
    }
}

#[cfg(test)]
pub(crate) fn format_recipient_batch_line(summary: &RecipientBatchSummary) -> String {
    format_recipient_batch_line_localized(summary, Translator(soulbeet_i18n::Locale::En))
}

pub(crate) fn format_share_toast_message_localized(
    resp: &ShareTracksResponse,
    t: Translator,
) -> String {
    if resp.shared_count > 0 && resp.failed_count == 0 {
        if resp.already_in_library_count > 0 {
            t.share_toast_shared_and_already(resp.shared_count, resp.already_in_library_count)
        } else {
            t.share_toast_shared(resp.shared_count)
        }
    } else if resp.shared_count > 0 && resp.failed_count > 0 {
        t.share_toast_shared_and_failed(resp.shared_count, resp.failed_count)
    } else if resp.already_in_library_count > 0 && resp.failed_count == 0 {
        t.share_toast_already(resp.already_in_library_count)
    } else if resp.failed_count > 0 {
        t.share_toast_failed(resp.failed_count)
    } else {
        t.share_toast_no_changes().to_string()
    }
}

#[cfg(test)]
pub(crate) fn format_share_toast_message(resp: &ShareTracksResponse) -> String {
    format_share_toast_message_localized(resp, Translator(soulbeet_i18n::Locale::En))
}

pub(crate) fn share_modal_target_key(target: &ShareModalTarget) -> String {
    match target {
        ShareModalTarget::Track { song_id, .. } => format!("track-{song_id}"),
        ShareModalTarget::Album { album_id, .. } => format!("album-{album_id}"),
    }
}

pub(crate) fn intersect_selected_recipients(
    selected: &HashSet<String>,
    available_ids: &[String],
) -> Vec<String> {
    let mut ids: Vec<String> = available_ids
        .iter()
        .filter(|id| selected.contains(*id))
        .cloned()
        .collect();
    ids.sort();
    ids.dedup();
    ids
}

#[component]
fn DesktopShareModal(target: ShareModalTarget, on_close: EventHandler<()>) -> Element {
    let t = use_i18n();
    let mut studio = use_desktop_studio();
    let player = use_player();
    let offline_only = player.offline_only();
    let has_server = studio.has_soulbeet_server();

    let (query_song_id, query_album_id) = match &target {
        ShareModalTarget::Track { song_id, .. } => (Some(song_id.clone()), None),
        ShareModalTarget::Album { album_id, .. } => (None, Some(album_id.clone())),
    };

    let mut recipients_res = use_resource(move || {
        let _core = studio.core.read().clone();
        let offline = player.offline_only();
        let has_srv = studio.has_soulbeet_server();
        let song_id = query_song_id.clone();
        let album_id = query_album_id.clone();
        async move {
            if !has_srv {
                return Err(t.share_desktop_connect_hint().to_string());
            }
            if offline {
                return Err(t.share_desktop_offline_hint().to_string());
            }
            studio.list_share_recipients(song_id, album_id).await
        }
    });

    let mut selected_ids = use_signal(HashSet::<String>::new);
    let mut sharing = use_signal(|| false);
    let mut error = use_signal(|| None::<String>);
    let mut response = use_signal(|| None::<ShareTracksResponse>);

    // Ensure studio.share_submitting is always cleared if the modal unmounts.
    use_drop(move || {
        studio.share_submitting.set(false);
    });

    // Prune any selected recipient IDs that no longer exist or already own all tracks.
    use_effect(move || match &*recipients_res.read() {
        Some(Ok(recipients)) => {
            let valid_ids: HashSet<String> = recipients
                .iter()
                .filter(|r| !r.already_has_all())
                .map(|r| r.user_id.clone())
                .collect();
            let has_stale = selected_ids.peek().iter().any(|id| !valid_ids.contains(id));
            if has_stale {
                selected_ids.write().retain(|id| valid_ids.contains(id));
            }
        }
        Some(Err(_)) if !selected_ids.peek().is_empty() => {
            selected_ids.write().clear();
        }
        _ => {}
    });

    let target_for_submit = target.clone();
    let is_album = matches!(target, ShareModalTarget::Album { .. });

    let (heading, subtitle) = match &target {
        ShareModalTarget::Track {
            title,
            artist,
            album,
            ..
        } => {
            let sub = match album.as_deref().filter(|a| !a.trim().is_empty()) {
                Some(alb) => format!("{artist} · {alb}"),
                None => artist.clone(),
            };
            (title.clone(), sub)
        }
        ShareModalTarget::Album {
            title,
            artist,
            track_count,
            ..
        } => (
            title.clone(),
            format!("{artist} · {}", t.player_track_count(*track_count as u64)),
        ),
    };

    let available_recipient_ids: Vec<String> = match &*recipients_res.read() {
        Some(Ok(recipients)) => recipients
            .iter()
            .filter(|r| !r.already_has_all())
            .map(|r| r.user_id.clone())
            .collect(),
        _ => Vec::new(),
    };
    let selected_count =
        intersect_selected_recipients(&selected_ids.read(), &available_recipient_ids).len();
    let can_share =
        selected_count > 0 && !sharing() && response.read().is_none() && has_server && !offline_only;

    let run_share = move |_| {
        let current_available: Vec<String> = match &*recipients_res.peek() {
            Some(Ok(recipients)) => recipients
                .iter()
                .filter(|r| !r.already_has_all())
                .map(|r| r.user_id.clone())
                .collect(),
            _ => Vec::new(),
        };
        let recipient_user_ids =
            intersect_selected_recipients(&selected_ids.peek(), &current_available);
        if recipient_user_ids.is_empty() || *sharing.peek() {
            return;
        }
        let request = match target_for_submit.clone() {
            ShareModalTarget::Track { song_id, .. } => ShareTracksRequest {
                song_ids: vec![song_id],
                album_id: None,
                recipient_user_ids,
                dry_run: false,
            },
            ShareModalTarget::Album { album_id, .. } => ShareTracksRequest {
                song_ids: Vec::new(),
                album_id: Some(album_id),
                recipient_user_ids,
                dry_run: false,
            },
        };
        sharing.set(true);
        studio.share_submitting.set(true);
        error.set(None);
        spawn(async move {
            match studio.share_tracks(request).await {
                Ok(resp) => {
                    studio.show_notice(format_share_toast_message_localized(&resp, t));
                    response.set(Some(resp));
                }
                Err(msg) => error.set(Some(msg)),
            }
            sharing.set(false);
            studio.share_submitting.set(false);
        });
    };

    let footer = if response.read().is_some() {
        rsx! {
            div { class: "flex items-center justify-end gap-2",
                button {
                    r#type: "button",
                    class: "h-9 px-4 rounded-[10px] bg-beet-leaf-solid text-beet-leaf-ink text-[13px] font-semibold cursor-pointer hover:brightness-105 transition-[filter]",
                    onclick: move |_| on_close.call(()),
                    "{t.modal_done()}"
                }
            }
        }
    } else {
        rsx! {
            div { class: "flex items-center justify-end gap-2",
                button {
                    r#type: "button",
                    disabled: sharing(),
                    class: "h-9 px-3.5 rounded-[10px] bg-beet-surface border border-beet-border-subtle text-[13px] text-beet-text-secondary hover:text-beet-text-primary cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed",
                    onclick: move |_| {
                        if !*sharing.peek() {
                            on_close.call(());
                        }
                    },
                    "{t.modal_cancel()}"
                }
                ShareButton {
                    class: "h-9 rounded-[10px]",
                    sharing: sharing(),
                    ready: can_share,
                    selected: selected_count,
                    available: available_recipient_ids.len(),
                    on_share: run_share,
                }
            }
        }
    };

    rsx! {
        Modal {
            on_close: move |_| {
                if !*sharing.peek() {
                    on_close.call(());
                }
            },
            header: rsx! {
                div { class: "space-y-0.5",
                    h2 { class: "text-[16px] font-semibold text-beet-text-primary flex items-center gap-2",
                        IconShare2 { size: 16, class: "text-beet-leaf-text".to_string() }
                        span { if is_album { "{t.share_title_album()}" } else { "{t.share_title_track()}" } }
                    }
                    p { class: "text-[12px] text-beet-text-tertiary",
                        "{t.share_subtitle()}"
                    }
                }
            },
            footer: Some(footer),

            div { class: "space-y-4",
                // Target summary card
                div { class: "flex items-center gap-3 p-3 rounded-[10px] bg-beet-surface border border-beet-border-subtle",
                    div { class: "w-10 h-10 rounded-[8px] bg-beet-surface-high border border-beet-border-subtle flex items-center justify-center shrink-0 text-beet-leaf-text",
                        if is_album {
                            IconDisc3 { size: 18 }
                        } else {
                            IconMusic { size: 18 }
                        }
                    }
                    div { class: "min-w-0 flex-1",
                        p { class: "text-[14px] font-semibold text-beet-text-primary truncate",
                            "{heading}"
                        }
                        p { class: "text-[12px] text-beet-text-secondary truncate",
                            "{subtitle}"
                        }
                    }
                }

                if let Some(err) = error() {
                    div { class: "rounded-[10px] bg-beet-crimson-surface border border-beet-crimson-text/30 px-3.5 py-2.5 text-[12px] text-beet-crimson-text break-words",
                        "{err}"
                    }
                }

                // Result view or recipient selector
                if let Some(resp) = response.read().clone() {
                    div { class: "space-y-3",
                        div { class: "flex flex-wrap items-center gap-2",
                            if resp.shared_count > 0 {
                                span { class: "inline-flex items-center gap-1 px-2.5 py-1 rounded-full bg-beet-leaf-surface border border-beet-leaf-solid/30 text-beet-leaf-text text-[11px] font-medium tabular-nums-mono",
                                    IconCheck { size: 12 }
                                    "{t.share_shared_pill(resp.shared_count)}"
                                }
                            }
                            if resp.already_in_library_count > 0 {
                                span { class: "inline-flex items-center gap-1 px-2.5 py-1 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-secondary text-[11px] font-medium tabular-nums-mono",
                                    "{t.share_batch_already(resp.already_in_library_count)}"
                                }
                            }
                            if resp.failed_count > 0 {
                                span { class: "inline-flex items-center gap-1 px-2.5 py-1 rounded-full bg-beet-crimson-surface border border-beet-crimson-text/30 text-beet-crimson-text text-[11px] font-medium tabular-nums-mono",
                                    "{t.share_batch_failed(resp.failed_count)}"
                                }
                            }
                        }

                        if !is_album {
                            div { class: "space-y-1.5",
                                for entry in resp.entries.iter() {
                                    {
                                        let line = format_share_entry_summary_localized(entry, t);
                                        let row_cls = match entry.status.as_str() {
                                            "shared" => "bg-beet-leaf-surface/60 border-beet-leaf-solid/30 text-beet-leaf-text",
                                            "already_in_library" => "bg-beet-surface border-beet-border-subtle text-beet-text-secondary",
                                            _ => "bg-beet-crimson-surface/60 border-beet-crimson-text/30 text-beet-crimson-text",
                                        };
                                        rsx! {
                                            div {
                                                key: "res-{entry.recipient_user_id}-{entry.song_id}",
                                                class: "px-3 py-2 rounded-[8px] border text-[12px] space-y-1 {row_cls}",
                                                p { class: "font-medium", "{line}" }
                                                for w in entry.warnings.iter() {
                                                    p { class: "text-[11px] text-beet-gold", "{w}" }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        } else {
                            {
                                let summaries = summarize_by_recipient(&resp.entries);
                                rsx! {
                                    div { class: "space-y-1.5 max-h-60 overflow-y-auto studio-scrollbar pr-1",
                                        for summary in summaries.iter() {
                                            {
                                                let line = format_recipient_batch_line_localized(summary, t);
                                                let row_cls = if summary.failed > 0 && summary.shared == 0 {
                                                    "bg-beet-crimson-surface/60 border-beet-crimson-text/30 text-beet-crimson-text"
                                                } else if summary.shared > 0 {
                                                    "bg-beet-leaf-surface/60 border-beet-leaf-solid/30 text-beet-leaf-text"
                                                } else {
                                                    "bg-beet-surface border-beet-border-subtle text-beet-text-secondary"
                                                };
                                                rsx! {
                                                    div {
                                                        key: "sum-{summary.username}",
                                                        class: "px-3 py-2 rounded-[8px] border text-[12px] space-y-1 {row_cls}",
                                                        p { class: "font-medium", "{line}" }
                                                        for err_line in summary.errors.iter() {
                                                            p { class: "text-[11px] text-beet-crimson-text", "{err_line}" }
                                                        }
                                                        for w in summary.warnings.iter() {
                                                            p { class: "text-[11px] text-beet-gold", "{w}" }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        if let Some(scan) = resp.scan_status.as_deref() {
                            p { class: "text-[11px] text-beet-text-tertiary tabular-nums-mono",
                                "{t.share_navidrome_scan(scan)}"
                            }
                        }
                    }
                } else {
                    match &*recipients_res.read() {
                        None => rsx! {
                            div { class: "py-6 flex items-center justify-center gap-2 text-[13px] text-beet-text-tertiary",
                                IconLoader { size: 15 }
                                span { "{t.share_loading_recipients()}" }
                            }
                        },
                        Some(Err(err_msg)) => rsx! {
                            div { class: "rounded-[10px] bg-beet-crimson-surface border border-beet-crimson-text/30 p-3.5 text-[12px] text-beet-crimson-text space-y-2",
                                p { "{err_msg}" }
                                if has_server && !offline_only {
                                    button {
                                        r#type: "button",
                                        class: "h-7 px-3 rounded-[8px] bg-beet-surface border border-beet-border-default text-beet-text-primary text-[11px] cursor-pointer",
                                        onclick: move |_| recipients_res.restart(),
                                        "{t.modal_retry()}"
                                    }
                                }
                            }
                        },
                        Some(Ok(recipients)) if recipients.is_empty() => rsx! {
                            div { class: "rounded-[10px] bg-beet-surface border border-beet-border-subtle p-5 text-center space-y-1.5",
                                p { class: "text-[13px] font-medium text-beet-text-primary",
                                    "{t.share_no_recipients_title()}"
                                }
                                p { class: "text-[12px] text-beet-text-tertiary leading-relaxed",
                                    "{t.share_no_recipients_desktop_body()}"
                                }
                            }
                        },
                        Some(Ok(recipients)) => {
                            let shareable_ids: Vec<String> = recipients
                                .iter()
                                .filter(|r| !r.already_has_all())
                                .map(|r| r.user_id.clone())
                                .collect();
                            let all_selected = !shareable_ids.is_empty()
                                && shareable_ids.iter().all(|id| selected_ids.read().contains(id));
                            let everyone_has_it = shareable_ids.is_empty();
                            rsx! {
                                div { class: "space-y-2.5",
                                    div { class: "flex items-center justify-between text-[12px]",
                                        span { class: "font-medium text-beet-text-secondary",
                                            "{t.share_share_with_label()}"
                                        }
                                        if shareable_ids.len() > 1 {
                                            button {
                                                r#type: "button",
                                                disabled: sharing(),
                                                class: "text-beet-accent-text hover:underline cursor-pointer text-[11px] disabled:opacity-45 disabled:cursor-not-allowed disabled:pointer-events-none",
                                                onclick: move |_| {
                                                    if *sharing.peek() {
                                                        return;
                                                    }
                                                    if all_selected {
                                                        selected_ids.write().clear();
                                                    } else {
                                                        selected_ids.set(shareable_ids.iter().cloned().collect());
                                                    }
                                                },
                                                if all_selected { "{t.modal_clear_all()}" } else { "{t.modal_select_all()}" }
                                            }
                                        }
                                    }

                                    div { class: "space-y-1.5 max-h-56 overflow-y-auto studio-scrollbar pr-1",
                                        for recip in recipients.iter() {
                                            {
                                                let uid = recip.user_id.clone();
                                                let already_has = recip.already_has_all();
                                                let partial_label = if recip.has_partial() {
                                                    recip
                                                        .owned_track_count
                                                        .zip(recip.total_track_count)
                                                        .map(|(owned, total)| t.share_has_of_total(owned, total))
                                                } else {
                                                    None
                                                };
                                                if already_has {
                                                    rsx! {
                                                        div {
                                                            key: "share-recip-{recip.user_id}",
                                                            class: "flex items-center justify-between gap-3 px-3 py-2.5 rounded-[10px] border bg-beet-surface/60 border-beet-border-subtle text-beet-text-tertiary opacity-75 cursor-default",
                                                            div { class: "flex items-center gap-2.5 min-w-0",
                                                                IconCheck { size: 14, class: "text-beet-leaf-text shrink-0".to_string() }
                                                                span { class: "text-[13px] font-medium truncate",
                                                                    "{recip.username}"
                                                                }
                                                            }
                                                            span { class: "inline-flex items-center px-2 py-0.5 rounded-full bg-beet-surface-high border border-beet-border-default text-[11px] font-medium text-beet-text-secondary shrink-0",
                                                                "{t.share_already_in_library()}"
                                                            }
                                                        }
                                                    }
                                                } else {
                                                    let is_checked = selected_ids.read().contains(&uid);
                                                    let row_cls = if is_checked {
                                                        "bg-beet-leaf-surface/50 border-beet-leaf-solid/40 text-beet-text-primary"
                                                    } else {
                                                        "bg-beet-surface hover:bg-beet-surface-high border-beet-border-subtle text-beet-text-secondary"
                                                    };
                                                    rsx! {
                                                        label {
                                                            key: "share-recip-{recip.user_id}",
                                                            class: "flex items-center justify-between gap-3 px-3 py-2.5 rounded-[10px] border transition-colors cursor-pointer {row_cls}",
                                                            div { class: "flex items-center gap-2.5 min-w-0",
                                                                input {
                                                                    r#type: "checkbox",
                                                                    class: "rounded accent-beet-leaf-solid cursor-pointer shrink-0",
                                                                    checked: is_checked,
                                                                    disabled: sharing(),
                                                                    onchange: move |_| {
                                                                        let mut set = selected_ids.write();
                                                                        if set.contains(&uid) {
                                                                            set.remove(&uid);
                                                                        } else {
                                                                            set.insert(uid.clone());
                                                                        }
                                                                    },
                                                                }
                                                                span { class: "text-[13px] font-medium truncate",
                                                                    "{recip.username}"
                                                                }
                                                            }
                                                            div { class: "flex items-center gap-2 shrink-0",
                                                                if let Some(partial) = partial_label {
                                                                    span { class: "inline-flex items-center px-2 py-0.5 rounded-full bg-beet-gold/10 border border-beet-gold/30 text-[11px] font-medium text-beet-gold tabular-nums-mono",
                                                                        "{partial}"
                                                                    }
                                                                }
                                                                if is_checked {
                                                                    IconCheck { size: 14, class: "text-beet-leaf-text shrink-0".to_string() }
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }

                                    if everyone_has_it {
                                        p { class: "text-[12px] text-beet-text-tertiary",
                                            if is_album {
                                                "{t.share_everyone_has_album()}"
                                            } else {
                                                "{t.share_everyone_has_track()}"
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
mod share_modal_tests {
    use super::*;

    fn sample_entry(
        recipient: &str,
        status: &str,
        link_mode: Option<&str>,
        error: Option<&str>,
    ) -> ShareTrackEntry {
        ShareTrackEntry {
            song_id: "s1".into(),
            title: "Song One".into(),
            artist: "Artist".into(),
            album: "Album".into(),
            recipient_user_id: format!("u-{recipient}"),
            recipient_username: recipient.into(),
            status: status.into(),
            link_mode: link_mode.map(str::to_string),
            target_path: None,
            target_song_id: None,
            error: error.map(str::to_string),
            warnings: Vec::new(),
        }
    }

    #[test]
    fn formats_single_share_outcomes_clearly() {
        assert_eq!(
            format_share_entry_summary(&sample_entry("bob", "shared", Some("hardlink"), None)),
            "Shared with bob (no extra storage used)"
        );
        assert_eq!(
            format_share_entry_summary(&sample_entry("eva", "shared", Some("reflink"), None)),
            "Shared with eva (no extra storage used)"
        );
        assert_eq!(
            format_share_entry_summary(&sample_entry("frank", "shared", Some("copy"), None)),
            "Shared with frank (copied)"
        );
        assert_eq!(
            format_share_entry_summary(&sample_entry(
                "carol",
                "already_in_library",
                None,
                None
            )),
            "Already in carol's library"
        );
        assert_eq!(
            format_share_entry_summary(&sample_entry(
                "dave",
                "failed",
                None,
                Some("Recipient disabled sharing")
            )),
            "dave: Recipient disabled sharing"
        );
    }

    #[test]
    fn aggregates_album_share_entries_per_recipient() {
        let mut warn_entry = sample_entry("bob", "shared", Some("hardlink"), None);
        warn_entry.warnings.push("Scan delayed".into());
        let entries = vec![
            warn_entry,
            sample_entry("bob", "shared", Some("hardlink"), None),
            sample_entry("bob", "already_in_library", None, None),
            sample_entry("carol", "failed", None, Some("Disk full")),
        ];
        let sums = summarize_by_recipient(&entries);
        assert_eq!(sums.len(), 2);
        assert_eq!(
            format_recipient_batch_line(&sums[0]),
            "bob: 2 tracks shared (no extra storage used), 1 already in library"
        );
        assert_eq!(sums[0].warnings, vec!["Scan delayed".to_string()]);
        assert_eq!(format_recipient_batch_line(&sums[1]), "carol: 1 failed");
        assert_eq!(sums[1].errors, vec!["Song One: Disk full".to_string()]);
    }

    #[test]
    fn formats_share_toast_messages_for_all_outcomes() {
        let shared_only = ShareTracksResponse {
            batch_id: "b1".into(),
            dry_run: false,
            shared_count: 3,
            already_in_library_count: 0,
            failed_count: 0,
            scan_status: None,
            entries: Vec::new(),
        };
        assert_eq!(format_share_toast_message(&shared_only), "Shared 3 tracks.");

        let mixed = ShareTracksResponse {
            shared_count: 1,
            already_in_library_count: 2,
            ..shared_only.clone()
        };
        assert_eq!(
            format_share_toast_message(&mixed),
            "Shared 1 track (2 already in library)."
        );

        let already = ShareTracksResponse {
            shared_count: 0,
            already_in_library_count: 1,
            failed_count: 0,
            ..shared_only.clone()
        };
        assert_eq!(
            format_share_toast_message(&already),
            "Track is already in recipient's library."
        );

        let failed = ShareTracksResponse {
            shared_count: 0,
            already_in_library_count: 0,
            failed_count: 2,
            ..shared_only
        };
        assert_eq!(
            format_share_toast_message(&failed),
            "Share failed for 2 tracks."
        );
    }

    #[test]
    fn derives_distinct_modal_keys_and_intersects_selected_recipients() {
        let track_target = ShareModalTarget::Track {
            song_id: "s-42".into(),
            title: "Song".into(),
            artist: "Artist".into(),
            album: None,
        };
        let album_target = ShareModalTarget::Album {
            album_id: "a-99".into(),
            title: "Album".into(),
            artist: "Artist".into(),
            track_count: 8,
        };
        assert_eq!(share_modal_target_key(&track_target), "track-s-42");
        assert_eq!(share_modal_target_key(&album_target), "album-a-99");

        let selected: HashSet<String> = ["u-bob", "u-stale", "u-alice"]
            .into_iter()
            .map(str::to_string)
            .collect();
        let available = vec!["u-bob".to_string(), "u-carol".to_string()];
        assert_eq!(
            intersect_selected_recipients(&selected, &available),
            vec!["u-bob".to_string()]
        );
    }

    #[test]
    fn build_palette_commands_includes_dynamic_connect_actions() {
        let devices = vec![
            ConnectDevice {
                device_id: "desk-1".into(),
                name: "Studio Desk".into(),
                platform: shared::client::DevicePlatform::Desktop,
                is_active: false,
                last_seen_unix: 100,
                snapshot: None,
            },
            ConnectDevice {
                device_id: "phone-1".into(),
                name: "Pixel Phone".into(),
                platform: shared::client::DevicePlatform::Android,
                is_active: true,
                last_seen_unix: 100,
                snapshot: None,
            },
        ];

        let cmds = build_palette_commands(
            false,
            false,
            audio_mpv::ReplayGainMode::Track,
            &devices,
            "desk-1",
            Some("phone-1"),
        );
        let ids: Vec<&str> = cmds.iter().map(|c| c.id.as_str()).collect();
        assert!(ids.contains(&"connect.claim"));
        assert!(ids.contains(&"connect.local"));
        assert!(cmds
            .iter()
            .any(|c| c.id == "connect.local" && c.label == "Connect: Return to local control"));
        assert!(ids.contains(&"connect.control:phone-1"));
        assert!(ids.contains(&"connect.transfer:phone-1"));
        assert!(!ids.contains(&"connect.control:desk-1"));
        assert!(!ids.contains(&"connect.transfer:desk-1"));

        // When no remote device is active and none controlled, claim and return-to-local are omitted.
        let mut local_active = devices;
        local_active[0].is_active = true;
        local_active[1].is_active = false;
        let cmds_local = build_palette_commands(
            false,
            false,
            audio_mpv::ReplayGainMode::Track,
            &local_active,
            "desk-1",
            None,
        );
        assert!(!cmds_local.iter().any(|c| c.id == "connect.claim"));
        assert!(!cmds_local.iter().any(|c| c.id == "connect.local"));
    }
}
