//! 3-pane adaptive Refined Midnight Studio shell (`StudioShell`) replacing the legacy navbar.

use dioxus::prelude::*;
use dioxus::router::Navigator;
use shared::changelog::{changelog, running_version};
use shared::download::DownloadableItem;
use shared::recommendation::ContextualMixKind;
use shared::system::NavidromeStatus;
use soulbeet_i18n::{use_i18n, Locale, Translator};
use ui::{
    format_mix_title, friendly_error, use_is_overlay_viewport, use_player, AcquireStageBadge,
    AcquireTransferRow, AddToPlaylistModal, AlbumDeleteGuardModal, CommandPalette,
    CreateEditPlaylistModal, Downloads, DrawerTab, IconDownload, IconLoader, IconX, Modal,
    MultiListenerGuardModal, PaletteCategory, PaletteCommand, SearchPrefill, SearchReset,
    ShareModal, ShortcutsModal, SidebarPlaylistItem, StatusAction, StatusBanner, StudioMobileNav,
    StudioNavSection, StudioPlayerBar, StudioRightDrawer, StudioSidebar, StudioTopBar,
    TrackRetagModal, UndoSnackbar, WhatsNew,
};

use crate::auth::use_auth;
use crate::shortcuts::use_studio_shortcuts;
use crate::views::settings::{focus_settings_group, SettingsFocus};
use crate::views::{
    LiveNotificationToast, NotificationsDrawer, SearchRouteQuery, SettingsTab, SharedBatchModal,
    SsoLinkNotice,
};
use crate::web_player::{
    clear_persisted_web_session, is_remote_connect_device_active, use_studio, AcquireTrackState,
    ManualChoiceModalState, PlaylistModalState, WebStudioProvider,
};
use crate::Route;

fn active_translator() -> Translator {
    dioxus::core::Runtime::try_current()
        .and_then(|_| try_consume_context::<Signal<Locale>>())
        .map(|sig| Translator(sig()))
        .unwrap_or(Translator(Locale::En))
}

/// Converts tracked `AcquireTrackState` entries into localized unified `AcquireTransferRow` cards
/// shared between the Top-Bar Transfers Drawer and `Activity > Transfers`.
pub(crate) fn build_acquire_transfer_rows_localized(
    states: &std::collections::HashMap<String, AcquireTrackState>,
    t: Translator,
) -> Vec<AcquireTransferRow> {
    states
        .iter()
        .map(|(key, item)| {
            let (stage_label, needs_attention, is_failed, status_detail) = match &item.badge {
                AcquireStageBadge::Acquiring { label } => (
                    t.downloads_state_downloading().to_string(),
                    false,
                    false,
                    label
                        .clone()
                        .filter(|l| !l.trim().is_empty())
                        .or_else(|| Some(t.library_acquire_downloading_body().to_string())),
                ),
                AcquireStageBadge::Importing => (
                    t.downloads_state_organizing().to_string(),
                    false,
                    false,
                    Some(t.library_acquire_organizing_body().to_string()),
                ),
                AcquireStageBadge::Indexing => (
                    t.downloads_adding_to_library().to_string(),
                    false,
                    false,
                    Some(t.library_acquire_indexing_body().to_string()),
                ),
                AcquireStageBadge::NeedsManualChoice { .. } => (
                    t.share_capture_choose_version().to_string(),
                    true,
                    false,
                    Some(t.library_acquire_choose_body().to_string()),
                ),
                AcquireStageBadge::Failed { message } => (
                    t.downloads_state_failed().to_string(),
                    false,
                    true,
                    message
                        .clone()
                        .filter(|m| !m.trim().is_empty())
                        .or_else(|| Some(t.library_acquire_failed_body().to_string())),
                ),
            };
            AcquireTransferRow {
                key: key.clone(),
                title: item.request.title.clone(),
                artist: item.request.artist.clone(),
                stage_label,
                needs_attention,
                is_failed,
                can_pick_source: item.manual_choice.is_some(),
                status_detail,
            }
        })
        .collect()
}

/// Converts tracked `AcquireTrackState` entries into unified `AcquireTransferRow` cards
/// shared between the Top-Bar Transfers Drawer and `Activity > Transfers`.
pub(crate) fn build_acquire_transfer_rows(
    states: &std::collections::HashMap<String, AcquireTrackState>,
) -> Vec<AcquireTransferRow> {
    build_acquire_transfer_rows_localized(states, active_translator())
}

/// In-app navigation stack provided by `StudioShellContent` so detail views can use
/// history-aware back navigation and fall back to Library when opened via a direct deep link.
#[derive(Clone, Copy)]
pub(crate) struct StudioBackHistory(pub Signal<Vec<Route>>);

/// Counts items requiring user attention across downloads (non-AlreadyInLibrary `ImportSkipped`
/// and `Failed`, deduplicated by non-empty `batch_id` so multi-track albums count once) and
/// acquisitions awaiting manual source choice (`NeedsManualChoice`) or failed (`Failed`).
#[cfg(test)]
fn count_needs_attention(
    downloads: &std::collections::HashMap<String, shared::download::DownloadProgress>,
    acquire_states: &std::collections::HashMap<String, crate::web_player::AcquireTrackState>,
) -> usize {
    crate::web_player::count_total_needs_attention(downloads, acquire_states)
}

/// Outer layout component wired into Dioxus Router for all authenticated routes.
#[cfg(feature = "web")]
const OLED_MODE_STORAGE_KEY: &str = "soulbeet_oled_mode";

/// Reactive True-Black OLED theme toggle provided by [`StudioShell`].
#[derive(Clone, Copy)]
pub(crate) struct OledMode(pub Signal<bool>);

fn load_oled_mode() -> bool {
    #[cfg(feature = "web")]
    {
        web_sys::window()
            .and_then(|w| w.local_storage().ok().flatten())
            .and_then(|s| s.get_item(OLED_MODE_STORAGE_KEY).ok().flatten())
            .as_deref()
            == Some("true")
    }
    #[cfg(not(feature = "web"))]
    {
        false
    }
}

fn apply_oled_attr(enabled: bool) {
    #[cfg(feature = "web")]
    {
        if let Some(root) = web_sys::window()
            .and_then(|w| w.document())
            .and_then(|d| d.document_element())
        {
            let _ = root.set_attribute("data-oled", if enabled { "true" } else { "false" });
        }
    }
    #[cfg(not(feature = "web"))]
    {
        let _ = enabled;
    }
}

/// Persists `soulbeet_oled_mode` in `localStorage` and updates the active OLED signal + `<html>` attribute.
pub(crate) fn set_web_oled_mode(mut oled: Signal<bool>, enabled: bool) {
    oled.set(enabled);
    #[cfg(feature = "web")]
    {
        if let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
            let _ = storage.set_item(
                OLED_MODE_STORAGE_KEY,
                if enabled { "true" } else { "false" },
            );
        }
    }
    apply_oled_attr(enabled);
}

/// Dioxus 0.7's `#[route("/path?:param")]` macro formats `None` query params with a trailing `?`
/// (e.g. `/settings?`). Strip an empty trailing `?` cleanly via `history.replaceState` while
/// preserving router history state so address-bar URLs stay clean (`/settings`, `/library`, etc.).
#[cfg(feature = "web")]
fn strip_dangling_query_mark() {
    let Some(win) = web_sys::window() else {
        return;
    };
    let loc = win.location();
    let (Ok(href), Ok(search), Ok(pathname), Ok(hash), Ok(history)) = (
        loc.href(),
        loc.search(),
        loc.pathname(),
        loc.hash(),
        win.history(),
    ) else {
        return;
    };
    if search.is_empty() && (href.ends_with('?') || href.contains("?#")) {
        let state = history.state().unwrap_or(wasm_bindgen::JsValue::NULL);
        let clean = format!("{pathname}{hash}");
        let _ = history.replace_state_with_url(&state, "", Some(&clean));
    }
}

#[component]
pub fn StudioShell() -> Element {
    let auth = use_auth();
    let uid_key = auth.user_id().unwrap_or_default();
    rsx! {
        WebStudioProvider {
            key: "{uid_key}",
            StudioShellContent {}
        }
    }
}

