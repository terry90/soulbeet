//! Studio Library view: Playlists browser, Tracks catalog, Albums grid, Artists index,
//! Starred list, Pending Discovery tracks, and Library Stats overview.

use std::collections::{HashMap, HashSet};

use dioxus::prelude::*;
use shared::navidrome::{LibraryStats, TopPlayedTrack};
use soulbeet_i18n::format::format_number;
use soulbeet_i18n::{use_i18n, Locale, Translator};
use ui::{
    dashboard::StatsOverview, friendly_error, normalize_mix_slug, resolve_playlist_mix_sleeve_slug,
    restore_focus_to_trigger, use_player, web_cover_art_url, ArtFallbackKind, ConfirmModal,
    CoverImage, IconFolderInput, IconListMusic, IconListPlus,
    IconLoader, IconMoreHorizontal, IconPencil, IconPlay, IconPlus, IconRefreshCw, IconSearch,
    IconShuffle, IconTrash2, IconX, LibraryCareStudio, LibraryImportModal, MenuTriggerRef,
    PlayerTrack, PlaylistArtwork, PlaylistCategory, PlaylistImportModal, StudioMenu, TrackRow,
    TrackRowState,
};

use crate::auth::use_auth;
use crate::navidrome_web::{
    fetch_album_list, fetch_album_tracks, fetch_artists, fetch_playlist_tracks, AlbumListSort,
    SubsonicAlbumSummary, SubsonicArtistSummary, SubsonicPlaylistSummary, ALBUM_LIST_PAGE_SIZE,
};
use crate::views::library_songs::{use_library_songs, LibrarySongsPanel};
use crate::views::SearchRouteQuery;
use crate::web_player::use_studio;
use crate::Route;

const TRACKS_PAGE_SIZE: usize = 100;

/// Formats a non-negative integer with English thousands separators (e.g., `1444` -> `"1,444"`).
#[cfg(test)]
fn format_count(n: u64) -> String {
    format_number(Locale::En, n)
}

/// The number on the Tracks tab. A filter never changes it.
fn tracks_badge_text(locale: Locale, unfiltered_total: Option<u64>) -> Option<String> {
    unfiltered_total
        .filter(|&n| n > 0)
        .map(|n| format_number(locale, n))
}

fn album_sort_label(sort: AlbumListSort, t: Translator) -> &'static str {
    match sort {
        AlbumListSort::AlphabeticalByName => t.library_sort_az(),
        AlbumListSort::AlphabeticalByArtist => t.library_sort_by_artist(),
        AlbumListSort::Newest => t.library_sort_newest(),
        AlbumListSort::Recent => t.library_sort_recent(),
        AlbumListSort::Frequent => t.library_sort_frequent(),
    }
}

/// Merges a fetched `getAlbumList2` page into `existing`, deduplicating album IDs
/// while advancing the server offset by the raw page length returned by Navidrome.
fn merge_album_page(
    existing: &mut Vec<SubsonicAlbumSummary>,
    page: Vec<SubsonicAlbumSummary>,
    offset: u32,
    page_size: u32,
) -> (u32, bool) {
    let raw_len = page.len() as u32;
    let has_more = raw_len >= page_size && page_size > 0;
    let next_offset = offset.saturating_add(raw_len);
    let mut seen: HashSet<String> = existing.iter().map(|a| a.id.clone()).collect();
    for alb in page {
        if seen.insert(alb.id.clone()) {
            existing.push(alb);
        }
    }
    (next_offset, has_more)
}

fn albums_badge_text_localized(locale: Locale, count: usize, has_more: bool) -> Option<String> {
    if count == 0 {
        None
    } else if has_more {
        Some(format!("{}+", format_number(locale, count as u64)))
    } else {
        Some(format_number(locale, count as u64))
    }
}

#[cfg(test)]
fn albums_badge_text(count: usize, has_more: bool) -> Option<String> {
    albums_badge_text_localized(Locale::En, count, has_more)
}

fn empty_albums_message_localized(
    t: Translator,
    has_navidrome: bool,
    offline_only: bool,
    sort: AlbumListSort,
) -> &'static str {
    if offline_only {
        t.library_empty_albums_offline()
    } else if !has_navidrome {
        t.library_empty_albums_connect()
    } else if sort == AlbumListSort::Recent {
        t.library_empty_albums_recent()
    } else if sort == AlbumListSort::Frequent {
        t.library_empty_albums_frequent()
    } else {
        t.library_empty_albums_none()
    }
}

fn empty_playlists_message_localized(
    t: Translator,
    has_navidrome: bool,
    offline_only: bool,
) -> &'static str {
    if offline_only {
        t.library_offline_playlist_stream()
    } else if has_navidrome {
        t.library_empty_connected_playlists()
    } else {
        t.library_no_playlists_connect()
    }
}

fn empty_artists_message_localized(
    t: Translator,
    has_navidrome: bool,
    offline_only: bool,
) -> &'static str {
    if !has_navidrome && !offline_only {
        t.library_connect_view_artists()
    } else {
        t.library_no_artists_found()
    }
}

#[cfg(test)]
fn empty_albums_message(has_navidrome: bool, offline_only: bool, sort: AlbumListSort) -> &'static str {
    empty_albums_message_localized(Translator::new(Locale::En), has_navidrome, offline_only, sort)
}

fn render_track_row_skeletons(prefix: &str, label: &str, count: usize) -> Element {
    rsx! {
        div {
            role: "status",
            aria_label: "{label}",
            class: "space-y-1.5 py-2",
            for i in 0..count {
                div {
                    key: "{prefix}-{i}",
                    class: "h-14 rounded-[8px] bg-beet-surface border border-beet-border-subtle px-3 flex items-center gap-3 animate-pulse motion-reduce:animate-none",
                    div { class: "w-10 h-10 rounded-[6px] bg-beet-surface-high shrink-0" }
                    div { class: "flex-1 min-w-0 space-y-2",
                        div { class: "h-3 w-48 max-w-[60%] rounded bg-beet-surface-high" }
                        div { class: "h-2.5 w-32 max-w-[40%] rounded bg-beet-surface-high/70" }
                    }
                    div { class: "h-3 w-10 rounded bg-beet-surface-high shrink-0" }
                }
            }
        }
    }
}