#[component]
fn StudioShellContent() -> Element {
    let t = use_i18n();
    let mut auth = use_auth();
    let settings = ui::use_settings();
    let player = use_player();
    let mut studio = use_studio();
    let nav = use_navigator();
    let route = use_route::<Route>();

    // Install global keyboard shortcuts (Space, Arrows, /, S, 1-5, P, X, L, Q, I, R, M, Ctrl+K, Esc)
    use_studio_shortcuts();

    // Track in-app navigation history for detail view back pills & auto-close right drawer on
    // route change strictly in overlay mode (< xl). On xl+ desktop, the docked drawer persists!
    let is_overlay_viewport = use_is_overlay_viewport();
    let mut back_history = use_signal(|| vec![route.clone()]);
    use_context_provider(|| StudioBackHistory(back_history));

    let mut prev_route = use_signal(|| route.clone());
    use_effect(use_reactive(&route, move |current_route| {
        #[cfg(feature = "web")]
        strip_dangling_query_mark();
        if *prev_route.peek() == current_route {
            return;
        }
        let old_route = prev_route.peek().clone();
        prev_route.set(current_route.clone());
        let same_page_query_change =
            std::mem::discriminant(&old_route) == std::mem::discriminant(&current_route)
                && matches!(
                    current_route,
                    Route::DiscoverPage { .. }
                        | Route::SearchPage { .. }
                        | Route::LibraryPage { .. }
                        | Route::ActivityPage { .. }
                        | Route::SettingsPage { .. }
                );
        {
            let mut stack = back_history.write();
            if same_page_query_change {
                if let Some(last) = stack.last_mut() {
                    *last = current_route.clone();
                } else {
                    stack.push(current_route.clone());
                }
            } else if stack.len() >= 2 && stack[stack.len() - 2] == current_route {
                stack.pop();
            } else if stack.last() != Some(&current_route) {
                stack.push(current_route.clone());
                if stack.len() > 50 {
                    stack.remove(0);
                }
            }
        }
        if *is_overlay_viewport.peek() && studio.drawer_tab.peek().is_some() {
            studio.drawer_tab.set(None);
        }
    }));

    // Shell-scoped 3.5s auto-dismiss for status toasts so route transitions never orphan a toast.
    use_effect(move || {
        let gen = (studio.toast_gen)();
        if studio.toast_notice.peek().is_none() {
            return;
        }
        spawn(async move {
            ui::sleep_ms(3500).await;
            if *studio.toast_gen.peek() == gen {
                studio.toast_notice.set(None);
            }
        });
    });

    // Shell-scoped playlist refresh so child route unmounts (e.g. deleting a playlist then
    // navigating to Library) never cancel the spawned fetch.
    let mut playlists_refresh_req_id = use_signal(|| 0u64);
    use_effect(move || {
        let tick = (studio.playlists_refresh_tick)();
        if tick == 0 {
            return;
        }
        let Some(info) = studio.navidrome_info() else {
            return;
        };
        let next_req = playlists_refresh_req_id.peek().wrapping_add(1);
        playlists_refresh_req_id.set(next_req);
        spawn(async move {
            if let Ok(list) = crate::navidrome_web::fetch_playlists(&info).await {
                if *playlists_refresh_req_id.peek() == next_req {
                    studio.set_classified_playlists(list);
                }
            }
        });
    });

    // Shell-scoped contextual mixes refresh so navigating away from Settings after toggling
    // Discovery or Seasonal Mixes never cancels the in-flight fetch.
    use_effect(move || {
        let tick = (studio.contextual_mixes_refresh_tick)();
        if tick == 0 {
            return;
        }
        let gen = studio.next_contextual_mixes_gen();
        let live_location = *studio.live_weather_location.peek();
        spawn(async move {
            let (res, perm_denied) =
                crate::web_player::fetch_contextual_mixes_with_context(&auth, live_location).await;
            if perm_denied {
                studio.set_live_weather_location(false);
            }
            if let Ok(mixes) = res {
                if studio.apply_contextual_mixes_if_current(gen, mixes) {
                    let next_rev = studio.mixes_rev.peek().wrapping_add(1);
                    studio.mixes_rev.set(next_rev);
                }
            }
        });
    });

    // Contexts expected by existing Search & Settings views
    let search_reset = use_signal(|| 0);
    let search_prefill = use_signal(|| None::<(String, String)>);
    let sso_link_notice = use_signal(|| None::<api::auth::SsoLinkResult>);
    let oled_mode = use_signal(load_oled_mode);
    use_context_provider(|| SearchReset(search_reset));
    use_context_provider(|| SearchPrefill(search_prefill));
    use_context_provider(|| SsoLinkNotice(sso_link_notice));
    use_context_provider(|| OledMode(oled_mode));

    use_effect(move || {
        apply_oled_attr(oled_mode());
    });

    // Changelog / "What's new" check (preserved from ui::Layout)
    let seen = use_resource(move || async move { auth.call(api::get_changelog_seen()).await });
    let mut auto_closed = use_signal(|| false);
    let mut showing_all_whats_new = use_signal(|| false);
    let unseen_notes = match &*seen.read() {
        Some(Ok(version)) if !auto_closed() => changelog()
            .unseen(*version, running_version())
            .into_iter()
            .cloned()
            .collect::<Vec<_>>(),
        _ => Vec::new(),
    };

    let mut logout_error = use_signal(|| None::<String>);
    let do_logout = move || {
        spawn(async move {
            // Flush any staged pending-discovery drop and unregister Web Push on the server
            // (short timeout so offline sign-out never blocks) before ending the session.
            // Only remove the local browser subscription once `auth.logout()` succeeds.
            studio.flush_pending_drops_now(auth).await;
            crate::push_bridge::best_effort_unregister_push_on_server(1500).await;
            let failed = auth.logout().await.err();
            if failed.is_none() {
                crate::push_bridge::unsubscribe_local_best_effort();
                clear_persisted_web_session();
            }
            logout_error.set(failed.map(|e| t.library_sign_out_failed(friendly_error(&e))));
        });
    };

    let active_section = route_to_section(&route);
    let offline_only = player.offline_only();
    let active_transfers = studio.active_transfers_count();
    let needs_attention = studio.needs_attention_count();
    let acquire_transfer_rows =
        build_acquire_transfer_rows_localized(&studio.acquire_states.read(), t);
    let acquiring_in_flight = studio.has_active_acquisitions();

    let overlaid_mixes = {
        let raw_mixes = studio.contextual_mixes.read();
        let progress = studio.discovery_progress.read();
        ui::overlay_mix_preparation(&raw_mixes, progress.as_ref())
    };
    let pinned_seasonal = overlaid_mixes
        .iter()
        .find(|m| m.kind == ContextualMixKind::Seasonal && (m.track_count > 0 || m.is_preparing()))
        .cloned();
    let pinned_seasonal_slug = pinned_seasonal.as_ref().map(|m| m.slug.as_str());

    let mut matched_mix_slugs = std::collections::HashSet::<String>::new();
    let mut sidebar_playlists: Vec<SidebarPlaylistItem> = studio
        .playlists
        .read()
        .iter()
        .filter_map(|p| {
            let matched_mix = overlaid_mixes
                .iter()
                .find(|m| m.navidrome_playlist_id.as_deref() == Some(p.id.as_str()));
            let is_preparing = matched_mix.is_some_and(|m| m.is_preparing());
            let is_actively_preparing = matched_mix.is_some_and(|m| m.is_actively_preparing());
            let is_queued = matched_mix.is_some_and(|m| m.is_queued());
            if p.category == ui::PlaylistCategory::Seasonal && p.song_count == 0 && !is_preparing {
                return None;
            }
            if let Some(m) = matched_mix {
                matched_mix_slugs.insert(m.slug.clone());
            }
            Some(SidebarPlaylistItem {
                id: p.id.clone(),
                name: matched_mix
                    .map(ui::format_mix_title)
                    .unwrap_or_else(|| p.name.clone()),
                song_count: p.song_count,
                is_smart: p.is_smart,
                is_offline_pinned: false,
                category: p.category,
                is_preparing,
                is_actively_preparing,
                is_queued,
                preparing_label: matched_mix.and_then(ui::sidebar_preparation_label),
            })
        })
        .collect();

    for mix in &overlaid_mixes {
        if !mix.is_preparing() {
            continue;
        }
        if pinned_seasonal_slug == Some(mix.slug.as_str()) {
            continue;
        }
        if matched_mix_slugs.contains(&mix.slug) {
            continue;
        }
        let category = match mix.kind {
            ContextualMixKind::Seasonal => ui::PlaylistCategory::Seasonal,
            ContextualMixKind::Rolling => ui::PlaylistCategory::Discovery,
            ContextualMixKind::Moment => ui::PlaylistCategory::MomentMix,
        };
        sidebar_playlists.push(SidebarPlaylistItem {
            id: format!("mix:{}", mix.slug),
            name: ui::format_mix_title(mix),
            song_count: mix.track_count,
            is_smart: true,
            is_offline_pinned: false,
            category,
            is_preparing: true,
            is_actively_preparing: mix.is_actively_preparing(),
            is_queued: mix.is_queued(),
            preparing_label: ui::sidebar_preparation_label(mix),
        });
    }

    let culture_badge = {
        let prof = studio.culture_profile.read();
        prof.effective_country().map(|cc| {
            let pct = (prof.local_culture_ratio.clamp(0.0, 1.0) * 100.0).round() as u8;
            t.library_culture_local_pct(cc.to_ascii_uppercase(), pct)
        })
    };

    let palette_open = (studio.cmdk_open)();
    let palette_commands = if palette_open {
        let account_edits = settings
            .get()
            .is_some_and(|s| s.supports_settings_preconditions);
        build_palette_commands(&studio, &player, t, auth.is_admin(), account_edits)
    } else {
        Vec::new()
    };

    let active_drop = studio.pending_drops.read().active().cloned();
    let current_guard_modal = studio.guard_modal.read().clone();
    let current_guard_loading = studio.guard_modal_loading.read().clone();
    let current_album_guard_modal = studio.album_guard_modal.read().clone();
    let current_album_guard_loading = studio.album_guard_modal_loading.read().clone();
    let current_playlist_modal = studio.playlist_modal.read().clone();
    let current_share_modal = studio.share_modal.read().clone();
    let current_shared_batch_modal = studio.shared_batch_modal.read().clone();
    let current_manual_modal = studio.manual_choice_modal.read().clone();
    let current_toast = studio.toast_notice.read().clone();
    let current_retag_song_id = (studio.retag_modal_song_id)();
    let hide_topbar_search = matches!(route, Route::SearchPage { .. });
    let page_title = route_page_title_localized(&route, t);

    rsx! {
        document::Title { "{page_title}" }
        // Pin the shell to the live layout viewport (`fixed inset-0`) instead of `h-screen`
        // (`100vh`). On iOS Safari and iOS Home Screen Web Apps, `100vh` can exceed the
        // visible viewport height, pushing `StudioMobileNav` off the bottom edge of the screen.
        div {
            "data-oled": if oled_mode() { "true" } else { "false" },
            // A focus jump may scroll the main pane, never the player or header.
            class: "fixed inset-0 overflow-clip flex flex-col bg-beet-canvas text-beet-text-primary",
            // Main 3-Pane Body (Left Rail + Center Stage + Right Drawer)
            div { class: "flex-1 min-h-0 flex overflow-hidden",
                StudioSidebar {
                    active: active_section,
                    on_navigate: move |section| navigate_to_section(nav, section),
                    offline_only,
                    on_toggle_offline: move |next| player.set_offline_only(next),
                    show_offline_toggle: false,
                    active_transfers_count: active_transfers,
                    needs_attention_count: needs_attention,
                    pinned_seasonal,
                    on_open_seasonal: move |slug| {
                        nav.push(Route::MixDetailPage { slug });
                    },
                    playlists: sidebar_playlists,
                    playlists_loading: !(studio.browse_loaded)() || !(studio.mixes_loaded)(),
                    navidrome_connected: studio.navidrome_info().is_some(),
                    on_select_playlist: move |pid: String| {
                        if let Some(slug) = pid.strip_prefix("mix:") {
                            nav.push(Route::MixDetailPage {
                                slug: slug.to_string(),
                            });
                            return;
                        }
                        let matching_mix_slug = studio
                            .contextual_mixes
                            .peek()
                            .iter()
                            .find(|m| m.navidrome_playlist_id.as_deref() == Some(pid.as_str()))
                            .map(|m| m.slug.clone());
                        if let Some(slug) = matching_mix_slug {
                            nav.push(Route::MixDetailPage { slug });
                        } else {
                            nav.push(Route::PlaylistDetailPage { id: pid });
                        }
                    },
                    on_create_playlist: move |_| {
                        studio.open_create_playlist("", Vec::new());
                    },
                    username: auth.username(),
                    on_whats_new: move |_| showing_all_whats_new.set(true),
                    on_logout: move |_| do_logout(),
                }

                // Center Stage Column
                div { class: "flex-1 min-w-0 flex flex-col overflow-hidden bg-beet-canvas",
                    StudioTopBar {
                        active: active_section,
                        offline_only,
                        on_toggle_offline: move |next| player.set_offline_only(next),
                        show_offline_toggle: false,
                        on_open_palette: move |_| studio.cmdk_open.set(true),
                        on_open_downloads: move |_| studio.toggle_downloads_drawer(),
                        on_downloads_toggle_mounted: move |data| {
                            studio.downloads_toggle_ref.set(Some(data));
                        },
                        unread_notifications: (studio.unread_notifications)(),
                        notifications_open: (studio.notifications_drawer_open)(),
                        on_toggle_notifications: Some(EventHandler::new(move |_| {
                            studio.toggle_notifications_drawer();
                        })),
                        on_notifications_toggle_mounted: Some(EventHandler::new(move |data| {
                            studio.notifications_toggle_ref.set(Some(data));
                        })),
                        on_open_settings: Some(EventHandler::new(move |_| {
                            navigate_to_section(nav, StudioNavSection::Settings);
                        })),
                        on_logout: move |_| do_logout(),
                        active_transfers_count: active_transfers,
                        needs_attention_count: needs_attention,
                        culture_badge,
                        culture_tooltip: Some(t.nav_open_taste_weather().to_string()),
                        on_open_culture: Some(EventHandler::new(move |_| {
                            nav.push(Route::DiscoverPage {
                                panel: Some("taste".to_string()),
                            });
                        })),
                        hide_search_bar: hide_topbar_search,
                    }

                    // Status & System Health Banners
                    div { class: "shrink-0 safe-x",
                        if (studio.outdated)() {
                            StatusBanner {
                                dot_class: "bg-beet-accent-solid",
                                label: t.library_banner_update_label(),
                                message: t.library_banner_update_msg().to_string(),
                                StatusAction {
                                    label: t.library_banner_reload(),
                                    onclick: |_| {
                                        #[cfg(feature = "web")]
                                        if let Some(window) = web_sys::window() {
                                            let _ = window.location().reload();
                                        }
                                    },
                                }
                            }
                        }
                        ImporterBanner {}
                        NavidromeBanner {}
                        if let Some(message) = logout_error() {
                            StatusBanner {
                                dot_class: "bg-beet-gold",
                                label: t.library_banner_signout_label(),
                                message,
                                StatusAction {
                                    label: t.modal_try_again(),
                                    onclick: move |_| do_logout(),
                                }
                            }
                        }
                    }

                    // Scrollable Main View Content
                    main { class: "flex-1 min-h-0 overflow-y-auto studio-scrollbar px-4 sm:px-6 lg:px-8 py-6",
                        div { class: "max-w-6xl mx-auto w-full pb-10 safe-x",
                            Outlet::<Route> {}
                        }
                    }
                }

                // Collapsible Right Contextual Drawer (Queue / Lyrics / Inspector)
                StudioRightDrawer {
                    active_tab: (studio.drawer_tab)(),
                    on_select_tab: move |tab| studio.drawer_tab.set(Some(tab)),
                    on_close: move |_| studio.drawer_tab.set(None),
                    inspected_track: (studio.inspected_track)(),
                    lyrics: (studio.lyrics)(),
                    lyrics_loading: (studio.lyrics_loading)(),
                    lyrics_fetched: (studio.lyrics_fetched)(),
                    lyrics_error: (studio.lyrics_error)(),
                    on_fetch_lyrics: move |_| {
                        if let Some(track) = player.current_track() {
                            studio.fetch_lyrics_for(auth, track);
                        }
                    },
                    guard_preview: (studio.inspector_guard_preview)(),
                    guard_loading: (studio.inspector_guard_loading)(),
                    on_refresh_guard: move |song_id| studio.fetch_guard_preview(auth, song_id),
                    on_open_guard_modal: move |track| studio.drop_track(auth, player, track),
                    on_keep: move |track| studio.keep_track(auth, player, track),
                    on_drop: move |track| studio.drop_track(auth, player, track),
                    on_rate: move |(track, rating)| studio.rate_track(auth, player, track, rating),
                    on_start_radio: move |track| studio.start_radio(auth, player, track),
                    on_artist_click: move |artist| studio.navigate_to_artist(nav, artist),
                    on_album_click: move |album| studio.navigate_to_album(nav, album),
                    on_save_queue_as_playlist: move |_| {
                        let st = player.snapshot();
                        let ids: Vec<String> = st
                            .effective_queue_indices()
                            .into_iter()
                            .filter_map(|i| st.queue.get(i).map(|t| t.id.clone()))
                            .filter(|id| !id.trim().is_empty())
                            .collect();
                        if ids.is_empty() {
                            studio.show_toast(t.playlists_no_playable_queue());
                        } else {
                            studio.open_create_playlist(t.playlists_queue_playlist_default(), ids);
                        }
                    },
                    on_share: move |track| studio.open_share_track(&track),
                    on_play_inspected: Some(EventHandler::new(move |track: ui::PlayerTrack| {
                        player.play_track(track);
                    })),
                    on_play_next_inspected: Some(EventHandler::new(move |track: ui::PlayerTrack| {
                        let title = track.title.clone();
                        player.enqueue_next(track);
                        studio.show_toast(t.library_playing_next_toast(&title));
                    })),
                    on_add_to_queue_inspected: Some(EventHandler::new(
                        move |track: ui::PlayerTrack| {
                            let title = track.title.clone();
                            player.enqueue_last(track);
                            studio.show_toast(t.library_added_queue_toast(&title));
                        },
                    )),
                    on_fix_metadata: Some(EventHandler::new(move |track: ui::PlayerTrack| {
                        if !track.id.is_empty() && !track.is_discovery {
                            studio.retag_modal_song_id.set(Some(track.id));
                        }
                    })),
                    on_toggle_endless: move |enabled| studio.toggle_endless(auth, player, enabled),
                    on_change_endless_feel: move |feel| studio.set_endless_feel(auth, player, feel),
                    on_refresh_endless: move |_| studio.refresh_endless(player),
                    sound_profile: (studio.inspector_sound_profile)(),
                    sound_profile_loading: (studio.inspector_sound_profile_loading)(),
                    sound_profile_error: (studio.inspector_sound_profile_error)(),
                    sound_profile_offline: offline_only,
                    cover_art_mode: ui::CoverArtMode::Web,
                    on_retry_sound_profile: Some(EventHandler::new(move |song_id: String| {
                        studio.fetch_sound_profile(auth, song_id);
                    })),
                    on_play_similar: Some(EventHandler::new(move |sim: shared::vibe::SimilarLibraryTrack| {
                        let pt = studio.player_track_from_similar(&sim);
                        player.play_track(pt);
                    })),
                    on_play_next_similar: Some(EventHandler::new(move |sim: shared::vibe::SimilarLibraryTrack| {
                        let pt = studio.player_track_from_similar(&sim);
                        let title = pt.title.clone();
                        player.enqueue_next(pt);
                        studio.show_toast(t.library_playing_next_toast(&title));
                    })),
                    on_drift_from_here: Some(EventHandler::new(move |(track, similar)| {
                        studio.drift_from_track(auth, player, track, similar);
                    })),
                    on_jump_to_style: Some(EventHandler::new(move |style: String| {
                        studio.vibe_editing_mix.set(None);
                        studio.vibe_initial_filter.set(Some(shared::vibe::VibeFilter {
                            styles: vec![style],
                            ..Default::default()
                        }));
                        nav.push(Route::DiscoverPage {
                            panel: Some("mood".to_string()),
                        });
                    })),
                }
            }

            // Persistent 84px Bottom Player Bar
            StudioPlayerBar {
                preview_can_count: studio.preview_can_count().filter(|_| {
                    studio.active_play.read().as_ref().is_some_and(|play| player.is_track_current(&play.song_id))
                }),
                active_drawer_tab: (studio.drawer_tab)(),
                on_toggle_drawer: move |tab| studio.toggle_drawer(tab),
                on_inspect_current: move |_| {
                    let showing_current_inspector = *studio.drawer_tab.peek()
                        == Some(DrawerTab::Inspector)
                        && studio.inspected_track.peek().is_none();
                    if showing_current_inspector {
                        studio.drawer_tab.set(None);
                    } else {
                        studio.inspected_track.set(None);
                        studio.notifications_drawer_open.set(false);
                        studio.downloads_drawer_open.set(false);
                        studio.drawer_tab.set(Some(DrawerTab::Inspector));
                        if let Some(cur) = player.current_track() {
                            if !cur.id.is_empty() && !cur.is_discovery {
                                studio.fetch_guard_preview(auth, cur.id);
                            }
                        }
                    }
                },
                on_artist_click: move |artist| studio.navigate_to_artist(nav, artist),
                on_album_click: move |album| studio.navigate_to_album(nav, album),
                route_key: Some(route.to_string()),
                connect_devices: (studio.connect_devices)(),
                connect_status: (studio.connect_status)(),
                local_device_id: (studio.local_device_id)(),
                controlled_device_id: (studio.controlled_device_id)(),
                acquiring_in_flight,
                on_keep: move |track| studio.keep_track(auth, player, track),
                on_drop: move |track| studio.drop_track(auth, player, track),
                on_star: move |(track, starred)| studio.star_track(auth, player, track, starred),
                on_rate: move |(track, rating)| studio.rate_track(auth, player, track, rating),
                on_start_radio: move |track| studio.start_radio(auth, player, track),
                on_share: move |track| studio.open_share_track(&track),
                on_claim_active_device: move |_| {
                    studio.claim_active_device();
                },
                on_control_device: move |target_id| {
                    studio.control_device(target_id);
                },
                on_transfer_to_device: move |target_id| {
                    studio.transfer_to_device(target_id);
                },
                on_rename_device: move |name| {
                    studio.rename_local_device(name);
                },
            }

            // Mobile Bottom Navigation (< lg)
            StudioMobileNav {
                active: active_section,
                on_navigate: move |section| navigate_to_section(nav, section),
                active_transfers_count: active_transfers,
                needs_attention_count: needs_attention,
            }

            // Floating 5-Second Undo Snackbar (Discovery Drops)
            {
                let has_active_drop = active_drop.is_some();
                let toast_position_cls = if has_active_drop {
                    "pointer-events-none fixed bottom-[calc(var(--beet-bottom-chrome-h)+var(--beet-snackbar-stack-h)+env(safe-area-inset-bottom,0px))] inset-x-0 z-50 flex justify-center px-4"
                } else {
                    "pointer-events-none fixed bottom-[calc(var(--beet-bottom-chrome-h)+env(safe-area-inset-bottom,0px))] inset-x-0 z-50 flex justify-center px-4"
                };
                rsx! {
                    if let Some(drop_item) = active_drop {
                        {
                            let drop_key = drop_item.key.clone();
                            rsx! {
                                div { class: "pointer-events-none fixed bottom-[calc(var(--beet-bottom-chrome-h)+env(safe-area-inset-bottom,0px))] left-1/2 -translate-x-1/2 z-50 px-4 w-full max-w-md",
                                    div { class: "pointer-events-auto",
                                        UndoSnackbar {
                                            message: drop_item.snackbar_message(),
                                            action_label: t.modal_undo().to_string(),
                                            duration_ms: 5000,
                                            key_id: Some(drop_key.clone()),
                                            on_undo: move |_| studio.undo_pending_drop(player),
                                            on_dismiss: move |_| studio.dismiss_and_commit_active_drop(auth, drop_key.clone()),
                                        }
                                    }
                                }
                            }
                        }
                    }

                    // Floating Subtle Toast Notice (bottom-center above player bar; offsets above UndoSnackbar when visible)
                    if let Some(msg) = current_toast {
                        div {
                            class: "{toast_position_cls}",
                            div {
                                role: "status",
                                aria_live: "polite",
                                class: "pointer-events-none inline-flex items-center gap-2.5 pl-4 pr-1.5 py-1.5 rounded-full bg-beet-surface-high border border-beet-border-default shadow-xl text-[13px] font-medium text-beet-text-primary max-w-md",
                                span { class: "truncate", "{msg}" }
                                button {
                                    r#type: "button",
                                    aria_label: t.modal_dismiss_notification(),
                                    class: "pointer-events-auto w-9 h-9 rounded-full inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface-highest transition-colors cursor-pointer shrink-0",
                                    onclick: move |_| studio.dismiss_toast(),
                                    IconX { size: 13 }
                                }
                            }
                        }
                    }
                }
            }

            // Track Delete Loading Modal (opens immediately while preview resolves)
            if let Some(loading_track) = current_guard_loading {
                Modal {
                    on_close: move |_| studio.guard_modal_loading.set(None),
                    header: rsx! {
                        div { class: "min-w-0",
                            h2 { class: "text-[16px] font-semibold text-beet-text-primary leading-tight",
                                "{t.guard_checking_file()}"
                            }
                            p { class: "text-[12px] text-beet-text-secondary truncate mt-0.5",
                                "{loading_track.title} · {loading_track.artist}"
                            }
                        }
                    },
                    footer: rsx! {
                        div { class: "flex justify-end",
                            button {
                                r#type: "button",
                                class: "h-9 px-4 rounded-[8px] text-[13px] font-medium text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high transition-colors cursor-pointer",
                                onclick: move |_| studio.guard_modal_loading.set(None),
                                "{t.modal_cancel()}"
                            }
                        }
                    },
                    div { class: "py-6 flex items-center justify-center gap-2.5 text-[13px] text-beet-text-secondary",
                        IconLoader { size: 16, class: "text-beet-leaf-text".to_string() }
                        span { "{t.guard_checking_file_body()}" }
                    }
                }
            }

            // Track Delete Confirmation Modal
            if let Some(modal_state) = current_guard_modal {
                MultiListenerGuardModal {
                    preview: modal_state.preview,
                    track_title: modal_state.track.title,
                    track_artist: Some(modal_state.track.artist),
                    busy: modal_state.busy,
                    on_confirm: move |_| studio.confirm_guard_modal(auth, player),
                    on_cancel: move |_| studio.guard_modal.set(None),
                }
            }

            // Album Delete Loading Modal
            if let Some(loading_album) = current_album_guard_loading {
                Modal {
                    on_close: move |_| studio.album_guard_modal_loading.set(None),
                    header: rsx! {
                        div { class: "min-w-0",
                            h2 { class: "text-[16px] font-semibold text-beet-text-primary leading-tight",
                                "{t.guard_checking_album()}"
                            }
                            p { class: "text-[12px] text-beet-text-secondary truncate mt-0.5",
                                "{loading_album.album_name} · {loading_album.artist}"
                            }
                        }
                    },
                    footer: rsx! {
                        div { class: "flex justify-end",
                            button {
                                r#type: "button",
                                class: "h-9 px-4 rounded-[8px] text-[13px] font-medium text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high transition-colors cursor-pointer",
                                onclick: move |_| studio.album_guard_modal_loading.set(None),
                                "{t.modal_cancel()}"
                            }
                        }
                    },
                    div { class: "py-6 flex items-center justify-center gap-2.5 text-[13px] text-beet-text-secondary",
                        IconLoader { size: 16, class: "text-beet-leaf-text".to_string() }
                        span { "{t.guard_checking_album_body()}" }
                    }
                }
            }

            // Album Multi-Listener Delete Guard Modal
            if let Some(album_modal_state) = current_album_guard_modal {
                AlbumDeleteGuardModal {
                    preview: album_modal_state.preview,
                    busy: album_modal_state.busy,
                    on_confirm: move |_| studio.confirm_album_guard_modal(auth, player),
                    on_cancel: move |_| studio.album_guard_modal.set(None),
                }
            }

            // Global Playlist Management Modals (Create, Edit, Add Tracks)
            if let Some(pl_modal) = current_playlist_modal {
                match pl_modal {
                    PlaylistModalState::Create {
                        initial_name,
                        initial_song_ids,
                    } => rsx! {
                        CreateEditPlaylistModal {
                            initial_name,
                            initial_song_ids,
                            on_saved: move |saved: api::PlaylistMutationResult| {
                                studio.playlist_modal.set(None);
                                studio.refresh_playlists();
                                studio.show_toast(t.library_created_playlist_toast(&saved.name));
                                nav.push(Route::PlaylistDetailPage { id: saved.id });
                            },
                            on_close: move |_| studio.playlist_modal.set(None),
                        }
                    },
                    PlaylistModalState::Edit {
                        playlist_id,
                        initial_name,
                        initial_comment,
                        initial_public,
                    } => rsx! {
                        CreateEditPlaylistModal {
                            editing_playlist_id: Some(playlist_id),
                            initial_name,
                            initial_comment,
                            initial_public,
                            on_saved: move |saved: api::PlaylistMutationResult| {
                                studio.playlist_modal.set(None);
                                studio.refresh_playlists();
                                studio.show_toast(t.library_updated_playlist_toast(&saved.name));
                            },
                            on_close: move |_| studio.playlist_modal.set(None),
                        }
                    },
                    PlaylistModalState::AddTracks {
                        item_label,
                        song_ids,
                    } => rsx! {
                        AddToPlaylistModal {
                            item_label,
                            song_ids,
                            playlists: studio.static_playlist_targets(),
                            on_added: move |saved: api::PlaylistMutationResult| {
                                studio.playlist_modal.set(None);
                                studio.refresh_playlists();
                                studio.show_toast(t.library_added_to_playlist_toast(&saved.name));
                            },
                            on_close: move |_| studio.playlist_modal.set(None),
                        }
                    },
                }
            }

            // Track / Album Hardlink Share Modal
            if let Some(share_target) = current_share_modal {
                {
                    let share_key = match &share_target {
                        ui::ShareModalTarget::Track { song_id, .. } => format!("track-{song_id}"),
                        ui::ShareModalTarget::Album { album_id, .. } => format!("album-{album_id}"),
                    };
                    rsx! {
                        ShareModal {
                            key: "{share_key}",
                            target: share_target,
                            on_close: move |_| studio.share_modal.set(None),
                        }
                    }
                }
            }

            // Non-Hijacking Shared Batch Preview Modal
            if let Some(shared_req) = current_shared_batch_modal {
                {
                    let batch_key = format!(
                        "{}-{}-{}",
                        shared_req.batch_id,
                        shared_req.notification_id.as_deref().unwrap_or(""),
                        shared_req.recipient_user_id.as_deref().unwrap_or("")
                    );
                    rsx! {
                        SharedBatchModal {
                            key: "{batch_key}",
                            request: shared_req,
                            on_close: move |_| studio.shared_batch_modal.set(None),
                        }
                    }
                }
            }

            // Manual Source Choice Modal (from Acquire & Play NeedsManualChoice)
            if let Some(choice_state) = current_manual_modal {
                ManualSourceChoiceModal {
                    state: choice_state,
                    on_close: move |_| studio.manual_choice_modal.set(None),
                }
            }

            // Ctrl+K Command Palette
            CommandPalette {
                is_open: palette_open,
                commands: palette_commands,
                on_select: move |cmd_id: String| {
                    if cmd_id == "auth.logout" {
                        do_logout();
                    } else {
                        execute_palette_command(&cmd_id, &route, nav, auth, player, studio);
                    }
                },
                on_search_query: move |q| {
                    nav.push(Route::SearchPage {
                        query: SearchRouteQuery::with_query(q),
                    });
                },
                on_close: move |_| studio.cmdk_open.set(false),
            }

            // Keyboard Shortcuts Modal (`?`)
            ShortcutsModal {
                is_open: (studio.shortcuts_modal_open)(),
                on_close: move |_| studio.shortcuts_modal_open.set(false),
            }

            // Track Metadata Fix / Retag & Rematch Modal (from Track Inspector or Library Care)
            if let Some(song_id) = current_retag_song_id {
                TrackRetagModal {
                    key: "retag-{song_id}",
                    song_id,
                    on_close: move |_| studio.retag_modal_song_id.set(None),
                    on_saved: Some(EventHandler::new(move |_| {
                        let next_rev = studio.library_rev.peek().wrapping_add(1);
                        studio.library_rev.set(next_rev);
                        studio.show_toast(t.care_retag_updated_short());
                    })),
                }
            }

            // Top-Right Actionable Live Notification Toast (never collides with bottom UndoSnackbar)
            LiveNotificationToast {}

            // Notifications Inbox Slide-Over Drawer (mounted at shell root, mutually exclusive with Transfers)
            NotificationsDrawer {}

            // Unified Active Transfers & Instant Play Drawer
            Downloads {
                is_open: studio.downloads_drawer_open,
                downloads: studio.downloads,
                return_focus_to: studio.downloads_toggle_ref,
                acquire_items: acquire_transfer_rows,
                on_pick_acquire_source: Some(EventHandler::new(move |key: String| {
                    studio.open_acquire_picker(&key);
                })),
                on_retry_acquire: Some(EventHandler::new(move |key: String| {
                    studio.retry_acquire(auth, player, &key);
                })),
                on_dismiss_acquire: Some(EventHandler::new(move |key: String| {
                    studio.dismiss_acquire_state(&key);
                })),
                on_open_activity: Some(EventHandler::new(move |_| {
                    nav.push(Route::ActivityPage {
                        tab: Some("transfers".to_string()),
                    });
                })),
                loaded: (studio.downloads_loaded)(),
            }

            // Release Notes Modal (manual "What's new" or when a new version ships)
            if showing_all_whats_new() {
                WhatsNew {
                    sections: changelog().sections.clone(),
                    on_close: move |_| showing_all_whats_new.set(false),
                }
            } else if !unseen_notes.is_empty() {
                WhatsNew {
                    sections: unseen_notes,
                    on_close: move |_| {
                        auto_closed.set(true);
                        spawn(async move {
                            let _ = auth.call(api::mark_changelog_seen(running_version())).await;
                        });
                    },
                }
            }
        }
    }
}

fn route_page_title_localized(route: &Route, t: Translator) -> &'static str {
    match route {
        Route::HomePage {} => t.library_page_title_home(),
        Route::DiscoverPage { .. } => t.library_page_title_discover(),
        Route::SearchPage { .. } => t.library_page_title_search(),
        Route::LibraryPage { .. } | Route::DashboardPage {} => t.library_page_title_library(),
        Route::MixDetailPage { .. } => t.library_page_title_mix(),
        Route::PlaylistDetailPage { .. } => t.library_page_title_playlist(),
        Route::AlbumDetailPage { .. } => t.library_page_title_album(),
        Route::ArtistDetailPage { .. } => t.library_page_title_artist(),
        Route::ActivityPage { .. } => t.library_page_title_activity(),
        Route::SettingsPage { .. } | Route::SsoLinkResultPage { .. } => {
            t.library_page_title_settings()
        }
        Route::SharedBatchPage { .. } => t.library_page_title_shared(),
        Route::NotFoundPage { .. } => t.not_found_page_title(),
        _ => "Soulbeet",
    }
}

#[cfg(test)]
fn route_page_title(route: &Route) -> &'static str {
    route_page_title_localized(route, active_translator())
}

fn route_to_section(route: &Route) -> StudioNavSection {
    match route {
        Route::HomePage {} => StudioNavSection::Home,
        Route::DiscoverPage { .. } | Route::MixDetailPage { .. } => StudioNavSection::Discover,
        Route::SearchPage { .. } => StudioNavSection::Search,
        Route::LibraryPage { .. }
        | Route::DashboardPage {}
        | Route::PlaylistDetailPage { .. }
        | Route::AlbumDetailPage { .. }
        | Route::ArtistDetailPage { .. } => StudioNavSection::Library,
        Route::ActivityPage { .. } => StudioNavSection::Activity,
        Route::SettingsPage { .. } | Route::SsoLinkResultPage { .. } => StudioNavSection::Settings,
        _ => StudioNavSection::Home,
    }
}