fn render_playlist_grid_skeletons(t: Translator) -> Element {
    rsx! {
        div {
            role: "status",
            aria_label: t.nav_loading_playlists_aria(),
            class: "space-y-3",
            div { class: "h-5 w-32 rounded bg-beet-surface-high animate-pulse motion-reduce:animate-none" }
            div { class: "grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-3.5",
                for i in 0..6 {
                    div {
                        key: "pl-skel-{i}",
                        class: "p-4 rounded-[12px] bg-beet-surface border border-beet-border-subtle flex items-center gap-3 animate-pulse motion-reduce:animate-none",
                        div { class: "w-11 h-11 rounded-[8px] bg-beet-surface-high shrink-0" }
                        div { class: "flex-1 min-w-0 space-y-2",
                            div { class: "h-3.5 w-36 max-w-[60%] rounded bg-beet-surface-high" }
                            div { class: "h-2.5 w-20 rounded bg-beet-surface-high/70" }
                        }
                    }
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum LibraryTab {
    #[default]
    Playlists,
    Tracks,
    Albums,
    Artists,
    Starred,
    Discovery,
    Care,
    Stats,
}

impl LibraryTab {
    const ALL: [Self; 8] = [
        Self::Playlists,
        Self::Tracks,
        Self::Albums,
        Self::Artists,
        Self::Starred,
        Self::Discovery,
        Self::Care,
        Self::Stats,
    ];

    const fn id(self) -> &'static str {
        match self {
            Self::Playlists => "playlists",
            Self::Tracks => "tracks",
            Self::Albums => "albums",
            Self::Artists => "artists",
            Self::Starred => "starred",
            Self::Discovery => "discovery",
            Self::Care => "care",
            Self::Stats => "stats",
        }
    }

    fn from_slug(slug: &str) -> Option<Self> {
        match slug.trim().to_ascii_lowercase().as_str() {
            "playlists" => Some(Self::Playlists),
            "tracks" => Some(Self::Tracks),
            "albums" => Some(Self::Albums),
            "artists" => Some(Self::Artists),
            "starred" => Some(Self::Starred),
            "discovery" => Some(Self::Discovery),
            "care" => Some(Self::Care),
            "stats" => Some(Self::Stats),
            _ => None,
        }
    }

    const fn index(self) -> usize {
        match self {
            Self::Playlists => 0,
            Self::Tracks => 1,
            Self::Albums => 2,
            Self::Artists => 3,
            Self::Starred => 4,
            Self::Discovery => 5,
            Self::Care => 6,
            Self::Stats => 7,
        }
    }
}

#[component]
pub fn LibraryPage(#[props(default)] tab: Option<String>) -> Element {
    let t = use_i18n();
    let auth = use_auth();
    let player = use_player();
    let mut studio = use_studio();
    let navigator = use_navigator();
    let mut tab_elements =
        use_hook(|| CopyValue::new([const { None::<std::rc::Rc<MountedData>> }; 8]));

    let mut active_tab = use_signal(|| {
        tab.as_deref()
            .and_then(LibraryTab::from_slug)
            .unwrap_or_default()
    });
    use_effect(use_reactive(&tab, move |next_param| {
        let resolved = next_param
            .as_deref()
            .and_then(LibraryTab::from_slug)
            .unwrap_or_default();
        if *active_tab.peek() != resolved {
            active_tab.set(resolved);
        }
    }));
    let mut select_library_tab = move |next_tab: LibraryTab| {
        if *active_tab.peek() != next_tab {
            active_tab.set(next_tab);
        }
        navigator.replace(Route::LibraryPage {
            tab: Some(next_tab.id().to_string()),
        });
    };

    let mut albums_filter = use_signal(String::new);
    let mut artists_filter = use_signal(String::new);
    let mut import_modal_open = use_signal(|| false);
    let mut library_import_modal_open = use_signal(|| false);
    let mut open_album_menu = use_signal(|| None::<String>);
    let mut album_menu_triggers =
        use_hook(|| CopyValue::new(HashMap::<String, MenuTriggerRef>::new()));
    let mut open_playlist_menu = use_signal(|| None::<String>);
    let mut delete_playlist_target = use_signal(|| None::<(String, String)>);
    let mut deleting_playlist = use_signal(|| false);
    let on_view_activity = use_callback(move |()| {
        import_modal_open.set(false);
        navigator.push(Route::ActivityPage {
            tab: Some("imports".to_string()),
        });
    });

    let mut album_sort = use_signal(AlbumListSort::default);
    let mut albums_list = use_signal(Vec::<SubsonicAlbumSummary>::new);
    let mut albums_next_offset = use_signal(|| 0u32);
    let mut albums_has_more = use_signal(|| false);
    let mut albums_loading = use_signal(|| false);
    let mut albums_loading_more = use_signal(|| false);
    let mut albums_error = use_signal(|| None::<String>);
    let mut albums_req_id = use_signal(|| 0u64);
    let mut loaded_albums_key = use_signal(|| None::<(String, String, AlbumListSort)>);

    // Artists tab state
    let mut artists_list = use_signal(Vec::<SubsonicArtistSummary>::new);
    let mut artists_loading = use_signal(|| false);
    let mut artists_error = use_signal(|| None::<String>);
    let mut artists_req_id = use_signal(|| 0u64);
    let mut loaded_artists_key = use_signal(|| None::<(String, String)>);

    let tracks = use_library_songs(move || active_tab() == LibraryTab::Tracks);
    let tracks_total = use_memo(move || tracks.read().unfiltered_total());

    let load_artists = use_callback(move |()| {
        if player.offline_only() {
            return;
        }
        let Some(info) = studio.navidrome_info() else {
            return;
        };
        let req_id = artists_req_id.peek().wrapping_add(1);
        artists_req_id.set(req_id);
        loaded_artists_key.set(Some((info.base_url.clone(), info.username.clone())));
        artists_loading.set(true);
        artists_error.set(None);
        spawn(async move {
            let res = fetch_artists(&info).await;
            if *artists_req_id.peek() != req_id {
                return;
            }
            match res {
                Ok(list) => {
                    artists_list.set(list);
                    artists_error.set(None);
                }
                Err(e) => {
                    loaded_artists_key.set(None);
                    artists_error.set(Some(e));
                }
            }
            artists_loading.set(false);
        });
    });

    // Lazy-load Artists and invalidate stale session data on Navidrome session changes.
    use_effect(move || {
        let tab = active_tab();
        let offline = player.offline_only();
        let nav = studio
            .bootstrap
            .read()
            .as_ref()
            .and_then(|b| b.navidrome.clone());
        match nav {
            Some(info) if !offline => {
                let session_key = (info.base_url.clone(), info.username.clone());
                if loaded_artists_key
                    .peek()
                    .as_ref()
                    .is_some_and(|k| k != &session_key)
                {
                    let next_req = artists_req_id.peek().wrapping_add(1);
                    artists_req_id.set(next_req);
                    loaded_artists_key.set(None);
                    artists_list.set(Vec::new());
                    artists_error.set(None);
                    artists_loading.set(false);
                }
                if tab == LibraryTab::Artists
                    && loaded_artists_key.peek().as_ref() != Some(&session_key)
                {
                    load_artists.call(());
                }
            }
            None => {
                if loaded_artists_key.peek().is_some()
                    || *artists_loading.peek()
                    || !artists_list.peek().is_empty()
                {
                    let next_req = artists_req_id.peek().wrapping_add(1);
                    artists_req_id.set(next_req);
                    loaded_artists_key.set(None);
                    artists_list.set(Vec::new());
                    artists_error.set(None);
                    artists_loading.set(false);
                }
            }
            Some(_) => {
                if *artists_loading.peek() {
                    let next_req = artists_req_id.peek().wrapping_add(1);
                    artists_req_id.set(next_req);
                    artists_loading.set(false);
                    loaded_artists_key.set(None);
                }
            }
        }
    });

    let play_album_now = use_callback(move |(aid, name): (String, String)| {
        if player.offline_only() {
            studio.show_toast(t.library_offline_album_stream());
            return;
        }
        let Some(info) = studio.navidrome_info() else {
            return;
        };
        spawn(async move {
            match fetch_album_tracks(&info, &aid).await {
                Ok(mut tracks) if !tracks.is_empty() => {
                    for track in &mut tracks {
                        studio.apply_curation_overrides(track);
                    }
                    player.play_queue(tracks, 0);
                    player.set_album_source(Some(aid));
                }
                _ => {
                    studio.show_toast(t.library_no_playable_in(&name));
                }
            }
        });
    });

    let play_playlist_now = use_callback(move |(pid, name): (String, String)| {
        if player.offline_only() {
            studio.show_toast(t.library_offline_playlist_stream());
            return;
        }
        let Some(info) = studio.navidrome_info() else {
            return;
        };
        spawn(async move {
            match fetch_playlist_tracks(&info, &pid).await {
                Ok(mut tracks) => {
                    studio.sync_playlist_count(&pid, tracks.len() as u32);
                    if tracks.is_empty() {
                        studio.show_toast(t.library_playlist_no_playable(&name));
                    } else {
                        for track in &mut tracks {
                            studio.apply_curation_overrides(track);
                        }
                        let resolved_slug = {
                            let pl_opt = studio
                                .playlists
                                .peek()
                                .iter()
                                .find(|p| p.id == pid)
                                .cloned();
                            let matched_slug = studio
                                .contextual_mixes
                                .peek()
                                .iter()
                                .find(|m| m.navidrome_playlist_id.as_deref() == Some(pid.as_str()))
                                .map(|m| m.slug.clone());
                            resolve_playlist_mix_sleeve_slug(
                                matched_slug.as_deref(),
                                pl_opt.as_ref().map(|p| p.name.as_str()).unwrap_or(&name),
                                pl_opt.as_ref().map(|p| p.comment.as_str()),
                            )
                        };
                        player.play_queue(tracks, 0);
                        player.set_playback_source(resolved_slug, Some(pid.clone()));
                    }
                }
                Err(_) => {
                    studio.show_toast(t.library_playlist_no_playable(&name));
                }
            }
        });
    });

    let load_albums_page = use_callback(move |(sort, append): (AlbumListSort, bool)| {
        if player.offline_only() {
            studio.show_toast(t.library_offline_remote_albums());
            return;
        }
        let Some(info) = studio.navidrome_info() else {
            return;
        };
        if append && (*albums_loading.peek() || *albums_loading_more.peek()) {
            return;
        }
        let offset = if append { *albums_next_offset.peek() } else { 0 };
        let req_id = albums_req_id.peek().wrapping_add(1);
        albums_req_id.set(req_id);
        if append {
            albums_loading_more.set(true);
        } else {
            albums_loading.set(true);
            albums_loading_more.set(false);
            albums_error.set(None);
            albums_list.set(Vec::new());
            albums_next_offset.set(0);
            albums_has_more.set(false);
        }
        spawn(async move {
            let res = fetch_album_list(&info, sort, ALBUM_LIST_PAGE_SIZE, offset).await;
            if *albums_req_id.peek() != req_id {
                return;
            }
            match res {
                Ok(page) => {
                    let mut next = if append {
                        albums_list.peek().clone()
                    } else {
                        Vec::new()
                    };
                    let (next_offset, has_more) =
                        merge_album_page(&mut next, page, offset, ALBUM_LIST_PAGE_SIZE);
                    albums_list.set(next);
                    albums_next_offset.set(next_offset);
                    albums_has_more.set(has_more);
                    albums_error.set(None);
                }
                Err(e) => {
                    if append {
                        studio.show_toast(t.library_err_load_more_albums(&e));
                    } else {
                        loaded_albums_key.set(None);
                        albums_error.set(Some(e));
                    }
                }
            }
            albums_loading.set(false);
            albums_loading_more.set(false);
        });
    });

    // Load the full Navidrome album catalog as soon as bootstrap resolves or sort changes.
    use_effect(move || {
        let sort = album_sort();
        let offline = player.offline_only();
        let nav = studio
            .bootstrap
            .read()
            .as_ref()
            .and_then(|b| b.navidrome.clone());
        match nav {
            Some(info) if !offline => {
                let key = (info.base_url.clone(), info.username.clone(), sort);
                if loaded_albums_key.peek().as_ref() != Some(&key) {
                    loaded_albums_key.set(Some(key));
                    load_albums_page.call((sort, false));
                }
            }
            None => {
                if loaded_albums_key.peek().is_some()
                    || *albums_loading.peek()
                    || *albums_loading_more.peek()
                    || !albums_list.peek().is_empty()
                {
                    let next_req = albums_req_id.peek().wrapping_add(1);
                    albums_req_id.set(next_req);
                    loaded_albums_key.set(None);
                    albums_list.set(Vec::new());
                    albums_next_offset.set(0);
                    albums_has_more.set(false);
                    albums_error.set(None);
                    albums_loading.set(false);
                    albums_loading_more.set(false);
                }
            }
            Some(_) => {
                // Offline Only toggled on: cancel any in-flight album fetch cleanly.
                if *albums_loading.peek() || *albums_loading_more.peek() {
                    let was_initial = *albums_loading.peek();
                    let next_req = albums_req_id.peek().wrapping_add(1);
                    albums_req_id.set(next_req);
                    albums_loading.set(false);
                    albums_loading_more.set(false);
                    if was_initial {
                        loaded_albums_key.set(None);
                    }
                }
            }
        }
    });

    // Mounted-only silent revalidation when `studio.library_rev` advances (for example after an
    // import, retag, delete, or external Navidrome scan). Never flips loading spinners or clears
    // existing rows; unmounted tabs are marked dirty by rev mismatch and silently revalidate on visit.
    let mut artists_synced_rev = use_signal(|| *studio.library_rev.peek());
    let mut albums_synced_rev = use_signal(|| *studio.library_rev.peek());

    use_effect(move || {
        let rev = (studio.library_rev)();
        let tab = active_tab();
        if player.offline_only() {
            return;
        }
        let Some(info) = studio.navidrome_info() else {
            return;
        };
        match tab {
            LibraryTab::Artists => {
                if *artists_synced_rev.peek() == rev || loaded_artists_key.peek().is_none() {
                    return;
                }
                artists_synced_rev.set(rev);
                let req_id = artists_req_id.peek().wrapping_add(1);
                artists_req_id.set(req_id);
                spawn(async move {
                    if let Ok(list) = fetch_artists(&info).await {
                        if *artists_req_id.peek() == req_id && *artists_list.peek() != list {
                            artists_list.set(list);
                            artists_error.set(None);
                        }
                    }
                });
            }
            LibraryTab::Albums => {
                if *albums_synced_rev.peek() == rev || loaded_albums_key.peek().is_none() {
                    return;
                }
                albums_synced_rev.set(rev);
                let sort = *album_sort.peek();
                let current_len = albums_list.peek().len();
                let target_len = (current_len as u32).max(ALBUM_LIST_PAGE_SIZE);
                let req_id = albums_req_id.peek().wrapping_add(1);
                albums_req_id.set(req_id);
                spawn(async move {
                    const MAX_ALBUMS_PAGE: u32 = 200;
                    let mut next = Vec::new();
                    let mut offset = 0u32;
                    let mut has_more = false;
                    while offset < target_len {
                        let chunk = target_len
                            .saturating_sub(offset)
                            .clamp(1, MAX_ALBUMS_PAGE);
                        let Ok(page) = fetch_album_list(&info, sort, chunk, offset).await else {
                            return;
                        };
                        if *albums_req_id.peek() != req_id {
                            return;
                        }
                        let raw_len = page.len();
                        let (next_offset, page_has_more) =
                            merge_album_page(&mut next, page, offset, chunk);
                        offset = next_offset;
                        has_more = page_has_more;
                        if raw_len == 0 || !has_more {
                            break;
                        }
                    }
                    if *albums_req_id.peek() != req_id {
                        return;
                    }
                    if *albums_list.peek() != next {
                        albums_list.set(next);
                    }
                    if *albums_next_offset.peek() != offset {
                        albums_next_offset.set(offset);
                    }
                    if *albums_has_more.peek() != has_more {
                        albums_has_more.set(has_more);
                    }
                    if albums_error.peek().is_some() {
                        albums_error.set(None);
                    }
                });
            }
            _ => {}
        }
    });

    let offline_only = player.offline_only();
    let bootstrap_pending = !(studio.bootstrap_loaded)();
    let browse_loaded = (studio.browse_loaded)();
    let mixes_loaded = (studio.mixes_loaded)();
    let triage_loaded = (studio.triage_loaded)();
    let playlists_loading = !browse_loaded || !mixes_loaded;
    let nav_info = studio.navidrome_info();
    let has_navidrome = nav_info.is_some();
    let current_album_key = nav_info
        .as_ref()
        .map(|info| (info.base_url.clone(), info.username.clone(), album_sort()));
    let albums_load_pending = !offline_only
        && albums_error.read().is_none()
        && (bootstrap_pending
            || current_album_key
                .as_ref()
                .is_some_and(|key| loaded_albums_key.read().as_ref() != Some(key)));
    let current_artists_key = nav_info
        .as_ref()
        .map(|info| (info.base_url.clone(), info.username.clone()));
    let artists_load_pending = !offline_only
        && artists_error.read().is_none()
        && (bootstrap_pending
            || current_artists_key
                .as_ref()
                .is_some_and(|key| loaded_artists_key.read().as_ref() != Some(key)));
    let deleted_albums = studio.deleted_album_ids.read().clone();
    let playlists: Vec<_> = studio
        .playlists
        .read()
        .iter()
        .filter(|p| !(p.category == PlaylistCategory::Seasonal && p.song_count == 0))
        .cloned()
        .collect();
    let overlaid_mixes = {
        let raw_mixes = studio.contextual_mixes.read();
        let progress = studio.discovery_progress.read();
        ui::overlay_mix_preparation(&raw_mixes, progress.as_ref())
    };
    let user_playlists: Vec<&SubsonicPlaylistSummary> = playlists
        .iter()
        .filter(|pl| !pl.category.is_soulbeet_mix())
        .collect();
    let mut mix_playlists: Vec<&SubsonicPlaylistSummary> = playlists
        .iter()
        .filter(|pl| pl.category.is_soulbeet_mix())
        .collect();
    mix_playlists.sort_by_key(|pl| pl.category.sort_rank());
    let matched_playlist_ids: HashSet<&str> =
        mix_playlists.iter().map(|pl| pl.id.as_str()).collect();
    let synth_preparing_mixes: Vec<_> = overlaid_mixes
        .iter()
        .filter(|m| {
            m.is_preparing()
                && m.navidrome_playlist_id
                    .as_deref()
                    .is_none_or(|pid| !matched_playlist_ids.contains(pid))
        })
        .cloned()
        .collect();
    let total_playlists_count = playlists.len() + synth_preparing_mixes.len();
    let albums: Vec<_> = albums_list
        .read()
        .iter()
        .filter(|a| !deleted_albums.iter().any(|d| d == &a.id))
        .cloned()
        .collect();
    let starred = studio.use_starred_tracks();
    let starred_limit = use_signal(|| TRACKS_PAGE_SIZE);
    let triage = studio.visible_triage_tracks();

    // Honor any legacy Left Rail playlist selection by pushing the dedicated route.
    use_effect(move || {
        if let Some(pid) = (studio.selected_playlist_id)() {
            studio.selected_playlist_id.set(None);
            navigator.push(Route::PlaylistDetailPage { id: pid });
        }
    });

    let artists = artists_list.read().clone();
    rsx! {
        div { class: "space-y-6",
            // Category Tabs
            div { class: "mb-[16px] flex flex-wrap items-center justify-between gap-3",
                div { class: "relative w-full min-w-0 sm:w-auto",
                    div {
                        role: "tablist",
                        aria_label: t.library_sections_aria(),
                        "data-scrollable-tabs": "true",
                        class: "inline-flex items-center gap-1 p-1 rounded-[12px] bg-beet-surface-low border border-beet-border-subtle overflow-x-auto no-scrollbar max-w-full",
                        for (tab, label, badge) in [
                            (
                                LibraryTab::Playlists,
                                t.library_playlists(),
                                (!playlists_loading && total_playlists_count > 0)
                                    .then(|| format_number(t.0, total_playlists_count as u64)),
                            ),
                            (
                                LibraryTab::Tracks,
                                t.library_tracks(),
                                tracks_badge_text(t.0, tracks_total()),
                            ),
                            (
                                LibraryTab::Albums,
                                t.library_albums(),
                                albums_badge_text_localized(t.0, albums.len(), albums_has_more()),
                            ),
                            (
                                LibraryTab::Artists,
                                t.library_artists(),
                                (!artists.is_empty()).then(|| format_number(t.0, artists.len() as u64)),
                            ),
                            (
                                LibraryTab::Starred,
                                t.library_tab_starred(),
                                (!starred.is_empty()).then(|| format_number(t.0, starred.len() as u64)),
                            ),
                            (
                                LibraryTab::Discovery,
                                t.library_tab_discovery(),
                                (!triage.is_empty()).then(|| format_number(t.0, triage.len() as u64)),
                            ),
                            (LibraryTab::Care, t.care_tab_short(), None),
                            (LibraryTab::Stats, t.library_tab_stats(), None),
                        ] {
                            {
                                let active = active_tab() == tab;
                                let tab_id = tab.id();
                                let tab_idx = tab.index();
                                let cls = if active {
                                    "bg-beet-surface-high text-beet-text-primary border border-beet-border-default rounded-[8px]"
                                } else {
                                    "text-beet-text-secondary hover:text-beet-text-primary border border-transparent rounded-[8px]"
                                };
                                rsx! {
                                    button {
                                        key: "{tab_id}",
                                        id: "library-tab-{tab_id}",
                                        r#type: "button",
                                        role: "tab",
                                        tabindex: if active { "0" } else { "-1" },
                                        aria_selected: if active { "true" } else { "false" },
                                        aria_controls: active.then(|| format!("library-panel-{tab_id}")),
                                        class: "inline-flex items-center justify-center gap-1.5 whitespace-nowrap shrink-0 min-h-[36px] py-1.5 px-3 text-[13px] font-medium transition-colors cursor-pointer {cls}",
                                        onmounted: move |evt| {
                                            tab_elements.write()[tab_idx] = Some(evt.data());
                                        },
                                        onclick: move |_| {
                                            select_library_tab(tab);
                                        },
                                        onkeydown: move |evt: KeyboardEvent| {
                                            let next_idx = match evt.key() {
                                                Key::ArrowRight => (tab_idx + 1) % LibraryTab::ALL.len(),
                                                Key::ArrowLeft => (tab_idx + LibraryTab::ALL.len() - 1) % LibraryTab::ALL.len(),
                                                Key::Home => 0,
                                                Key::End => LibraryTab::ALL.len() - 1,
                                                _ => return,
                                            };
                                            evt.prevent_default();
                                            select_library_tab(LibraryTab::ALL[next_idx]);
                                            if let Some(el) = tab_elements.read()[next_idx].clone() {
                                                spawn(async move {
                                                    let _ = el.set_focus(true).await;
                                                });
                                            }
                                        },
                                        span { "{label}" }
                                        if let Some(count) = badge {
                                            span { class: "tabular-nums-mono text-[11px] opacity-75",
                                                "{count}"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    div {
                        class: "pointer-events-none sm:hidden absolute inset-y-0 right-0 w-10 bg-gradient-to-l from-beet-canvas via-beet-canvas/80 to-transparent",
                        aria_hidden: "true",
                    }
                }
                if active_tab() == LibraryTab::Playlists {
                    div { class: "flex flex-wrap items-center gap-2",
                        button {
                            r#type: "button",
                            class: "inline-flex items-center justify-center gap-1.5 min-h-[36px] py-1.5 px-4 rounded-full border border-transparent bg-beet-leaf-solid text-beet-leaf-ink text-[13px] font-semibold hover:brightness-105 transition-[color,background-color,border-color,filter] cursor-pointer",
                            onclick: move |_| studio.open_create_playlist("", Vec::new()),
                            IconPlus { size: 15 }
                            span { "{t.playlists_new_title()}" }
                        }
                        button {
                            r#type: "button",
                            class: "inline-flex items-center justify-center gap-1.5 min-h-[36px] py-1.5 px-4 rounded-full bg-beet-accent-surface border border-beet-accent-solid/45 hover:bg-beet-accent-solid hover:text-beet-text-primary text-beet-accent-text text-[13px] font-medium transition-colors cursor-pointer",
                            onclick: move |_| import_modal_open.set(true),
                            IconListPlus { size: 15 }
                            span { "{t.playlists_import_title()}" }
                        }
                    }
                }
            }

            div {
                id: format!("library-panel-{}", active_tab().id()),
                role: "tabpanel",
                aria_labelledby: format!("library-tab-{}", active_tab().id()),
                tabindex: "0",
                class: "focus:outline-none",
                {
                    match active_tab() {
                    LibraryTab::Playlists => rsx! {
                        if playlists_loading {
                            {render_playlist_grid_skeletons(t)}
                        } else {
                            {
                                let active_mix_slug = player.active_mix_slug();
                                let active_playlist_id = player.active_playlist_id();

                                if playlists.is_empty() && synth_preparing_mixes.is_empty() {
                                    rsx! {
                                        div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-8 text-center space-y-4",
                                            p { class: "text-[13px] text-beet-text-secondary max-w-md mx-auto",
                                                "{empty_playlists_message_localized(t, has_navidrome, offline_only)}"
                                            }
                                            if has_navidrome && !offline_only {
                                                LibraryEmptyActions {
                                                    on_import_playlist: move |_| import_modal_open.set(true),
                                                    on_import_disk: move |_| library_import_modal_open.set(true),
                                                }
                                            }
                                        }
                                    }
                                } else {
                                rsx! {
                                    div { class: "space-y-8",
                                        if !user_playlists.is_empty() {
                                            section { class: "space-y-3",
                                                div { class: "flex items-center justify-between gap-2",
                                                    h2 { class: "text-[17px] font-semibold tracking-[-0.015em] text-beet-text-primary",
                                                        "{t.nav_your_playlists()}"
                                                    }
                                                    span { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary",
                                                        "{format_number(t.0, user_playlists.len() as u64)}"
                                                    }
                                                }
                                                div { class: "grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-3.5",
                                                    for pl in user_playlists.iter() {
                                                        {
                                                            let matched_slug = overlaid_mixes
                                                                .iter()
                                                                .find(|m| m.navidrome_playlist_id.as_deref() == Some(pl.id.as_str()))
                                                                .map(|m| m.slug.as_str());
                                                            let mix_slug = resolve_playlist_mix_sleeve_slug(
                                                                matched_slug,
                                                                &pl.name,
                                                                Some(&pl.comment),
                                                            );
                                                            let is_static_editable =
                                                                !pl.is_smart && !pl.category.is_soulbeet_mix();
                                                            let pl_for_edit = (*pl).clone();
                                                            let pl_for_delete = (pl.id.clone(), pl.name.clone());
                                                            let pid_menu = pl.id.clone();
                                                            let menu_is_open = open_playlist_menu.read().as_deref()
                                                                == Some(pl.id.as_str());
                                                            let on_edit = is_static_editable.then(|| {
                                                                EventHandler::new(move |()| {
                                                                    studio.open_edit_playlist(
                                                                        pl_for_edit.id.clone(),
                                                                        pl_for_edit.name.clone(),
                                                                        pl_for_edit.comment.clone(),
                                                                        pl_for_edit.public,
                                                                    );
                                                                })
                                                            });
                                                            let on_delete = (is_static_editable && !offline_only).then(|| {
                                                                EventHandler::new(move |()| {
                                                                    delete_playlist_target.set(Some(pl_for_delete.clone()));
                                                                })
                                                            });
                                                            let pl_is_active = active_playlist_id.as_deref() == Some(pl.id.as_str())
                                                                || mix_slug.as_deref().is_some_and(|s| {
                                                                    active_mix_slug.as_deref().is_some_and(|a| {
                                                                        normalize_mix_slug(a) == normalize_mix_slug(s)
                                                                    })
                                                                });
                                                            rsx! {
                                                                PlaylistGridCard {
                                                                    key: "lib-pl-{pl.id}",
                                                                    playlist: (*pl).clone(),
                                                                    mix_slug,
                                                                    is_active: pl_is_active,
                                                                    menu_open: menu_is_open,
                                                                    on_toggle_menu: move |()| {
                                                                        if open_playlist_menu.peek().as_deref() == Some(pid_menu.as_str()) {
                                                                            open_playlist_menu.set(None);
                                                                        } else {
                                                                            open_playlist_menu.set(Some(pid_menu.clone()));
                                                                        }
                                                                    },
                                                                    on_close_menu: move |()| open_playlist_menu.set(None),
                                                                    on_open: move |pid: String| {
                                                                        navigator.push(Route::PlaylistDetailPage { id: pid });
                                                                    },
                                                                    on_play: move |pair| play_playlist_now.call(pair),
                                                                    on_edit,
                                                                    on_delete,
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }

                                        if !mix_playlists.is_empty() || !synth_preparing_mixes.is_empty() {
                                            section { class: "space-y-3",
                                                div { class: "flex items-center justify-between gap-2",
                                                    h2 { class: "text-[17px] font-semibold tracking-[-0.015em] text-beet-text-primary",
                                                        "{t.library_discovery_and_mixes()}"
                                                    }
                                                    span { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary",
                                                        "{format_number(t.0, (mix_playlists.len() + synth_preparing_mixes.len()) as u64)}"
                                                    }
                                                }
                                                div { class: "grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-3.5",
                                                    for pl in mix_playlists.iter() {
                                                        {
                                                            let matched_mix = overlaid_mixes
                                                                .iter()
                                                                .find(|m| m.navidrome_playlist_id.as_deref() == Some(pl.id.as_str()));
                                                            let mut playlist = (*pl).clone();
                                                            if let Some(mix) = matched_mix {
                                                                playlist.name = ui::format_mix_title(mix);
                                                            }
                                                            let matched_slug = matched_mix.map(|m| m.slug.as_str());
                                                            let preparing_label = matched_mix
                                                                .and_then(|m| ui::studio::i18n::format_mix_prep_status_localized(m, t));
                                                            let preparing_active = matched_mix
                                                                .is_some_and(|m| m.is_actively_preparing());
                                                            let preparing_queued = matched_mix
                                                                .is_some_and(|m| m.is_queued());
                                                            let mix_slug = resolve_playlist_mix_sleeve_slug(
                                                                matched_slug,
                                                                &pl.name,
                                                                Some(&pl.comment),
                                                            );
                                                            let pl_is_active = active_playlist_id.as_deref() == Some(pl.id.as_str())
                                                                || mix_slug.as_deref().is_some_and(|s| {
                                                                    active_mix_slug.as_deref().is_some_and(|a| {
                                                                        normalize_mix_slug(a) == normalize_mix_slug(s)
                                                                    })
                                                                });
                                                            rsx! {
                                                                PlaylistGridCard {
                                                                    key: "lib-mix-{pl.id}",
                                                                    playlist,
                                                                    mix_slug,
                                                                    is_active: pl_is_active,
                                                                    preparing_label,
                                                                    preparing_active,
                                                                    preparing_queued,
                                                                    on_open: move |pid: String| {
                                                                        let mix_slug = studio
                                                                            .contextual_mixes
                                                                            .peek()
                                                                            .iter()
                                                                            .find(|m| m.navidrome_playlist_id.as_deref() == Some(pid.as_str()))
                                                                            .map(|m| m.slug.clone());
                                                                        if let Some(slug) = mix_slug {
                                                                            navigator.push(Route::MixDetailPage { slug });
                                                                        } else {
                                                                            navigator.push(Route::PlaylistDetailPage { id: pid });
                                                                        }
                                                                    },
                                                                    on_play: move |pair| play_playlist_now.call(pair),
                                                                }
                                                            }
                                                        }
                                                    }
                                                    for mix in synth_preparing_mixes.iter() {
                                                        {
                                                            let synth_category = match mix.kind {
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
                                                            let synth_pl = SubsonicPlaylistSummary {
                                                                id: format!("mix:{}", mix.slug),
                                                                name: ui::studio::i18n::format_mix_title_localized(mix, t),
                                                                song_count: mix.track_count,
                                                                duration: 0,
                                                                cover_art: None,
                                                                comment: String::new(),
                                                                owner: String::new(),
                                                                public: false,
                                                                is_smart: true,
                                                                category: synth_category,
                                                            };
                                                            let slug_open = mix.slug.clone();
                                                            let preparing_label = ui::studio::i18n::format_mix_prep_status_localized(mix, t)
                                                                .or_else(|| Some(t.nav_prep_preparing().to_string()));
                                                            let preparing_active = mix.is_actively_preparing();
                                                            let preparing_queued = mix.is_queued();
                                                            rsx! {
                                                                PlaylistGridCard {
                                                                    key: "lib-mix-prep-{mix.slug}",
                                                                    playlist: synth_pl,
                                                                    mix_slug: Some(mix.slug.clone()),
                                                                    is_active: false,
                                                                    preparing_label,
                                                                    preparing_active,
                                                                    preparing_queued,
                                                                    on_open: move |_| {
                                                                        navigator.push(Route::MixDetailPage {
                                                                            slug: slug_open.clone(),
                                                                        });
                                                                    },
                                                                    on_play: move |_| {},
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
                    },
                    LibraryTab::Albums => {
                        let alb_q = albums_filter();
                        let alb_q_norm = alb_q.trim().to_ascii_lowercase();
                        let filtered_albums: Vec<_> = if alb_q_norm.is_empty() {
                            albums.clone()
                        } else {
                            albums
                                .iter()
                                .filter(|a| {
                                    a.name.to_ascii_lowercase().contains(&alb_q_norm)
                                        || a.artist.to_ascii_lowercase().contains(&alb_q_norm)
                                })
                                .cloned()
                                .collect()
                        };
                        rsx! {
                        div { class: "space-y-4",
                            div { class: "flex flex-wrap items-center justify-between gap-2.5",
                                div { class: "relative flex-1 min-w-[200px] max-w-sm",
                                    span { class: "pointer-events-none absolute left-3 top-1/2 -translate-y-1/2 text-beet-text-tertiary inline-flex",
                                        IconSearch { size: 14 }
                                    }
                                    input {
                                        r#type: "search",
                                        "data-search-input": "true",
                                        value: "{alb_q}",
                                        disabled: offline_only || !has_navidrome,
                                        placeholder: t.library_filter_albums_placeholder(),
                                        aria_label: t.library_filter_albums_aria(),
                                        class: "w-full min-h-[36px] py-1.5 pl-9 pr-9 rounded-[8px] bg-beet-surface border border-beet-border-subtle focus:border-beet-leaf-solid/60 focus:outline-none text-[13px] text-beet-text-primary placeholder:text-beet-text-tertiary disabled:opacity-40 transition-colors",
                                        oninput: move |evt| albums_filter.set(evt.value()),
                                    }
                                    if !alb_q.is_empty() {
                                        button {
                                            r#type: "button",
                                            aria_label: t.library_clear_album_filter(),
                                            class: "absolute right-1.5 top-1/2 -translate-y-1/2 w-7 h-7 rounded-[6px] inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface-high cursor-pointer",
                                            onclick: move |_| albums_filter.set(String::new()),
                                            IconX { size: 13 }
                                        }
                                    }
                                }
                                div { class: "relative flex-1 min-w-0",
                                    div {
                                        class: "flex items-center gap-2 overflow-x-auto no-scrollbar sm:flex-wrap py-0.5 pr-8 sm:pr-0",
                                        for sort in AlbumListSort::ALL {
                                            {
                                                let active = album_sort() == sort;
                                                let cls = if active {
                                                    "bg-beet-surface-highest border-beet-border-default text-beet-text-primary font-semibold"
                                                } else {
                                                    "bg-beet-surface border-beet-border-subtle text-beet-text-secondary hover:text-beet-text-primary font-medium"
                                                };
                                                rsx! {
                                                    button {
                                                        key: "alb-sort-{sort.as_subsonic_type()}",
                                                        r#type: "button",
                                                        disabled: offline_only,
                                                        class: "inline-flex items-center justify-center whitespace-nowrap shrink-0 min-h-[36px] py-1.5 px-3 rounded-full border text-[12px] disabled:opacity-40 disabled:cursor-not-allowed disabled:pointer-events-none transition-colors cursor-pointer {cls}",
                                                        onclick: move |_| {
                                                            if album_sort() != sort {
                                                                album_sort.set(sort);
                                                            } else if albums_error().is_some() {
                                                                if let Some(info) = studio.navidrome_info() {
                                                                    loaded_albums_key.set(Some((
                                                                        info.base_url.clone(),
                                                                        info.username.clone(),
                                                                        sort,
                                                                    )));
                                                                }
                                                                load_albums_page.call((sort, false));
                                                            }
                                                        },
                                                        "{album_sort_label(sort, t)}"
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    div {
                                        class: "pointer-events-none sm:hidden absolute inset-y-0 right-0 w-8 bg-gradient-to-l from-beet-canvas via-beet-canvas/80 to-transparent",
                                        aria_hidden: "true",
                                    }
                                }
                                if has_navidrome {
                                    button {
                                        r#type: "button",
                                        aria_label: t.library_refresh_albums(),
                                        title: t.library_refresh_albums(),
                                        disabled: albums_loading() || albums_loading_more() || offline_only,
                                        class: "inline-flex items-center justify-center gap-1.5 min-w-[36px] min-h-[36px] py-1.5 px-2.5 sm:px-3 shrink-0 rounded-full bg-beet-surface border border-beet-border-subtle hover:border-beet-border-default text-[12px] font-medium text-beet-text-secondary hover:text-beet-text-primary disabled:opacity-40 disabled:cursor-not-allowed disabled:pointer-events-none transition-colors cursor-pointer",
                                        onclick: move |_| {
                                            if let Some(info) = studio.navidrome_info() {
                                                loaded_albums_key.set(Some((
                                                    info.base_url.clone(),
                                                    info.username.clone(),
                                                    album_sort(),
                                                )));
                                            }
                                            load_albums_page.call((album_sort(), false));
                                        },
                                        IconRefreshCw {
                                            size: 13,
                                            class: if albums_loading() { "animate-spin motion-reduce:animate-none".to_string() } else { String::new() },
                                        }
                                        span { class: "hidden sm:inline", "{t.modal_refresh()}" }
                                    }
                                }
                            }

                            if (albums_loading() || albums_load_pending) && albums.is_empty() {
                                div { class: "py-10 flex items-center justify-center gap-2 text-beet-text-tertiary text-[13px]",
                                    IconLoader { size: 16 }
                                    span { "{t.library_loading_albums()}" }
                                }
                            } else if let Some(err) = albums_error() {
                                div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-6 text-center space-y-3",
                                    p { class: "text-[13px] text-beet-text-secondary",
                                        "{t.library_err_load_albums(&err)}"
                                    }
                                    button {
                                        r#type: "button",
                                        disabled: albums_loading() || offline_only,
                                        class: "inline-flex items-center justify-center gap-1.5 min-h-[36px] py-1.5 px-3.5 rounded-full bg-beet-surface-high border border-beet-border-default text-[12px] font-medium text-beet-text-primary hover:bg-beet-surface-highest disabled:opacity-50 disabled:cursor-not-allowed disabled:pointer-events-none transition-colors cursor-pointer",
                                        onclick: move |_| {
                                            if let Some(info) = studio.navidrome_info() {
                                                loaded_albums_key.set(Some((
                                                    info.base_url.clone(),
                                                    info.username.clone(),
                                                    album_sort(),
                                                )));
                                            }
                                            load_albums_page.call((album_sort(), false));
                                        },
                                        IconRefreshCw { size: 13 }
                                        span { "{t.modal_retry()}" }
                                    }
                                }
                            } else if albums.is_empty() {
                                div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-8 text-center space-y-4",
                                    p { class: "text-[13px] text-beet-text-secondary max-w-md mx-auto",
                                        "{empty_albums_message_localized(t, has_navidrome, offline_only, album_sort())}"
                                    }
                                    if has_navidrome
                                        && !offline_only
                                        && alb_q_norm.is_empty()
                                        && !matches!(
                                            album_sort(),
                                            AlbumListSort::Recent | AlbumListSort::Frequent
                                        )
                                    {
                                        LibraryEmptyActions {
                                            on_import_playlist: move |_| import_modal_open.set(true),
                                            on_import_disk: move |_| library_import_modal_open.set(true),
                                        }
                                    }
                                }
                            } else if filtered_albums.is_empty() {
                                div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-8 text-center text-[13px] text-beet-text-secondary",
                                    "{t.library_no_albums_match(alb_q.trim())}"
                                }
                            } else {
                                div { class: "grid grid-cols-2 sm:grid-cols-3 lg:grid-cols-4 gap-4",
                                    for alb in filtered_albums.iter() {
                                        {
                                            let aid_play = alb.id.clone();
                                            let name_play = alb.name.clone();
                                            let aid_mount = alb.id.clone();
                                            let aid_menu_btn = alb.id.clone();
                                            let aid_menu_key = alb.id.clone();
                                            let aid_menu_play = alb.id.clone();
                                            let name_menu_play = alb.name.clone();
                                            let aid_del = alb.id.clone();
                                            let name_del = alb.name.clone();
                                            let artist_del = alb.artist.clone();
                                            let is_menu_open = open_album_menu.read().as_deref() == Some(alb.id.as_str());
                                            let trigger_ref = album_menu_triggers.read().get(&alb.id).cloned();
                                            rsx! {
                                                article {
                                                    key: "lib-alb-{alb.id}",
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
                                                                play_album_now.call((aid_play.clone(), name_play.clone()));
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
                                                            p { class: "text-[12px] text-beet-text-secondary truncate", "{alb.artist}" }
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
                                                                            play_album_now.call((aid_menu_play.clone(), name_menu_play.clone()));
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
                                                                                name_del.clone(),
                                                                                artist_del.clone(),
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
                                if albums_has_more() {
                                    div { class: "flex justify-center pt-2",
                                        button {
                                            r#type: "button",
                                            disabled: albums_loading_more() || offline_only,
                                            class: "inline-flex items-center justify-center gap-1.5 min-h-[36px] py-1.5 px-5 rounded-full bg-beet-surface-high hover:bg-beet-surface-highest border border-beet-border-default text-[13px] font-medium text-beet-text-primary disabled:opacity-50 disabled:cursor-not-allowed disabled:pointer-events-none transition-colors cursor-pointer",
                                            onclick: move |_| load_albums_page.call((album_sort(), true)),
                                            if albums_loading_more() {
                                                IconLoader { size: 14 }
                                                span { "{t.modal_loading_more()}" }
                                            } else {
                                                span { "{t.library_load_more_albums()}" }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        }
                    },
                    LibraryTab::Artists => {
                        let art_q = artists_filter();
                        let art_q_norm = art_q.trim().to_ascii_lowercase();
                        let filtered_artists: Vec<_> = if art_q_norm.is_empty() {
                            artists.clone()
                        } else {
                            artists
                                .iter()
                                .filter(|a| a.name.to_ascii_lowercase().contains(&art_q_norm))
                                .cloned()
                                .collect()
                        };
                        rsx! {
                        div { class: "space-y-4",
                            div { class: "relative max-w-sm",
                                span { class: "pointer-events-none absolute left-3 top-1/2 -translate-y-1/2 text-beet-text-tertiary inline-flex",
                                    IconSearch { size: 14 }
                                }
                                input {
                                    r#type: "search",
                                    "data-search-input": "true",
                                    value: "{art_q}",
                                    disabled: offline_only || !has_navidrome,
                                    placeholder: t.library_filter_artists_placeholder(),
                                    aria_label: t.library_filter_artists_aria(),
                                    class: "w-full min-h-[36px] py-1.5 pl-9 pr-9 rounded-[8px] bg-beet-surface border border-beet-border-subtle focus:border-beet-leaf-solid/60 focus:outline-none text-[13px] text-beet-text-primary placeholder:text-beet-text-tertiary disabled:opacity-40 transition-colors",
                                    oninput: move |evt| artists_filter.set(evt.value()),
                                }
                                if !art_q.is_empty() {
                                    button {
                                        r#type: "button",
                                        aria_label: t.library_clear_artist_filter(),
                                        class: "absolute right-1.5 top-1/2 -translate-y-1/2 w-7 h-7 rounded-[6px] inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface-high cursor-pointer",
                                        onclick: move |_| artists_filter.set(String::new()),
                                        IconX { size: 13 }
                                    }
                                }
                            }
                            if (artists_loading() || artists_load_pending) && artists.is_empty() {
                                div { class: "py-10 flex items-center justify-center gap-2 text-beet-text-tertiary text-[13px]",
                                    IconLoader { size: 16 }
                                    span { "{t.library_loading_artists()}" }
                                }
                            } else if let Some(err) = artists_error() {
                                div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-6 text-center space-y-3",
                                    p { class: "text-[13px] text-beet-text-secondary", "{t.library_err_load_artists(&err)}" }
                                    button {
                                        r#type: "button",
                                        class: "inline-flex items-center justify-center gap-1.5 min-h-[36px] py-1.5 px-3.5 rounded-full bg-beet-surface-high border border-beet-border-default text-[12px] font-medium text-beet-text-primary cursor-pointer",
                                        onclick: move |_| load_artists.call(()),
                                        IconRefreshCw { size: 13 }
                                        span { "{t.modal_retry()}" }
                                    }
                                }
                            } else if artists.is_empty() {
                                div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-8 text-center space-y-4",
                                    p { class: "text-[13px] text-beet-text-secondary max-w-md mx-auto",
                                        "{empty_artists_message_localized(t, has_navidrome, offline_only)}"
                                    }
                                    if has_navidrome && !offline_only && art_q_norm.is_empty() {
                                        LibraryEmptyActions {
                                            on_import_playlist: move |_| import_modal_open.set(true),
                                            on_import_disk: move |_| library_import_modal_open.set(true),
                                        }
                                    }
                                }
                            } else if filtered_artists.is_empty() {
                                div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-8 text-center text-[13px] text-beet-text-secondary",
                                    "{t.library_no_artists_match(art_q.trim())}"
                                }
                            } else {
                                div { class: "grid grid-cols-2 sm:grid-cols-3 lg:grid-cols-4 gap-3.5",
                                    for art in filtered_artists.iter() {
                                        {
                                            let aid = art.id.clone();
                                            rsx! {
                                                button {
                                                    key: "lib-art-{art.id}",
                                                    r#type: "button",
                                                    class: "group flex items-center gap-3 p-3 rounded-[12px] bg-beet-surface hover:bg-beet-surface-high border border-beet-border-subtle hover:border-beet-border-default text-left transition-colors cursor-pointer min-w-0",
                                                    onclick: move |_| {
                                                        navigator.push(Route::ArtistDetailPage { id: aid.clone() });
                                                    },
                                                    div { class: "w-12 h-12 rounded-full overflow-hidden bg-beet-surface-low border border-beet-border-subtle shrink-0 flex items-center justify-center",
                                                        CoverImage {
                                                            src: art.cover_art_url.clone(),
                                                            alt: art.name.clone(),
                                                            kind: ArtFallbackKind::Artist,
                                                            icon_size: 20,
                                                            rounded_full: true,
                                                        }
                                                    }
                                                    div { class: "min-w-0 flex-1",
                                                        p { class: "text-[14px] font-semibold text-beet-text-primary group-hover:text-beet-leaf-text truncate transition-colors",
                                                            "{art.name}"
                                                        }
                                                        p { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary truncate",
                                                            "{t.library_album_count(u64::from(art.album_count))}"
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
                        LibrarySongsPanel {
                            list: tracks,
                            on_import_playlist: move |()| import_modal_open.set(true),
                            on_import_disk: move |()| library_import_modal_open.set(true),
                        }
                    },
                    LibraryTab::Starred => rsx! {
                        if !browse_loaded && starred.is_empty() {
                            {render_track_row_skeletons("star-skel", t.library_loading_starred_aria(), 6)}
                        } else if starred.is_empty() {
                            div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-8 text-center text-[13px] text-beet-text-secondary",
                                "{t.library_no_starred_yet()}"
                            }
                        } else {
                            div { class: "space-y-3",
                                div { class: "flex flex-wrap items-center justify-between gap-2",
                                    p { class: "tabular-nums-mono text-[12px] text-beet-text-tertiary",
                                        "{t.library_starred_track_count(starred.len() as u64)}"
                                    }
                                    div { class: "flex items-center gap-2",
                                        {
                                            let starred_play = starred.clone();
                                            let starred_shuf = starred.clone();
                                            rsx! {
                                                button {
                                                    r#type: "button",
                                                    class: "inline-flex items-center justify-center gap-1.5 min-h-[36px] py-1.5 px-3.5 rounded-full bg-beet-leaf-solid text-beet-leaf-ink hover:brightness-105 text-[12px] font-semibold transition-[filter] cursor-pointer",
                                                    onclick: move |_| {
                                                        player.play_all(starred_play.to_vec());
                                                    },
                                                    IconPlay { size: 13, filled: true }
                                                    span { "{t.share_play_all()}" }
                                                }
                                                button {
                                                    r#type: "button",
                                                    class: "inline-flex items-center justify-center gap-1.5 min-h-[36px] py-1.5 px-3.5 rounded-full bg-beet-surface border border-beet-border-default hover:bg-beet-surface-high text-[12px] font-medium text-beet-text-primary transition-colors cursor-pointer",
                                                    onclick: move |_| {
                                                        player.play_queue_shuffled(starred_shuf.to_vec());
                                                    },
                                                    IconShuffle { size: 13 }
                                                    span { "{t.player_shuffle()}" }
                                                }
                                            }
                                        }
                                    }
                                }
                                div { class: "space-y-1", role: "list", aria_label: t.library_starred_tracks_aria(),
                                for (idx, track) in starred.iter().take(starred_limit()).enumerate() {
                                    {
                                        let all = starred.clone();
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
                                        let state = if offline_only && !track.is_offline_cached {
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
                                                key: "lib-star-{track.id}",
                                                title: track.title.clone(),
                                                artist: track.artist.clone(),
                                                album: track.album.clone(),
                                                cover_art_url: track.cover_art_url.clone(),
                                                duration_secs: track.duration_secs,
                                                codec_badge: track.codec_badge.clone(),
                                                is_playing: player.is_track_playing(&track.id),
                                                state,
                                                on_play: move |_| player.play_queue(all.to_vec(), idx),
                                                on_play_next: move |_| {
                                                    player.enqueue_next(t_next.clone());
                                                },
                                                on_add_to_queue: move |_| {
                                                    player.enqueue_last(t_queue.clone());
                                                },
                                                on_add_to_playlist: move |_| {
                                                    studio.open_add_to_playlist(t_pl.title.clone(), vec![t_pl.id.clone()]);
                                                },
                                                on_artist_click: move |artist| studio.navigate_to_artist(navigator, artist),
                                                on_album_click: move |album| studio.navigate_to_album(navigator, album),
                                                on_star: move |next| studio.star_track(auth, player, t_star.clone(), next),
                                                on_rate: move |r| studio.rate_track(auth, player, t_rate.clone(), r),
                                                on_share: move |_| studio.open_share_track(&t_share),
                                                on_inspect: move |_| studio.inspect_track(auth, t_inspect.clone()),
                                                on_drop: on_drop_library,
                                            }
                                        }
                                    }
                                }
                                ui::TrackPageEnd { limit: starred_limit, total: starred.len(), page_size: TRACKS_PAGE_SIZE }
                                }
                            }
                        }
                    },
                    LibraryTab::Discovery => rsx! {
                        if !triage_loaded && triage.is_empty() {
                            {render_track_row_skeletons("lib-disc-skel", t.library_loading_discovery_aria(), 5)}
                        } else if triage.is_empty() {
                            div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-8 text-center text-[13px] text-beet-text-secondary",
                                "{t.library_no_pending_discovery()}"
                            }
                        } else {
                            div { class: "space-y-1", role: "list",
                                for dt in triage.iter() {
                                    {
                                        let track = studio.track_from_discovery(dt);
                                        let triage_for_row = triage.clone();
                                        let t_play = track.clone();
                                        let t_next = track.clone();
                                        let t_queue = track.clone();
                                        let t_pl = track.clone();
                                        let t_keep = track.clone();
                                        let t_drop = track.clone();
                                        let t_rate = track.clone();
                                        let t_inspect = track.clone();
                                        rsx! {
                                            TrackRow {
                                                key: "lib-disc-{dt.id}",
                                                title: track.title.clone(),
                                                artist: track.artist.clone(),
                                                album: track.album.clone(),
                                                cover_art_url: track.cover_art_url.clone(),
                                                is_playing: !track.id.is_empty() && player.is_track_playing(&track.id),
                                                state: TrackRowState::PendingDiscovery {
                                                    days_remaining: track.days_remaining,
                                                    reason_label: track.reason_label.clone(),
                                                    rating: track.rating,
                                                },
                                                on_play: move |_| {
                                                    studio.play_or_toggle_triage(
                                                        player,
                                                        &triage_for_row,
                                                        &t_play,
                                                        false,
                                                    )
                                                },
                                                on_play_next: move |_| {
                                                    player.enqueue_next(t_next.clone());
                                                },
                                                on_add_to_queue: move |_| {
                                                    player.enqueue_last(t_queue.clone());
                                                },
                                                on_add_to_playlist: move |_| {
                                                    studio.open_add_to_playlist(t_pl.title.clone(), vec![t_pl.id.clone()]);
                                                },
                                                on_artist_click: move |artist| studio.navigate_to_artist(navigator, artist),
                                                on_album_click: move |album| studio.navigate_to_album(navigator, album),
                                                on_keep: move |_| studio.keep_track(auth, player, t_keep.clone()),
                                                on_drop: move |_| studio.drop_track(auth, player, t_drop.clone()),
                                                on_rate: move |r| studio.rate_track(auth, player, t_rate.clone(), r),
                                                on_inspect: move |_| studio.inspect_track(auth, t_inspect.clone()),
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    },
                    LibraryTab::Care => rsx! {
                        LibraryCareStudio {
                            live_backfill: (studio.library_care_backfill)(),
                            on_backfill_update: Some(EventHandler::new(move |status| {
                                studio.library_care_backfill.set(status);
                            })),
                            on_open_retag: move |song_id: String| {
                                studio.retag_modal_song_id.set(Some(song_id));
                            },
                            on_navigate_route: Some(EventHandler::new(move |path: String| {
                                if let Ok(target) = path.parse::<Route>() {
                                    navigator.push(target);
                                }
                            })),
                            on_toast: Some(EventHandler::new(move |msg: String| {
                                studio.show_toast(msg);
                            })),
                            refresh_rev: (studio.library_rev)(),
                        }
                    },
                    LibraryTab::Stats => rsx! {
                        LibraryStatsPanel {}
                    },
                }
                }
            }

            if import_modal_open() {
                PlaylistImportModal {
                    on_close: move |_| import_modal_open.set(false),
                    on_imported: move |resp: shared::playlist_import::CommitPlaylistImportResponse| {
                        studio.show_toast(t.library_imported_playlist_toast(
                            &resp.playlist_name,
                            resp.already_in_library,
                            resp.queued_for_download,
                        ));
                        studio.refresh_playlists();
                    },
                    on_view_activity: Some(on_view_activity),
                }
            }

            LibraryImportModal {
                open: library_import_modal_open,
                on_started: move |_| {
                    navigator.push(Route::ActivityPage {
                        tab: Some("imports".to_string()),
                    });
                },
            }

            if let Some((pl_id, pl_name)) = delete_playlist_target.read().clone() {
                ConfirmModal {
                    message: t.library_confirm_delete_playlist(&pl_name),
                    confirm_label: if deleting_playlist() {
                        t.modal_deleting().to_string()
                    } else {
                        t.library_delete_playlist().to_string()
                    },
                    danger: true,
                    on_confirm: move |_| {
                        if *deleting_playlist.peek() {
                            return;
                        }
                        deleting_playlist.set(true);
                        let pid = pl_id.clone();
                        let pname = pl_name.clone();
                        spawn(async move {
                            match auth.call(api::delete_playlist(pid)).await {
                                Ok(()) => {
                                    delete_playlist_target.set(None);
                                    studio.refresh_playlists();
                                    studio.show_toast(t.library_deleted_playlist_toast(&pname));
                                }
                                Err(err) => {
                                    studio.show_toast(t.library_err_delete_playlist(
                                        friendly_error(&err),
                                    ));
                                }
                            }
                            deleting_playlist.set(false);
                        });
                    },
                    on_cancel: move |_| {
                        if !*deleting_playlist.peek() {
                            delete_playlist_target.set(None);
                        }
                    },
                }
            }
        }
    }
}

#[component]
pub(super) fn LibraryEmptyActions(
    on_import_playlist: EventHandler<()>,
    on_import_disk: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    rsx! {
        div { class: "flex flex-wrap items-center justify-center gap-2.5 pt-1 min-w-0",
            Link {
                to: Route::SearchPage {
                    query: SearchRouteQuery::default(),
                },
                class: "inline-flex items-center justify-center gap-1.5 min-h-[44px] sm:min-h-[36px] py-1.5 px-4 rounded-full border border-transparent bg-beet-leaf-solid text-beet-leaf-ink text-[13px] font-semibold hover:brightness-105 transition-[color,background-color,border-color,filter]",
                IconSearch { size: 14 }
                span { "{t.library_empty_cta_search()}" }
            }
            button {
                r#type: "button",
                class: "inline-flex items-center justify-center gap-1.5 min-h-[44px] sm:min-h-[36px] py-1.5 px-4 rounded-full bg-beet-surface-high border border-beet-border-default hover:bg-beet-surface-highest text-beet-text-primary text-[13px] font-medium transition-colors cursor-pointer",
                onclick: move |_| on_import_playlist.call(()),
                IconListMusic { size: 14 }
                span { "{t.library_empty_cta_import_playlist()}" }
            }
            button {
                r#type: "button",
                class: "inline-flex items-center justify-center gap-1.5 min-h-[44px] sm:min-h-[36px] py-1.5 px-4 rounded-full bg-beet-surface-high border border-beet-border-default hover:bg-beet-surface-highest text-beet-text-primary text-[13px] font-medium transition-colors cursor-pointer",
                onclick: move |_| on_import_disk.call(()),
                IconFolderInput { size: 14 }
                span { "{t.library_empty_cta_import_disk()}" }
            }
        }
    }
}

#[component]
fn PlaylistGridCard(
    playlist: SubsonicPlaylistSummary,
    #[props(default)] mix_slug: Option<String>,
    #[props(default)] is_active: bool,
    #[props(default)] preparing_label: Option<String>,
    #[props(default)] preparing_active: bool,
    #[props(default)] preparing_queued: bool,
    #[props(default)] menu_open: bool,
    #[props(default)] on_toggle_menu: Option<EventHandler<()>>,
    #[props(default)] on_close_menu: Option<EventHandler<()>>,
    on_open: EventHandler<String>,
    on_play: EventHandler<(String, String)>,
    #[props(default)] on_edit: Option<EventHandler<()>>,
    #[props(default)] on_delete: Option<EventHandler<()>>,
) -> Element {
    let t = use_i18n();
    let pid_open = playlist.id.clone();
    let pid_play = playlist.id.clone();
    let name_play = playlist.name.clone();
    let pid_menu_play = playlist.id.clone();
    let name_menu_play = playlist.name.clone();
    let category = playlist.category;
    let track_count_label = t.library_track_count_upper(u64::from(playlist.song_count));
    let cover_art_url = playlist.cover_art_url(300);
    let has_menu = on_toggle_menu.is_some() && (on_edit.is_some() || on_delete.is_some());
    let mut menu_trigger_el = use_signal(|| None::<MenuTriggerRef>);
    let clean_prep = preparing_label
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let is_empty_preparing = clean_prep.is_some() && playlist.song_count == 0;
    let card_state_cls = if is_empty_preparing {
        if preparing_active {
            "opacity-85 hover:opacity-100 border-beet-accent/40 hover:border-beet-accent/55"
        } else if preparing_queued {
            "opacity-85 hover:opacity-100 border-beet-accent/30 hover:border-beet-accent/45"
        } else {
            "opacity-80 hover:opacity-100 border-beet-border-default hover:border-beet-border-strong"
        }
    } else {
        "border-beet-border-subtle hover:border-beet-border-default"
    };
    let (prep_dot_cls, prep_text_cls, prep_badge_cls) = if preparing_active {
        (
            "bg-beet-accent animate-pulse motion-reduce:animate-none",
            "text-beet-accent-text",
            "bg-beet-accent-surface border-beet-accent/40 text-beet-accent-text",
        )
    } else if preparing_queued {
        (
            "bg-beet-accent",
            "text-beet-accent-text",
            "bg-beet-accent-surface border-beet-accent/30 text-beet-accent-text",
        )
    } else {
        (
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
        article {
            class: "group relative p-4 rounded-[12px] bg-beet-surface hover:bg-beet-surface-high border {card_state_cls} text-left transition-[background-color,border-color,opacity] flex items-center justify-between gap-3",
            div { class: "flex items-center gap-3 min-w-0",
                div { class: "w-11 h-11 rounded-[8px] overflow-hidden border border-beet-border-subtle flex items-center justify-center shrink-0",
                    PlaylistArtwork {
                        mix_slug,
                        cover_art_url,
                        alt: playlist.name.clone(),
                        svg_id_prefix: format!("lib-pl-{}", playlist.id),
                        icon_size: 19,
                        is_active,
                    }
                }
                div { class: "min-w-0 space-y-1",
                    button {
                        r#type: "button",
                        class: "block max-w-full text-left text-[14px] font-semibold text-beet-text-primary truncate rounded-[4px] cursor-pointer after:absolute after:inset-0 after:content-[''] after:rounded-[12px]",
                        onclick: move |_| on_open.call(pid_open.clone()),
                        "{playlist.name}"
                    }
                    div { class: "flex items-center gap-1.5 flex-wrap min-w-0",
                        if let Some(ref prep) = clean_prep {
                            if playlist.song_count == 0 {
                                span { class: "inline-flex items-center gap-1.5 min-w-0 max-w-full tabular-nums-mono text-[11px] font-semibold {prep_text_cls}",
                                    span { class: "w-1.5 h-1.5 rounded-full {prep_dot_cls} shrink-0" }
                                    span { class: "truncate", "{prep}" }
                                }
                            } else {
                                span { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary",
                                    "{track_count_label}"
                                }
                                span { class: "inline-flex items-center gap-1 min-w-0 max-w-full px-1.5 py-0.5 rounded border {prep_badge_cls} tabular-nums-mono text-[10px] font-semibold",
                                    span { class: "w-1.5 h-1.5 rounded-full {prep_dot_cls} shrink-0" }
                                    span { class: "truncate", "{prep}" }
                                }
                            }
                        } else {
                            span { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary",
                                "{track_count_label}"
                            }
                        }
                        if let Some(tag) = category.badge_label_localized(t) {
                            span { class: "px-1.5 py-0.5 rounded border tabular-nums-mono text-[10px] font-semibold tracking-wider {tag_cls}",
                                "{tag}"
                            }
                        }
                    }
                }
            }
            div { class: "flex items-center gap-1 shrink-0",
                if !is_empty_preparing {
                    button {
                        r#type: "button",
                        aria_label: t.player_play_track_aria(&playlist.name),
                        title: t.player_play_track_aria(&playlist.name),
                        class: "relative z-10 hidden [@media(hover:hover)]:md:flex min-w-[36px] min-h-[36px] w-[36px] h-[36px] rounded-full bg-beet-leaf-solid text-beet-leaf-ink items-center justify-center opacity-0 group-hover:opacity-100 focus-visible:opacity-100 hover:scale-105 transition-[opacity,transform] shrink-0 cursor-pointer",
                        onclick: move |_| {
                            on_play.call((pid_play.clone(), name_play.clone()));
                        },
                        IconPlay { size: 13, filled: true, class: "ml-0.5".to_string() }
                    }
                }
                if has_menu {
                    div { class: "relative",
                        button {
                            r#type: "button",
                            aria_haspopup: "menu",
                            aria_expanded: if menu_open { "true" } else { "false" },
                            aria_label: t.track_row_actions_for(&playlist.name),
                            title: t.track_row_actions_for(&playlist.name),
                            class: "relative z-10 min-w-[32px] min-h-[32px] w-[32px] h-[32px] rounded-[8px] inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface-highest transition-colors cursor-pointer",
                            onmounted: move |evt| menu_trigger_el.set(Some(MenuTriggerRef(evt.data()))),
                            onkeydown: move |evt: KeyboardEvent| {
                                if evt.key() == Key::ArrowDown && !menu_open {
                                    evt.prevent_default();
                                    if let Some(cb) = on_toggle_menu {
                                        cb.call(());
                                    }
                                } else if evt.key() == Key::Escape && menu_open {
                                    evt.prevent_default();
                                    if let Some(cb) = on_close_menu {
                                        cb.call(());
                                    }
                                    restore_focus_to_trigger(menu_trigger_el.read().clone());
                                }
                            },
                            onclick: move |_| {
                                if let Some(cb) = on_toggle_menu {
                                    cb.call(());
                                }
                            },
                            IconMoreHorizontal { size: 16 }
                        }
                        if menu_open {
                            StudioMenu {
                                aria_label: t.library_options_for(&playlist.name),
                                popover_class: "absolute right-0 top-full mt-1 z-50 w-48".to_string(),
                                trigger_el: menu_trigger_el.read().clone(),
                                on_close: move |_| {
                                    if let Some(cb) = on_close_menu {
                                        cb.call(());
                                    }
                                },
                                button {
                                    r#type: "button",
                                    role: "menuitem",
                                    class: "w-full flex items-center gap-2.5 px-2.5 py-2 rounded-[8px] min-h-[38px] text-[13px] text-beet-text-primary hover:bg-beet-surface-highest text-left cursor-pointer transition-colors",
                                    onclick: move |_| {
                                        if let Some(cb) = on_close_menu {
                                            cb.call(());
                                        }
                                        on_play.call((pid_menu_play.clone(), name_menu_play.clone()));
                                    },
                                    IconPlay { size: 14, class: "text-beet-text-secondary".to_string() }
                                    span { "{t.library_play_playlist()}" }
                                }
                                if let Some(edit_cb) = on_edit {
                                    button {
                                        r#type: "button",
                                        role: "menuitem",
                                        class: "w-full flex items-center gap-2.5 px-2.5 py-2 rounded-[8px] min-h-[38px] text-[13px] text-beet-text-primary hover:bg-beet-surface-highest text-left cursor-pointer transition-colors",
                                        onclick: move |_| {
                                            if let Some(cb) = on_close_menu {
                                                cb.call(());
                                            }
                                            edit_cb.call(());
                                        },
                                        IconPencil { size: 14, class: "text-beet-text-secondary".to_string() }
                                        span { "{t.library_rename_edit()}" }
                                    }
                                }
                                if let Some(del_cb) = on_delete {
                                    div { class: "my-1 border-t border-beet-border-subtle" }
                                    button {
                                        r#type: "button",
                                        role: "menuitem",
                                        class: "w-full flex items-center gap-2.5 px-2.5 py-2 rounded-[8px] min-h-[38px] text-[13px] text-beet-crimson-text hover:bg-beet-crimson-surface text-left cursor-pointer transition-colors",
                                        onclick: move |_| {
                                            if let Some(cb) = on_close_menu {
                                                cb.call(());
                                            }
                                            del_cb.call(());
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
    }
}

#[component]
fn LibraryStatsPanel() -> Element {
    let t = use_i18n();
    let auth = use_auth();
    let player = use_player();
    let mut studio = use_studio();

    let mut refreshing = use_signal(|| false);
    let mut stats_state: Signal<Option<Result<LibraryStats, String>>> = use_signal(|| None);

    let fetch_stats = use_callback(move |()| {
        refreshing.set(true);
        spawn(async move {
            let res = auth
                .call(api::get_library_stats())
                .await
                .map_err(|e| friendly_error(&e));
            stats_state.set(Some(res));
            refreshing.set(false);
        });
    });

    let mut last_stats_rev = use_signal(|| *studio.library_rev.peek());
    let mut stats_req_id = use_signal(|| 0u64);
    use_effect(move || {
        if stats_state.peek().is_none() {
            fetch_stats.call(());
        }
    });

    use_effect(move || {
        let rev = (studio.library_rev)();
        if *last_stats_rev.peek() == rev || stats_state.peek().is_none() {
            return;
        }
        last_stats_rev.set(rev);
        let req_id = stats_req_id.peek().wrapping_add(1);
        stats_req_id.set(req_id);
        spawn(async move {
            if let Ok(fresh) = auth.call(api::get_library_stats()).await {
                if *stats_req_id.peek() != req_id {
                    return;
                }
                let unchanged = matches!(
                    stats_state.peek().as_ref(),
                    Some(Ok(existing)) if existing == &fresh
                );
                if !unchanged {
                    stats_state.set(Some(Ok(fresh)));
                }
            }
        });
    });

    let on_play_track = use_callback(move |clicked: TopPlayedTrack| {
        if player.offline_only() {
            studio.show_toast(t.library_offline_remote_playback());
            return;
        }
        let nav = studio.navidrome_info();
        let top_tracks: Vec<TopPlayedTrack> = stats_state
            .peek()
            .as_ref()
            .and_then(|res| res.as_ref().ok())
            .map(|s| s.top_played_tracks.clone())
            .unwrap_or_else(|| vec![clicked.clone()]);

        let start_idx = top_tracks
            .iter()
            .position(|t| t.song_id == clicked.song_id)
            .unwrap_or(0);

        let queue: Vec<PlayerTrack> = top_tracks
            .into_iter()
            .map(|t| {
                let cover = nav
                    .as_ref()
                    .map(|_| web_cover_art_url(&t.song_id, 256));
                let mut track = PlayerTrack {
                    id: t.song_id.clone(),
                    title: t.title,
                    artist: t.artist,
                    album: (!t.album.is_empty()).then_some(t.album),
                    cover_art_url: cover,
                    cover_art_id: Some(t.song_id),
                    duration_secs: t.duration,
                    rating: t.rating.unwrap_or(0).min(5),
                    suffix: t.suffix,
                    content_type: t.content_type,
                    ..Default::default()
                };
                studio.apply_curation_overrides(&mut track);
                track
            })
            .collect();

        if !queue.is_empty() {
            player.play_queue(queue, start_idx);
        }
    });

    let culture = studio.culture_profile.read().clone();
    let pending_triage = studio.visible_triage_tracks().len();
    let binding = stats_state.read();

    match &*binding {
        Some(Ok(stats)) => rsx! {
            StatsOverview {
                stats: stats.clone(),
                culture: Some(culture),
                pending_triage: Some(pending_triage),
                on_play_track,
                on_refresh: move |_| fetch_stats.call(()),
                refreshing: refreshing(),
            }
        },
        Some(Err(err)) => rsx! {
            div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-6 text-center space-y-3",
                p { class: "text-[13px] text-beet-text-secondary",
                    "{t.library_err_load_stats(&err)}"
                }
                button {
                    r#type: "button",
                    disabled: refreshing(),
                    class: "inline-flex items-center justify-center gap-1.5 min-h-[36px] py-1.5 px-3.5 rounded-full bg-beet-surface-high border border-beet-border-default text-[12px] font-medium text-beet-text-primary hover:bg-beet-surface-highest disabled:opacity-50 disabled:cursor-not-allowed disabled:pointer-events-none transition-colors cursor-pointer",
                    onclick: move |_| fetch_stats.call(()),
                    IconRefreshCw {
                        size: 13,
                        class: if refreshing() { "animate-spin motion-reduce:animate-none".to_string() } else { String::new() },
                    }
                    span { if refreshing() { "{t.modal_retrying()}" } else { "{t.modal_retry()}" } }
                }
            }
        },
        None => rsx! {
            div { class: "py-10 flex items-center justify-center gap-2 text-beet-text-tertiary text-[13px]",
                IconLoader { size: 16 }
                span { "{t.library_loading_stats()}" }
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn album(id: &str, name: &str) -> SubsonicAlbumSummary {
        SubsonicAlbumSummary {
            id: id.to_string(),
            name: name.to_string(),
            artist: "Artist".to_string(),
            song_count: 10,
            year: Some(2024),
            cover_art_url: None,
        }
    }

    #[test]
    fn merge_album_page_deduplicates_and_tracks_pagination() {
        let mut albums = Vec::new();
        let page1 = vec![album("a1", "Alpha"), album("a2", "Beta")];
        let (next, has_more) = merge_album_page(&mut albums, page1, 0, 2);
        assert_eq!(next, 2);
        assert!(has_more);
        assert_eq!(albums.len(), 2);

        // Overlapping duplicate from offset shift still advances offset by raw page size
        let page2 = vec![album("a2", "Beta"), album("a3", "Gamma")];
        let (next, has_more) = merge_album_page(&mut albums, page2, next, 2);
        assert_eq!(next, 4);
        assert!(has_more);
        assert_eq!(
            albums.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(),
            vec!["a1", "a2", "a3"]
        );

        // Short page terminates pagination
        let page3 = vec![album("a4", "Delta")];
        let (next, has_more) = merge_album_page(&mut albums, page3, next, 2);
        assert_eq!(next, 5);
        assert!(!has_more);
        assert_eq!(albums.len(), 4);
    }

    #[test]
    fn albums_badge_text_formats_counts_and_more_indicator() {
        assert_eq!(albums_badge_text(0, false), None);
        assert_eq!(albums_badge_text(11, false), Some("11".to_string()));
        assert_eq!(albums_badge_text(200, true), Some("200+".to_string()));
    }

    #[test]
    fn empty_albums_message_guides_user_when_recent_is_empty() {
        assert!(empty_albums_message(true, true, AlbumListSort::AlphabeticalByName)
            .contains("Offline Only"));
        assert!(empty_albums_message(false, false, AlbumListSort::AlphabeticalByName)
            .contains("Connect Navidrome"));
        assert!(empty_albums_message(true, false, AlbumListSort::Recent).contains("A-Z"));
        assert!(empty_albums_message(true, false, AlbumListSort::AlphabeticalByName)
            .contains("No albums found"));
    }

    #[test]
    fn format_count_and_tracks_summary_format_correctly() {
        assert_eq!(format_count(0), "0");
        assert_eq!(format_count(42), "42");
        assert_eq!(format_count(1444), "1,444");
        assert_eq!(format_count(1_234_567), "1,234,567");
        assert_eq!(tracks_badge_text(Locale::En, None), None);
        assert_eq!(tracks_badge_text(Locale::En, Some(0)), None);
        assert_eq!(tracks_badge_text(Locale::En, Some(1444)), Some("1,444".to_string()));
    }

    #[test]
    fn empty_playlists_and_artists_messages_handle_connection_states() {
        let t = Translator::new(Locale::En);
        assert!(empty_playlists_message_localized(t, true, false).contains("No playlists yet"));
        assert!(empty_playlists_message_localized(t, false, false).contains("Connect Navidrome"));
        assert!(empty_playlists_message_localized(t, true, true).contains("Offline Only"));
        assert!(empty_playlists_message_localized(t, false, true).contains("Offline Only"));

        assert!(empty_artists_message_localized(t, false, false).contains("Connect Navidrome"));
        assert!(empty_artists_message_localized(t, true, false).contains("No artists found"));
        assert!(empty_artists_message_localized(t, true, true).contains("No artists found"));
    }
}