fn navigate_to_section(nav: Navigator, section: StudioNavSection) {
    match section {
        StudioNavSection::Home => {
            nav.push(Route::HomePage {});
        }
        StudioNavSection::Discover => {
            nav.push(Route::DiscoverPage { panel: None });
        }
        StudioNavSection::Search => {
            nav.push(Route::SearchPage {
                query: SearchRouteQuery::default(),
            });
        }
        StudioNavSection::Library => {
            nav.push(Route::LibraryPage { tab: None });
        }
        StudioNavSection::Activity => {
            nav.push(Route::ActivityPage { tab: None });
        }
        StudioNavSection::Settings => {
            nav.push(Route::SettingsPage {
                query: Default::default(),
            });
        }
    }
}

fn settings_palette_commands(
    t: Translator,
    is_admin: bool,
    account_edits: bool,
) -> Vec<PaletteCommand> {
    let mut commands = PaletteCommand::advanced_settings(t, account_edits);
    if account_edits {
        let advanced = Some(t.settings_tab_advanced());
        commands.push(PaletteCommand::setting(
            "settings.mixes",
            t.settings_advanced_mixes(),
            Some(t.settings_tab_discovery()),
            &[
                "discovery mixes playlist name length expiry",
                t.settings_discovery_playlist_name_label(),
                t.settings_discovery_track_count_label(),
                t.settings_discovery_expires_after_label(),
            ],
        ));
        commands.push(PaletteCommand::setting(
            "settings.ratings",
            t.settings_advanced_ratings(),
            advanced,
            &[
                "ratings threshold stars",
                t.settings_sharing_promote_threshold_title(),
            ],
        ));
    } else {
        commands.retain(|cmd| cmd.id != "settings.queue");
    }
    let mut playback = vec![t.settings_volume_consistent()];
    if account_edits {
        playback.extend([
            t.settings_endless_continuation_label(),
            t.settings_endless_feel_label(),
        ]);
    }
    commands.push(PaletteCommand::setting(
        "settings.playback",
        t.palette_cat_playback(),
        Some(t.settings_tab_general()),
        &playback,
    ));
    if !is_admin {
        commands.push(PaletteCommand::setting(
            "settings.status",
            t.care_readiness_title(),
            Some(t.settings_tab_account()),
            &[
                "service status readiness health system",
                t.settings_sonic_title(),
            ],
        ));
    }

    for &tab in SettingsTab::visible(is_admin) {
        let keywords: &[&str] = match tab {
            SettingsTab::Library | SettingsTab::Discovery if !account_edits => continue,
            SettingsTab::General => &[
                t.settings_language_section(),
                t.settings_appearance_section(),
                t.settings_appearance_oled_label(),
                t.settings_notifications_section(),
                t.settings_notifications_shared_title(),
                "oled theme",
            ],
            SettingsTab::Library => &[
                t.settings_library_title(),
                t.settings_quality_title(),
                t.settings_quality_flac_title(),
                t.settings_sharing_accept_title(),
                t.settings_sharing_ext_ratings_title(),
                t.settings_sharing_auto_delete_title(),
                "import flac upgrades auto-delete",
            ],
            SettingsTab::Discovery => &[
                t.settings_discovery_seasonal_title(),
                t.settings_discovery_skip_live_title(),
                t.settings_discovery_sources_title(),
                t.settings_discovery_lb_publish_title(),
                "listenbrainz deezer",
            ],
            SettingsTab::Account => &[
                t.settings_link_device_title(),
                t.settings_connected_apps(),
                t.settings_password_section(),
                t.settings_navidrome_creds_section(),
                "pair qr sso navidrome",
            ],
            SettingsTab::Advanced => &[t.settings_advanced_changed()],
            SettingsTab::Users => &[t.settings_folder_admin_title()],
            SettingsTab::Connections => &["backend slskd direct connect"],
            SettingsTab::System => &[
                "service status readiness health",
                t.care_readiness_title(),
                t.settings_sonic_title(),
                t.settings_storage_title(),
            ],
        };
        commands.push(PaletteCommand::setting(
            &format!("settings.{}", tab.id()),
            tab.label(t),
            None,
            keywords,
        ));
    }
    commands
}

fn settings_palette_route(target: &str, is_admin: bool) -> Option<(Route, Option<SettingsFocus>)> {
    for &tab in SettingsTab::visible(is_admin) {
        if target == tab.id() {
            return Some((Route::settings(tab.id(), None), None));
        }
        if let Some(key) = SettingsFocus::parse(tab, target) {
            return Some((Route::settings(tab.id(), Some(target)), Some(key)));
        }
    }
    None
}

fn build_palette_commands(
    studio: &crate::web_player::WebStudioContext,
    player: &ui::PlayerContext,
    t: Translator,
    is_admin: bool,
    account_edits: bool,
) -> Vec<PaletteCommand> {
    let mut cmds = vec![
        PaletteCommand {
            id: "nav.home".into(),
            label: t.palette_go_home().into(),
            subtitle: Some(t.palette_go_home_sub().into()),
            category: PaletteCategory::Navigation,
            shortcut: None,
            keywords: vec!["dashboard".into(), "start".into(), "home".into()],
        },
        PaletteCommand {
            id: "nav.discover".into(),
            label: t.palette_go_discover().into(),
            subtitle: Some(t.palette_go_discover_sub().into()),
            category: PaletteCategory::Navigation,
            shortcut: None,
            keywords: vec![
                "discover".into(),
                "triage".into(),
                "radar".into(),
                "seasonal".into(),
            ],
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
                "sound".into(),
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
            subtitle: Some(t.palette_go_search_sub().into()),
            category: PaletteCategory::Navigation,
            shortcut: Some("/".into()),
            keywords: vec![
                "search".into(),
                "find".into(),
                "acquire".into(),
                "catalog".into(),
            ],
        },
        PaletteCommand {
            id: "nav.library".into(),
            label: t.palette_go_library().into(),
            subtitle: Some(t.palette_go_library_sub().into()),
            category: PaletteCategory::Navigation,
            shortcut: None,
            keywords: vec![
                "library".into(),
                "playlists".into(),
                "albums".into(),
                "starred".into(),
            ],
        },
        PaletteCommand {
            id: "nav.library_care".into(),
            label: t.palette_go_care().into(),
            subtitle: Some(t.palette_go_care_sub().into()),
            category: PaletteCategory::Navigation,
            shortcut: None,
            keywords: vec![
                "care".into(),
                "duplicates".into(),
                "artwork".into(),
                "lyrics".into(),
                "retag".into(),
            ],
        },
        PaletteCommand {
            id: "nav.activity".into(),
            label: t.palette_go_activity().into(),
            subtitle: Some(t.palette_go_activity_sub().into()),
            category: PaletteCategory::Navigation,
            shortcut: None,
            keywords: vec![
                "activity".into(),
                "downloads".into(),
                "flac".into(),
                "upgrades".into(),
            ],
        },
        PaletteCommand {
            id: "nav.settings".into(),
            label: t.palette_go_settings().into(),
            subtitle: Some(t.palette_go_settings_sub().into()),
            category: PaletteCategory::Navigation,
            shortcut: None,
            keywords: vec!["settings".into(), "config".into()],
        },
        PaletteCommand {
            id: "ui.shortcuts".into(),
            label: t.palette_show_shortcuts().into(),
            subtitle: Some(t.palette_show_shortcuts_sub().into()),
            category: PaletteCategory::Navigation,
            shortcut: Some("?".into()),
            keywords: vec![
                "shortcuts".into(),
                "keys".into(),
                "help".into(),
                "hotkeys".into(),
            ],
        },
        PaletteCommand {
            id: "auth.logout".into(),
            label: t.palette_sign_out().into(),
            subtitle: Some(t.palette_sign_out_sub().into()),
            category: PaletteCategory::Navigation,
            shortcut: None,
            keywords: vec!["logout".into(), "account".into(), "exit".into()],
        },
        PaletteCommand {
            id: "play.toggle".into(),
            label: t.palette_play_pause().into(),
            subtitle: None,
            category: PaletteCategory::Playback,
            shortcut: Some("Space".into()),
            keywords: vec![
                "play".into(),
                "pause".into(),
                "resume".into(),
                "stop".into(),
            ],
        },
        PaletteCommand {
            id: "play.next".into(),
            label: t.palette_next_track().into(),
            subtitle: None,
            category: PaletteCategory::Playback,
            shortcut: Some("Shift+→".into()),
            keywords: vec!["next".into(), "skip".into()],
        },
        PaletteCommand {
            id: "play.prev".into(),
            label: t.palette_prev_track().into(),
            subtitle: None,
            category: PaletteCategory::Playback,
            shortcut: Some("Shift+←".into()),
            keywords: vec!["previous".into(), "back".into()],
        },
        PaletteCommand {
            id: "play.mute".into(),
            label: t.palette_toggle_mute().into(),
            subtitle: None,
            category: PaletteCategory::Playback,
            shortcut: Some("M".into()),
            keywords: vec!["mute".into(), "volume".into(), "silence".into()],
        },
        PaletteCommand {
            id: "drawer.lyrics".into(),
            label: t.palette_toggle_lyrics().into(),
            subtitle: None,
            category: PaletteCategory::Playback,
            shortcut: Some("L".into()),
            keywords: vec!["lyrics".into(), "karaoke".into(), "words".into()],
        },
        PaletteCommand {
            id: "drawer.queue".into(),
            label: t.palette_toggle_queue().into(),
            subtitle: None,
            category: PaletteCategory::Playback,
            shortcut: Some("Q".into()),
            keywords: vec!["queue".into(), "playlist".into()],
        },
        PaletteCommand {
            id: "drawer.inspector".into(),
            label: t.palette_toggle_inspector().into(),
            subtitle: Some(t.palette_toggle_inspector_sub().into()),
            category: PaletteCategory::Playback,
            shortcut: Some("I".into()),
            keywords: vec![
                "inspector".into(),
                "info".into(),
                "guard".into(),
                "codec".into(),
            ],
        },
    ];

    cmds.extend(settings_palette_commands(t, is_admin, account_edits));

    // Dynamic Soulbeet Connect multi-device commands
    {
        let devices = studio.connect_devices.read();
        let local_id = studio.local_device_id.read();
        let controlled_id = studio.controlled_device_id.read();
        let remote_active =
            is_remote_connect_device_active(&devices, &local_id) || controlled_id.is_some();

        if remote_active {
            cmds.push(PaletteCommand {
                id: "connect.claim".into(),
                label: t.palette_connect_play_here().into(),
                subtitle: Some(t.palette_connect_play_here_web_sub().into()),
                category: PaletteCategory::Playback,
                shortcut: None,
                keywords: vec![
                    "connect".into(),
                    "claim".into(),
                    "here".into(),
                    "local".into(),
                    "device".into(),
                ],
            });
        }
        if controlled_id.is_some() {
            cmds.push(PaletteCommand {
                id: "connect.local".into(),
                label: t.palette_connect_return_local().into(),
                subtitle: Some(t.palette_connect_return_local_web_sub().into()),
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
        for dev in devices.iter().filter(|d| d.device_id != *local_id) {
            let track_sub = dev
                .snapshot
                .as_ref()
                .and_then(|s| s.title.as_deref().map(str::trim).filter(|t| !t.is_empty()))
                .map(|title| {
                    let artist = dev
                        .snapshot
                        .as_ref()
                        .and_then(|s| s.artist.as_deref().map(str::trim).filter(|a| !a.is_empty()));
                    match artist {
                        Some(a) => format!("{title} · {a}"),
                        None => title.to_string(),
                    }
                });
            let name_kw = dev.name.to_ascii_lowercase();
            cmds.push(PaletteCommand {
                id: format!("connect.control.{}", dev.device_id),
                label: t.palette_connect_control_device(&dev.name),
                subtitle: track_sub.or_else(|| Some(t.palette_connect_control_sub().into())),
                category: PaletteCategory::Playback,
                shortcut: None,
                keywords: vec![
                    "connect".into(),
                    "control".into(),
                    "remote".into(),
                    "device".into(),
                    name_kw.clone(),
                ],
            });
            cmds.push(PaletteCommand {
                id: format!("connect.transfer.{}", dev.device_id),
                label: t.palette_connect_transfer_device(&dev.name),
                subtitle: Some(t.palette_connect_transfer_sub().into()),
                category: PaletteCategory::Playback,
                shortcut: None,
                keywords: vec![
                    "connect".into(),
                    "transfer".into(),
                    "send".into(),
                    "handoff".into(),
                    "device".into(),
                    name_kw,
                ],
            });
        }
    }

    if let Some(cur) = player.current_track() {
        if cur.is_discovery {
            cmds.push(PaletteCommand {
                id: "curate.keep".into(),
                label: t.palette_keep_track(&cur.title),
                subtitle: Some(cur.artist.clone()),
                category: PaletteCategory::Curation,
                shortcut: Some("P".into()),
                keywords: vec![
                    "keep".into(),
                    "promote".into(),
                    "save".into(),
                    "discovery".into(),
                ],
            });
        }
        cmds.push(PaletteCommand {
            id: "curate.star".into(),
            label: if cur.starred {
                t.palette_unstar_track(&cur.title)
            } else {
                t.palette_star_track(&cur.title)
            },
            subtitle: Some(cur.artist.clone()),
            category: PaletteCategory::Curation,
            shortcut: Some("S".into()),
            keywords: vec!["star".into(), "favorite".into(), "love".into()],
        });
        cmds.push(PaletteCommand {
            id: "curate.drop".into(),
            label: if cur.is_discovery {
                t.palette_drop_track(&cur.title)
            } else {
                t.palette_remove_track_guard(&cur.title)
            },
            subtitle: Some(cur.artist.clone()),
            category: PaletteCategory::Curation,
            shortcut: Some("X".into()),
            keywords: vec![
                "drop".into(),
                "delete".into(),
                "remove".into(),
                "skip".into(),
            ],
        });
        cmds.push(PaletteCommand {
            id: "curate.radio".into(),
            label: t.palette_start_radio_track(&cur.title),
            subtitle: Some(cur.artist),
            category: PaletteCategory::Mixes,
            shortcut: Some("R".into()),
            keywords: vec!["radio".into(), "seed".into(), "similar".into()],
        });
    }

    cmds.push(PaletteCommand {
        id: "playlist.new".into(),
        label: t.palette_create_playlist().into(),
        subtitle: Some(t.palette_create_playlist_sub().into()),
        category: PaletteCategory::Navigation,
        shortcut: None,
        keywords: vec!["playlist".into(), "create".into(), "new".into()],
    });

    for pl in studio
        .playlists
        .read()
        .iter()
        .filter(|pl| !pl.category.is_soulbeet_mix())
    {
        cmds.push(PaletteCommand {
            id: format!("pl.{}", pl.id),
            label: pl.name.clone(),
            subtitle: Some(t.palette_playlist_sub(pl.song_count as u64)),
            category: PaletteCategory::Navigation,
            shortcut: None,
            keywords: vec!["playlist".into(), pl.name.to_ascii_lowercase()],
        });
    }

    for mix in studio
        .contextual_mixes
        .read()
        .iter()
        .filter(|m| !(m.kind == ContextualMixKind::Seasonal && m.track_count == 0))
    {
        cmds.push(PaletteCommand {
            id: format!("mix.{}", mix.slug),
            label: t.palette_open_mix(format_mix_title(mix)),
            subtitle: Some(t.player_track_count(mix.track_count as u64)),
            category: PaletteCategory::Mixes,
            shortcut: None,
            keywords: vec![mix.slug.clone(), "mix".into(), "seasonal".into()],
        });
    }

    cmds
}

fn execute_palette_command(
    cmd_id: &str,
    current: &Route,
    nav: Navigator,
    auth: ui::Auth,
    player: ui::PlayerContext,
    mut studio: crate::web_player::WebStudioContext,
) {
    match cmd_id {
        "nav.home" => navigate_to_section(nav, StudioNavSection::Home),
        "nav.discover" => navigate_to_section(nav, StudioNavSection::Discover),
        "discover.mood" => {
            nav.push(Route::DiscoverPage {
                panel: Some("mood".to_string()),
            });
        }
        "discover.living_mixes" => {
            nav.push(Route::DiscoverPage {
                panel: Some("mixes".to_string()),
            });
        }
        "discover.your_sound" => {
            nav.push(Route::DiscoverPage {
                panel: Some("sound".to_string()),
            });
        }
        "nav.search" => navigate_to_section(nav, StudioNavSection::Search),
        "nav.library" => navigate_to_section(nav, StudioNavSection::Library),
        "nav.library_care" => {
            nav.push(Route::LibraryPage {
                tab: Some("care".to_string()),
            });
        }
        "nav.activity" => navigate_to_section(nav, StudioNavSection::Activity),
        "nav.settings" => navigate_to_section(nav, StudioNavSection::Settings),
        "ui.shortcuts" => studio.shortcuts_modal_open.set(true),
        "playlist.new" => studio.open_create_playlist("", Vec::new()),
        "play.toggle" => player.toggle_play_pause(),
        "play.next" => player.next(),
        "play.prev" => player.previous(),
        "play.mute" => player.toggle_mute(),
        "drawer.lyrics" => studio.toggle_drawer(DrawerTab::Lyrics),
        "drawer.queue" => studio.toggle_drawer(DrawerTab::Queue),
        "drawer.inspector" => studio.toggle_drawer(DrawerTab::Inspector),
        "curate.keep" => {
            if let Some(track) = player.current_track() {
                studio.keep_track(auth, player, track);
            }
        }
        "curate.star" => {
            if let Some(track) = player.current_track() {
                let next = !track.starred;
                studio.star_track(auth, player, track, next);
            }
        }
        "curate.drop" => {
            if let Some(track) = player.current_track() {
                studio.drop_track(auth, player, track);
            }
        }
        "curate.radio" => {
            if let Some(track) = player.current_track() {
                studio.start_radio(auth, player, track);
            }
        }
        "connect.claim" => studio.claim_active_device(),
        "connect.local" => studio.control_device(None),
        other => {
            if let Some(target) = other.strip_prefix("settings.") {
                if let Some((route, focus)) = settings_palette_route(target, auth.is_admin()) {
                    if &route != current {
                        nav.push(route);
                    } else if let Some(key) = focus {
                        focus_settings_group(key);
                    }
                }
            } else if let Some(dev_id) = other.strip_prefix("connect.control.") {
                studio.control_device(Some(dev_id.to_string()));
            } else if let Some(dev_id) = other.strip_prefix("connect.transfer.") {
                studio.transfer_to_device(dev_id.to_string());
            } else if let Some(slug) = other.strip_prefix("mix.") {
                nav.push(Route::MixDetailPage {
                    slug: slug.to_string(),
                });
            } else if let Some(pid) = other.strip_prefix("pl.") {
                nav.push(Route::PlaylistDetailPage {
                    id: pid.to_string(),
                });
            }
        }
    }
}

/// Modal picker opened when `AcquireAndPlayStage::NeedsManualChoice` is clicked on a track row.
#[component]
fn ManualSourceChoiceModal(
    state: ManualChoiceModalState,
    on_close: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    let auth = use_auth();
    let mut studio = use_studio();
    let mut queueing = use_signal(|| false);
    let mut err_msg = use_signal(|| None::<String>);

    let acquire_state_key = crate::web_player::acquire_key(
        state.recording_mbid.as_deref(),
        state.catalog_id.as_deref(),
        &state.artist,
        &state.title,
    );
    let queue_item = use_callback(move |(item, search_id): (DownloadableItem, String)| {
        queueing.set(true);
        err_msg.set(None);
        let acq_key = acquire_state_key.clone();
        spawn(async move {
            let req = api::DownloadRequest {
                items: vec![item.clone()],
                search_id,
            };
            match auth.call(api::download(req)).await {
                Ok(_) => {
                    studio.acquire_states.write().remove(&acq_key);
                    studio.show_toast(t.search_queued_item_download(&item.title));
                    studio.manual_choice_modal.set(None);
                    studio.open_downloads_drawer();
                }
                Err(e) => {
                    err_msg.set(Some(friendly_error(&e)));
                    queueing.set(false);
                }
            }
        });
    });

    rsx! {
        Modal {
            on_close: move |_| on_close.call(()),
            header: rsx! {
                div {
                    h2 { class: "text-[17px] font-semibold text-beet-text-primary",
                        "{t.library_acquire_choose_title(&state.title)}"
                    }
                    p { class: "text-[12px] text-beet-text-secondary mt-0.5",
                        "{t.library_acquire_choose_sub(&state.artist)}"
                    }
                }
            },
            div { class: "space-y-3",
                if let Some(err) = err_msg() {
                    p { class: "text-[13px] text-beet-crimson-text bg-beet-crimson-surface border border-beet-crimson-text/30 rounded-[8px] px-3 py-2",
                        "{err}"
                    }
                }
                if state.groups.is_empty() {
                    p { class: "text-[13px] text-beet-text-secondary py-4 text-center",
                        "{t.library_acquire_no_copies()}"
                    }
                } else {
                    for group in state.groups.iter() {
                        div {
                            key: "{group.group_id}-{group.source}",
                            class: "rounded-[10px] bg-beet-surface-low border border-beet-border-subtle p-3 space-y-2",
                            div { class: "flex items-center justify-between gap-2",
                                div { class: "min-w-0",
                                    p { class: "text-[13px] font-semibold text-beet-text-primary truncate",
                                        "{group.title}"
                                    }
                                    p { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary",
                                        "{group.source} · {group.quality}"
                                    }
                                }
                            }
                            div { class: "space-y-1",
                                for item in group.items.iter().take(5) {
                                    {
                                        let item_c = item.clone();
                                        let sid = state.search_id.clone();
                                        let match_label = if item.match_score >= 0.92 {
                                            Some(t.care_retag_exact_match())
                                        } else if item.match_score >= 0.80 {
                                            Some(t.care_retag_close_match())
                                        } else {
                                            None
                                        };
                                        rsx! {
                                            div {
                                                key: "{item.id}",
                                                class: "flex items-center justify-between gap-2 px-2.5 py-1.5 rounded-[8px] bg-beet-surface hover:bg-beet-surface-high transition-colors",
                                                div { class: "min-w-0",
                                                    p { class: "text-[12px] text-beet-text-primary truncate",
                                                        "{item.title}"
                                                    }
                                                    p { class: "tabular-nums-mono text-[10px] text-beet-text-tertiary",
                                                        if let Some(lbl) = match_label {
                                                            "{item.quality} · {lbl}"
                                                        } else {
                                                            "{item.quality}"
                                                        }
                                                    }
                                                }
                                                button {
                                                    r#type: "button",
                                                    disabled: queueing(),
                                                    class: "inline-flex items-center justify-center gap-1 min-h-[36px] h-9 px-3 rounded-[8px] bg-beet-leaf-solid text-beet-leaf-ink text-[12px] font-semibold hover:brightness-105 disabled:opacity-50 cursor-pointer shrink-0",
                                                    onclick: move |_| queue_item.call((item_c.clone(), sid.clone())),
                                                    if queueing() {
                                                        IconLoader { size: 12 }
                                                    } else {
                                                        IconDownload { size: 13 }
                                                    }
                                                    span { "{t.search_download_aria()}" }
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

/// Preserved from legacy `web/src/main.rs`: shown while beets cannot import.
#[component]
fn ImporterBanner() -> Element {
    let t = use_i18n();
    let health = ui::use_system_health();

    let importer = health.importer();
    let Some(issue) = importer.blocking_issue() else {
        return rsx! {};
    };

    rsx! {
        StatusBanner {
            dot_class: ui::importer_chip(importer.level).0,
            label: t.library_banner_importer_label(),
            message: issue.title.clone(),
            Link {
                class: ui::STATUS_ACTION_CLASS,
                to: Route::settings("system", None),
                "{t.library_banner_fix_system()}"
            }
        }
    }
}

fn navidrome_banner_localized(
    status: NavidromeStatus,
    t: Translator,
) -> Option<(&'static str, &'static str, bool)> {
    match status {
        NavidromeStatus::InvalidCredentials => Some((
            "bg-beet-gold",
            t.library_banner_nav_password(),
            true,
        )),
        NavidromeStatus::NotLinked => Some((
            "bg-beet-accent-solid",
            t.library_banner_nav_not_connected(),
            true,
        )),
        NavidromeStatus::Offline => Some((
            "bg-beet-text-tertiary",
            t.library_banner_nav_unreachable(),
            false,
        )),
        NavidromeStatus::Connected | NavidromeStatus::Unknown => None,
    }
}

/// Preserved Navidrome status banner helper (also tested in `web/src/main.rs`).
#[allow(dead_code)]
pub(crate) fn navidrome_banner(status: NavidromeStatus) -> Option<(&'static str, &'static str, bool)> {
    navidrome_banner_localized(status, active_translator())
}

#[component]
fn NavidromeBanner() -> Element {
    let t = use_i18n();
    let auth = use_auth();
    let mut settings = ui::use_settings();
    let health = ui::use_system_health();
    let status = auth.navidrome_status();

    if !settings.is_loaded() || !health.is_loaded() {
        return rsx! {};
    }

    let dismissed = settings
        .get()
        .map(|s| s.navidrome_banner_dismissed)
        .unwrap_or(false);

    let back_online = health.navidrome_online();
    if dismissed || back_online {
        return rsx! {};
    }

    let Some((dot_color, message, connect)) = navidrome_banner_localized(status, t) else {
        return rsx! {};
    };

    let dismiss = move |_| {
        spawn(async move {
            let _ = settings
                .update(api::UpdateUserSettings {
                    navidrome_banner_dismissed: Some(true),
                    ..Default::default()
                })
                .await;
        });
    };

    rsx! {
        StatusBanner {
            dot_class: dot_color,
            label: "NAVIDROME",
            message: message.to_string(),
            if connect {
                Link {
                    class: ui::STATUS_ACTION_CLASS,
                    to: Route::settings("account", None),
                    "{t.library_banner_connect()}"
                }
            }
            button {
                r#type: "button",
                aria_label: t.library_banner_dismiss_nav(),
                class: "shrink-0 w-9 h-9 inline-flex items-center justify-center rounded-[8px] text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface-high transition-colors cursor-pointer",
                onclick: dismiss,
                ui::IconX { size: 14 }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use shared::download::{DownloadProgress, DownloadState};

    #[test]
    fn settings_search_only_offers_reachable_destinations_for_this_listener() {
        let t = Translator(Locale::Fr);
        for admin in [false, true] {
            let commands = settings_palette_commands(t, admin, true);
            for command in &commands {
                let target = command.id.strip_prefix("settings.").unwrap();
                let (route, _) = settings_palette_route(target, admin).expect("reachable setting");
                assert_eq!(route.to_string().parse::<Route>().unwrap(), route);
            }
            for target in ["users", "connections", "system"] {
                let id = format!("settings.{target}");
                assert_eq!(commands.iter().any(|cmd| cmd.id == id), admin);
                assert_eq!(settings_palette_route(target, admin).is_some(), admin);
            }
            let matches = ui::filter_palette_commands(&commands, t.settings_history_title());
            assert_eq!(matches[0].id, "settings.history");
        }
        assert_eq!(
            settings_palette_route("status", false),
            Some((
                Route::settings("account", Some("status")),
                Some(SettingsFocus::Status)
            ))
        );
        assert_eq!(
            settings_palette_route("history", false),
            Some((
                Route::settings("advanced", Some("history")),
                Some(SettingsFocus::History)
            ))
        );
        assert_eq!(
            settings_palette_route("mixes", false),
            Some((
                Route::settings("discovery", Some("mixes")),
                Some(SettingsFocus::Mixes(None))
            ))
        );
        let old_server = settings_palette_commands(t, false, false);
        assert!(ui::filter_palette_commands(&old_server, "scrobble").is_empty());
        assert!(ui::filter_palette_commands(&old_server, "refill").is_empty());
        assert_eq!(
            ui::filter_palette_commands(&old_server, "ReplayGain").len(),
            1
        );
    }

    fn sample_download(id: &str, state: DownloadState, batch_id: Option<&str>) -> DownloadProgress {
        DownloadProgress {
            id: id.into(),
            source: "peer".into(),
            item: format!("{id}.flac"),
            size: 100,
            transferred: 100,
            state,
            percent: 100.0,
            speed: 0.0,
            error: None,
            backend: Some("slskd".into()),
            batch_id: batch_id.map(Into::into),
            batch_label: None,
            local_path: None,
            import_output: None,
            retryable: false,
            failure: None,
            skip: None,
            queued_at_source: false,
            attempts: 1,
            queue_position: None,
            pending_retry: None,
            job: None,
            job_id: None,
            request: None,
            index: None,
        }
    }

    #[test]
    fn needs_attention_counts_skipped_batches_failed_rows_and_manual_choices() {
        use shared::download::SkipKind;
        use std::collections::HashMap;

        let mut already_in_lib = sample_download("d0", DownloadState::ImportSkipped, None);
        already_in_lib.skip = Some(SkipKind::AlreadyInLibrary);

        let downloads: HashMap<String, DownloadProgress> = [
            // Already-in-library skip does NOT count toward attention
            already_in_lib,
            // 2 rows in the same skipped album batch count as 1 attention item
            sample_download("d1", DownloadState::ImportSkipped, Some("album-1")),
            sample_download("d2", DownloadState::ImportSkipped, Some("album-1")),
            // Standalone failed track counts as 1
            sample_download("d3", DownloadState::Failed("timeout".into()), None),
            // Healthy in-flight & imported rows do not count
            sample_download("d4", DownloadState::InProgress, None),
            sample_download("d5", DownloadState::Imported, None),
        ]
        .into_iter()
        .map(|d| (d.item.clone(), d))
        .collect();

        let acquires: HashMap<String, AcquireTrackState> = [
            AcquireStageBadge::NeedsManualChoice {
                message: Some("Pick a source".into()),
            },
            AcquireStageBadge::Failed {
                message: Some("No match found".into()),
            },
            AcquireStageBadge::Importing,
        ]
        .into_iter()
        .enumerate()
        .map(|(i, badge)| {
            let request = shared::download::AcquireAndPlayRequest {
                artist: "Artist".into(),
                title: format!("Track {i}"),
                album: None,
                recording_mbid: None,
                release_mbid: None,
                duration_s: None,
                prefer_fast: true,
            };
            let mut state = AcquireTrackState::pending(request, None, true, None);
            state.badge = badge;
            (format!("k{i}"), state)
        })
        .collect();

        let dl_count = ui::downloads_needs_attention_count(&downloads);
        let extra_count = crate::web_player::count_acquire_needs_attention(acquires.values());
        let shell_count = count_needs_attention(&downloads, &acquires);

        assert_eq!(dl_count, 2);
        assert_eq!(extra_count, 2);
        assert_eq!(shell_count, 4);
        // Shell (TopBar/Sidebar/MobileNav), Activity, and Downloads Drawer all agree
        assert_eq!(shell_count, dl_count + extra_count);
    }

    #[test]
    fn route_page_title_uses_soulbeet_casing_for_all_views() {
        assert_eq!(route_page_title(&Route::HomePage {}), "Home · Soulbeet");
        assert_eq!(
            route_page_title(&Route::DiscoverPage { panel: None }),
            "Discover · Soulbeet"
        );
        assert_eq!(
            route_page_title(&Route::SearchPage {
                query: SearchRouteQuery::default()
            }),
            "Search · Soulbeet"
        );
        assert_eq!(
            route_page_title(&Route::LibraryPage { tab: None }),
            "Library · Soulbeet"
        );
        assert_eq!(
            route_page_title(&Route::ActivityPage { tab: None }),
            "Activity · Soulbeet"
        );
        assert_eq!(
            route_page_title(&Route::SettingsPage {
                query: Default::default(),
            }),
            "Settings · Soulbeet"
        );
    }

    #[test]
    fn studio_shell_active_translator_conditional_calls_do_not_corrupt_hook_order() {
        use std::cell::RefCell;
        use std::rc::Rc;

        #[component]
        fn ConditionalTitleChild(
            calls: Signal<usize>,
            observed: Rc<RefCell<Vec<(usize, String)>>>,
        ) -> Element {
            let count = calls();
            let mut last_title = String::new();
            for _ in 0..count {
                last_title = route_page_title(&Route::HomePage {}).to_string();
            }
            let sentinel = use_signal(|| "shell-hook-slot".to_string());
            observed
                .borrow_mut()
                .push((count, format!("{last_title}|{}", sentinel())));
            rsx! { span { "{last_title}" } }
        }

        let observed = Rc::new(RefCell::new(Vec::<(usize, String)>::new()));
        let mut dom = VirtualDom::new(|| {
            let calls = use_context::<Signal<usize>>();
            let observed = use_context::<Rc<RefCell<Vec<(usize, String)>>>>();
            rsx! {
                ConditionalTitleChild { calls, observed }
            }
        });
        let mut calls = dom.in_scope(ScopeId::ROOT, || Signal::new(0usize));
        let locale = dom.in_scope(ScopeId::ROOT, || Signal::new(Locale::Fr));
        dom.provide_root_context(calls);
        dom.provide_root_context(locale);
        dom.provide_root_context(observed.clone());

        dom.rebuild_in_place();
        for next_calls in [2usize, 0, 1] {
            dom.in_scope(ScopeId::ROOT, || calls.set(next_calls));
            dom.render_immediate(&mut dioxus::core::NoOpMutations);
        }

        let expected_fr = route_page_title_localized(&Route::HomePage {}, Translator(Locale::Fr));
        let records = observed.borrow();
        assert_eq!(records.len(), 4);
        assert_eq!(records[0], (0, "|shell-hook-slot".to_string()));
        assert_eq!(records[1], (2, format!("{expected_fr}|shell-hook-slot")));
        assert_eq!(records[2], (0, "|shell-hook-slot".to_string()));
        assert_eq!(records[3], (1, format!("{expected_fr}|shell-hook-slot")));
    }
}
