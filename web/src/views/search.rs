//! Unified Single-Box Studio Search: live local library & discovery matches
//! alongside Deezer + MusicBrainz unified catalog search, normalized local-vs-remote
//! deduplication, inline artist discographies, expandable album tracklists, 1-tap
//! `Acquire & Play`, auto-download across all enabled backends, and a parallel
//! multi-backend manual source picker (`Download Options`).

use std::collections::{HashMap, HashSet};
use std::fmt::{self, Display, Formatter};

use api::models::folder::Folder;
use dioxus::dioxus_core::Task;
use dioxus::logger::tracing::info;
use dioxus::prelude::*;
use shared::backends::BackendMeta;
use shared::client::NavidromeSessionInfo;
use shared::download::{
    AcquireAndPlayRequest, AutoDownloadEvent, DirectSearchScope, DownloadProgress, DownloadQuery,
    DownloadState, DownloadableItem,
};
use shared::metadata::{
    AlbumEdition, ArtistCatalog, CatalogAlbum, CatalogAlbumDetail, CatalogArtist, CatalogProvider,
    CatalogTrack, UnifiedCatalogSearch,
};
use shared::recommendation::ContextualMixKind;
use shared::search_norm::{
    album_dedup_key, base_song_title_key, canonical_artist_key, classify_track_variant,
    fold_search_text, track_dedup_key, TrackVariantKind,
};
use ui::{
    common_album_title, format_mix_title, friendly_error, restore_focus_to_trigger,
    run_multi_backend_source_search, submit_multi_backend_download, use_player, use_system_health,
    AcquireStageBadge, ArtFallbackKind, AutoDownloadSignal, CoverImage, DownloadIcon,
    DownloadResults, DownloadRowState, FallbackToast, FallbackToastData, IconCheck,
    IconChevronLeft, IconDisc3, IconDownload, IconLoader, IconMoreHorizontal, IconMusic, IconPlay,
    IconRefreshCw, IconSearch, IconSlidersHorizontal, IconSparkles, IconWifiOff, IconX,
    MenuTriggerRef, PlayerTrack, SearchPrefill, SearchReset, SourceChoices, StudioMenu,
    SystemStatus, TrackIndex, TrackRow, TrackRowState,
};

use crate::auth::use_auth;
use crate::navidrome_web::{
    fetch_album_tracks, search_navidrome, NavidromeSearchHits, SubsonicAlbumSummary,
};
use crate::web_player::{acquire_key, use_studio, AcquireTrackState, ManualChoiceModalState};
use crate::Route;

const LOCAL_DEBOUNCE_MS: u32 = 120;
const REMOTE_DEBOUNCE_MS: u32 = 250;
const REMOTE_SEARCH_TIMEOUT_MS: u32 = 12_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SearchFilter {
    All,
    Tracks,
    Albums,
    Artists,
}

impl SearchFilter {
    fn as_slug(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Tracks => "tracks",
            Self::Albums => "albums",
            Self::Artists => "artists",
        }
    }

    fn from_slug(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "all" => Some(Self::All),
            "tracks" => Some(Self::Tracks),
            "albums" => Some(Self::Albums),
            "artists" => Some(Self::Artists),
            _ => None,
        }
    }

    fn shows_tracks(self) -> bool {
        matches!(self, Self::All | Self::Tracks)
    }

    fn shows_albums(self) -> bool {
        matches!(self, Self::All | Self::Albums)
    }

    fn shows_artists(self) -> bool {
        matches!(self, Self::All | Self::Artists)
    }
}

/// Safe URL query struct for `#[route("/search?:..query")]`.
///
/// Dioxus 0.7's router runs `percent_decode_str` across the whole query string before handing
/// it to `From<&str>`. `Display` emits short fixed-enum keys first (`tab`, `mode`, `scope`) and
/// percent-encodes `q` strictly (so Dioxus's single decode yields intact text even when `q`
/// contains `&`, `=`, `+`, `?`, `#`, `%`, or Unicode). `From<&str>` also recognizes trailing
/// known keys so externally formatted URLs like `/search?q=Simon+%26+Garfunkel&tab=tracks`
/// parse cleanly without truncating at `&`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SearchRouteQuery {
    pub q: Option<String>,
    pub tab: Option<String>,
    pub mode: Option<String>,
    pub scope: Option<String>,
}

impl SearchRouteQuery {
    pub fn with_query(q: impl Into<String>) -> Self {
        let trimmed = q.into().trim().to_string();
        Self {
            q: (!trimmed.is_empty()).then_some(trimmed),
            ..Self::default()
        }
    }

    fn is_valid_tab(v: &str) -> bool {
        matches!(v, "all" | "tracks" | "albums" | "artists" | "playlists")
    }

    fn is_valid_mode(v: &str) -> bool {
        matches!(v, "catalog" | "direct")
    }

    fn is_valid_scope(v: &str) -> bool {
        matches!(v, "folders" | "files" | "all" | "library" | "catalog")
    }

    fn encode_component(raw: &str) -> String {
        let mut out = String::with_capacity(raw.len());
        for b in raw.as_bytes() {
            if b.is_ascii_alphanumeric() || matches!(*b, b'-' | b'.' | b'_' | b'~') {
                out.push(*b as char);
            } else {
                out.push_str(&format!("%{b:02X}"));
            }
        }
        out
    }

    fn normalize_external_plus_spaces(raw: &str) -> String {
        // External form-urlencoded queries (e.g. `Simon+&+Garfunkel`) use `+` as a space
        // separator without literal spaces. Preserve intentional `+` like `"AC/DC + Friends"`
        // (which contains spaces) or `"C++"` (adjacent `+`).
        if raw.contains(' ') || !raw.contains('+') {
            return raw.to_string();
        }
        let bytes = raw.as_bytes();
        let mut out = String::with_capacity(raw.len());
        let chars: Vec<(usize, char)> = raw.char_indices().collect();
        for (i, &(byte_idx, ch)) in chars.iter().enumerate() {
            if ch == '+' {
                let prev_plus = i > 0 && chars[i - 1].1 == '+';
                let next_plus = i + 1 < chars.len() && chars[i + 1].1 == '+';
                let at_edge = byte_idx == 0 || byte_idx + 1 == bytes.len();
                if !prev_plus && !next_plus && !at_edge {
                    out.push(' ');
                    continue;
                }
            }
            out.push(ch);
        }
        out
    }
}

impl From<&str> for SearchRouteQuery {
    fn from(decoded_query: &str) -> Self {
        let mut out = Self::default();
        if decoded_query.trim().is_empty() {
            return out;
        }
        let mut q_parts: Vec<&str> = Vec::new();
        let mut in_q = false;

        for seg in decoded_query.split('&') {
            if let Some(v) = seg.strip_prefix("tab=").filter(|v| Self::is_valid_tab(v)) {
                out.tab = Some(v.to_string());
                in_q = false;
                continue;
            }
            if let Some(v) = seg.strip_prefix("mode=").filter(|v| Self::is_valid_mode(v)) {
                out.mode = Some(v.to_string());
                in_q = false;
                continue;
            }
            if let Some(v) = seg
                .strip_prefix("scope=")
                .filter(|v| Self::is_valid_scope(v))
            {
                out.scope = Some(v.to_string());
                in_q = false;
                continue;
            }
            if let Some(rest) = seg.strip_prefix("q=") {
                q_parts.push(rest);
                in_q = true;
            } else if in_q {
                q_parts.push(seg);
            }
        }

        if !q_parts.is_empty() {
            let joined = q_parts.join("&");
            let normalized = Self::normalize_external_plus_spaces(&joined);
            let trimmed = normalized.trim().to_string();
            if !trimmed.is_empty() {
                out.q = Some(trimmed);
            }
        }
        out
    }
}

impl Display for SearchRouteQuery {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let mut first = true;
        let mut push_pair = |k: &str, v: &str, f: &mut Formatter<'_>| -> fmt::Result {
            if !first {
                f.write_str("&")?;
            }
            first = false;
            write!(f, "{k}={v}")
        };
        if let Some(tab) = self.tab.as_deref().filter(|t| !t.is_empty() && *t != "all") {
            push_pair("tab", tab, f)?;
        }
        if let Some(mode) = self
            .mode
            .as_deref()
            .filter(|m| !m.is_empty() && *m != "catalog")
        {
            push_pair("mode", mode, f)?;
        }
        if let Some(scope) = self
            .scope
            .as_deref()
            .filter(|s| !s.is_empty() && *s != "folders")
        {
            push_pair("scope", scope, f)?;
        }
        if let Some(q) = self.q.as_deref().map(str::trim).filter(|q| !q.is_empty()) {
            let encoded = Self::encode_component(q);
            push_pair("q", &encoded, f)?;
        }
        Ok(())
    }
}

/// Derives persistent download state for a catalog track from both local search state and
/// `studio.downloads`, so returning to `/search?q=...` still reflects active/completed items.
fn resolve_catalog_track_download_state(
    local_state: DownloadRowState,
    folder_missing: bool,
    downloads: &HashMap<String, DownloadProgress>,
    artist: &str,
    title: &str,
) -> DownloadRowState {
    if folder_missing {
        return DownloadRowState::Disabled;
    }
    if !matches!(local_state, DownloadRowState::Idle) {
        return local_state;
    }
    let norm_title = fold_search_text(title);
    let norm_artist = fold_search_text(artist);
    if norm_title.is_empty() {
        return local_state;
    }
    let mut saw_done = false;
    for dl in downloads.values() {
        let haystack = fold_search_text(&dl.item);
        if !haystack.contains(&norm_title) {
            continue;
        }
        if !norm_artist.is_empty() && !haystack.contains(&norm_artist) {
            continue;
        }
        match dl.state {
            DownloadState::Queued
            | DownloadState::InProgress
            | DownloadState::Completed
            | DownloadState::ImportQueued(_)
            | DownloadState::Importing => return DownloadRowState::Downloading,
            DownloadState::Imported => saw_done = true,
            _ => {}
        }
    }
    if saw_done {
        DownloadRowState::Done
    } else {
        local_state
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct QueuedDownloadNotice {
    message: String,
    detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
struct AutoDownloadFailureNotice {
    item_label: String,
    message: String,
    query: DownloadQuery,
}

#[derive(Debug, Clone, PartialEq)]
struct EditionsModalState {
    album_id: String,
    title: String,
    artist: String,
    return_to_artist: Option<(String, String)>,
    loading: bool,
    editions: Vec<AlbumEdition>,
    error: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
enum ActiveDetail {
    CatalogArtist {
        loading: bool,
        artist_name: String,
        catalog: Option<ArtistCatalog>,
        error: Option<String>,
    },
    CatalogAlbum {
        album_id: String,
        title: String,
        artist: String,
        loading: bool,
        detail: Option<CatalogAlbumDetail>,
        error: Option<String>,
        return_to_artist: Option<(String, String)>,
    },
}

#[derive(Clone, PartialEq)]
struct LibraryLookup {
    query: String,
    session: NavidromeSessionInfo,
}

impl LibraryLookup {
    fn current(
        query: &str,
        has_searched: bool,
        direct: bool,
        offline: bool,
        session: Option<NavidromeSessionInfo>,
    ) -> Option<Self> {
        let query = query.trim();
        if !has_searched || direct || offline || query.is_empty() {
            return None;
        }
        Some(Self {
            query: query.to_owned(),
            session: session?,
        })
    }

    // Resources retain their previous value while refreshing. A different
    // query or library must never contribute to the current ownership index.
    fn matching_hits(
        &self,
        result: Option<&(Self, NavidromeSearchHits)>,
    ) -> Option<NavidromeSearchHits> {
        result
            .filter(|(lookup, _)| lookup == self)
            .map(|(_, hits)| hits.clone())
    }
}

/// A dismissed panel must reject both successful and failed late responses.
#[derive(Clone, Copy)]
struct DetailRequests(Signal<u64>);

impl DetailRequests {
    fn begin(mut self) -> u64 {
        let next = self.0.peek().wrapping_add(1);
        self.0.set(next);
        next
    }

    fn accept<T>(self, id: u64, response: T) -> Option<T> {
        (*self.0.peek() == id).then_some(response)
    }

    fn dismiss<T: 'static>(self, mut panel: Signal<Option<T>>) {
        self.begin();
        if panel.peek().is_some() {
            panel.set(None);
        }
    }
}

/// Normalized index of locally owned tracks (Navidrome hits + visible triage tracks)
/// used to hide duplicate studio recordings from the remote catalog section while
/// keeping explicit non-studio variants (Live, Remix, Acoustic, Demo, etc.).
#[derive(Debug, Default)]
struct LocalTrackIndex {
    exact_keys: HashSet<(String, String)>,
    studio_base_keys: HashSet<(String, String)>,
}

impl LocalTrackIndex {
    fn insert(&mut self, artist: &str, title: &str, album: Option<&str>) {
        self.exact_keys.insert(track_dedup_key(artist, title));
        if classify_track_variant(artist, title, album, None, false) == TrackVariantKind::Studio {
            self.studio_base_keys
                .insert((canonical_artist_key(artist), base_song_title_key(title)));
        }
    }

    fn matches_remote(&self, track: &CatalogTrack) -> bool {
        let exact = track_dedup_key(&track.artist, &track.title);
        if self.exact_keys.contains(&exact) {
            return true;
        }
        let is_studio = track.variant_label.is_none()
            && classify_track_variant(
                &track.artist,
                &track.title,
                track.album_title.as_deref(),
                None,
                false,
            ) == TrackVariantKind::Studio;
        if is_studio {
            let base = (
                canonical_artist_key(&track.artist),
                base_song_title_key(&track.title),
            );
            if self.studio_base_keys.contains(&base) {
                return true;
            }
        }
        false
    }
}

fn build_local_album_index(albums: &[SubsonicAlbumSummary]) -> HashSet<(String, String)> {
    albums
        .iter()
        .map(|a| album_dedup_key(&a.artist, &a.name))
        .collect()
}

fn is_remote_album_owned(
    album: &CatalogAlbum,
    local_album_keys: &HashSet<(String, String)>,
) -> bool {
    local_album_keys.contains(&album_dedup_key(&album.artist, &album.title))
}

fn matches_triage_query(query: &str, artist: &str, title: &str, album: &str) -> bool {
    let folded_query = fold_search_text(query);
    let tokens: Vec<&str> = folded_query.split_whitespace().collect();
    if tokens.is_empty() {
        return false;
    }
    let haystack = format!(
        "{} {} {}",
        fold_search_text(artist),
        fold_search_text(title),
        fold_search_text(album)
    );
    tokens.iter().all(|tok| haystack.contains(tok))
}

fn combine_prefill_query(artist: &str, query: &str) -> String {
    let a = artist.trim();
    let q = query.trim();
    match (a.is_empty(), q.is_empty()) {
        (true, true) => String::new(),
        (false, true) => a.to_string(),
        (true, false) => q.to_string(),
        (false, false) => format!("{a} {q}"),
    }
}

fn artist_initials(name: &str) -> String {
    let words: Vec<&str> = name.split_whitespace().filter(|w| !w.is_empty()).collect();
    match words.as_slice() {
        [] => "?".to_string(),
        [single] => single
            .chars()
            .next()
            .map(|c| c.to_uppercase().to_string())
            .unwrap_or_else(|| "?".to_string()),
        [first, second, ..] => {
            let a = first
                .chars()
                .next()
                .map(|c| c.to_uppercase().to_string())
                .unwrap_or_default();
            let b = second
                .chars()
                .next()
                .map(|c| c.to_uppercase().to_string())
                .unwrap_or_default();
            format!("{a}{b}")
        }
    }
}

fn format_fan_count(fans: u64) -> String {
    if fans >= 1_000_000 {
        format!("{:.1}M fans", fans as f64 / 1_000_000.0)
    } else if fans >= 1_000 {
        format!("{:.1}K fans", fans as f64 / 1_000.0)
    } else if fans == 1 {
        "1 fan".to_string()
    } else {
        format!("{fans} fans")
    }
}

fn format_catalog_duration(duration: Option<&str>, duration_secs: Option<u32>) -> Option<String> {
    if let Some(d) = duration.map(str::trim).filter(|s| !s.is_empty()) {
        return Some(d.to_string());
    }
    duration_secs
        .filter(|&s| s > 0)
        .map(|s| format!("{}:{:02}", s / 60, s % 60))
}

fn catalog_album_facts(album: &CatalogAlbum) -> Option<String> {
    let year: Option<String> = album
        .first_release_date
        .as_deref()
        .or(album.release_date.as_deref())
        .map(|d| d.trim().chars().take(4).collect::<String>())
        .filter(|y| y.len() == 4 && y.chars().all(|c| c.is_ascii_digit()));
    let mut parts: Vec<String> = Vec::new();
    if let Some(y) = year {
        parts.push(y);
    }
    if let Some(types) = &album.release_types {
        for ty in types {
            let trimmed = ty.trim();
            if !trimmed.is_empty() && !parts.iter().any(|p| p.eq_ignore_ascii_case(trimmed)) {
                parts.push(trimmed.to_string());
            }
        }
    }
    if let Some(count) = album.track_count.filter(|&c| c > 0) {
        parts.push(if count == 1 {
            "1 track".to_string()
        } else {
            format!("{count} tracks")
        });
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

fn parse_duration_secs(raw: Option<&str>) -> Option<u32> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(secs) = trimmed.parse::<u32>() {
        return Some(secs);
    }
    let parts: Vec<&str> = trimmed.split(':').collect();
    match parts.as_slice() {
        [m, s] => Some(m.parse::<u32>().ok()? * 60 + s.parse::<u32>().ok()?),
        [h, m, s] => Some(
            h.parse::<u32>().ok()? * 3600 + m.parse::<u32>().ok()? * 60 + s.parse::<u32>().ok()?,
        ),
        _ => None,
    }
}

async fn sleep_ms(ms: u32) {
    #[cfg(feature = "web")]
    {
        gloo_timers::future::TimeoutFuture::new(ms).await;
    }
    #[cfg(not(feature = "web"))]
    {
        let _ = ms;
    }
}

#[component]
pub fn SearchPage(#[props(default)] query: SearchRouteQuery) -> Element {
    let auth = use_auth();
    let player = use_player();
    let mut studio = use_studio();
    let system_health = use_system_health();
    let nav = use_navigator();
    let search_reset = try_use_context::<SearchReset>();
    let search_prefill = try_use_context::<SearchPrefill>();
    let auto_dl = try_use_context::<AutoDownloadSignal>();

    let initial_q = query.q.clone().unwrap_or_default();
    let initial_tab = query
        .tab
        .as_deref()
        .and_then(SearchFilter::from_slug)
        .unwrap_or(SearchFilter::All);
    let initial_direct = query.mode.as_deref() == Some("direct");
    let initial_scope = if query.scope.as_deref() == Some("files") {
        DirectSearchScope::Files
    } else {
        DirectSearchScope::Folders
    };

    let mut search = use_signal(move || initial_q);
    let mut filter_tab = use_signal(move || initial_tab);
    let mut has_searched = use_signal(|| false);

    let mut remote_req_id = use_signal(|| 0u64);
    let detail_requests = DetailRequests(use_signal(|| 0u64));
    let mut remote_debounce = use_signal(|| None::<Task>);

    let mut remote_loading = use_signal(|| false);
    let mut search_error = use_signal(String::new);

    let mut remote_results = use_signal(|| None::<UnifiedCatalogSearch>);
    let mut active_detail = use_signal(|| None::<ActiveDetail>);

    let mut expanded_albums = use_signal::<HashSet<String>>(HashSet::new);
    let mut album_cache = use_signal::<HashMap<String, CatalogAlbumDetail>>(HashMap::new);
    let mut editions_modal = use_signal(|| None::<EditionsModalState>);
    let editions_requests = DetailRequests(use_signal(|| 0u64));
    let mut editions_cache = use_signal::<HashMap<String, Vec<AlbumEdition>>>(HashMap::new);

    // Enabled download backends, personal library folder, auto-download tracking & multi-backend source picker
    let mut enabled_backends = use_signal::<Vec<BackendMeta>>(Vec::new);
    let mut user_folder = use_signal::<Option<Folder>>(|| None);
    let mut folder_checked = use_signal(|| false);
    let mut download_states = use_signal::<HashMap<String, DownloadRowState>>(HashMap::new);
    let mut batch_to_item = use_signal::<HashMap<String, String>>(HashMap::new);
    let mut batch_to_name = use_signal::<HashMap<String, String>>(HashMap::new);
    let mut batch_to_query = use_signal::<HashMap<String, DownloadQuery>>(HashMap::new);
    let mut queued_toast_batches = use_signal::<HashSet<String>>(HashSet::new);
    let mut auto_download_error = use_signal(|| None::<AutoDownloadFailureNotice>);
    let mut pending_events = use_signal::<Vec<AutoDownloadEvent>>(Vec::new);
    let mut fallback_toasts = use_signal::<Vec<FallbackToastData>>(Vec::new);

    let mut download_options = use_signal::<Option<SourceChoices>>(|| None);
    let mut source_search_gen = use_signal(|| 0u64);
    let mut source_searching = use_signal(|| false);
    let mut is_downloading = use_signal(|| false);
    let mut download_error = use_signal(String::new);
    let mut deselect_keys = use_signal(Vec::<String>::new);

    // Direct Source Search mode (catalog-free P2P / archive search inside the unified Search bar)
    let mut direct_mode = use_signal(move || initial_direct);
    let mut direct_scope = use_signal(move || initial_scope);
    let mut direct_results_scope = use_signal(move || initial_scope);
    let mut direct_selected_backends = use_signal::<HashSet<String>>(HashSet::new);
    let mut direct_backends_initialized = use_signal(|| false);
    let mut direct_options = use_signal::<Option<SourceChoices>>(|| None);
    let mut direct_search_gen = use_signal(|| 0u64);
    let mut direct_searching = use_signal(|| false);
    let mut direct_error = use_signal(String::new);
    let mut direct_deselect_keys = use_signal(Vec::<String>::new);

    let mut queued_notice = use_signal(|| None::<QueuedDownloadNotice>);
    let mut queued_notice_gen = use_signal(|| 0u64);

    // Fetch user's single library folder
    use_future(move || async move {
        if let Ok(folder) = auth.call(api::get_user_folder()).await {
            user_folder.set(folder);
        }
        folder_checked.set(true);
    });

    // Fetch enabled download backends dynamically
    use_future(move || async move {
        if let Ok(backends) = auth.call(api::get_enabled_download_backends()).await {
            if !*direct_backends_initialized.peek() {
                let ids: HashSet<String> = backends
                    .iter()
                    .filter(|b| b.supports_direct_search())
                    .map(|b| b.id.to_string())
                    .collect();
                direct_selected_backends.set(ids);
                direct_backends_initialized.set(true);
            }
            enabled_backends.set(backends);
        }
    });

    let close_editions = move || editions_requests.dismiss(editions_modal);
    let close_detail = move || {
        close_editions();
        detail_requests.dismiss(active_detail);
    };

    let mut cancel_remote_debounce = move || {
        if let Some(task) = remote_debounce.write().take() {
            task.cancel();
            remote_loading.set(false);
        }
    };

    let mut clear_all_state = move || {
        cancel_remote_debounce();
        let next_remote = remote_req_id.peek().wrapping_add(1);
        remote_req_id.set(next_remote);
        let next_src = source_search_gen.peek().wrapping_add(1);
        source_search_gen.set(next_src);
        let next_direct = direct_search_gen.peek().wrapping_add(1);
        direct_search_gen.set(next_direct);

        search.set(String::new());
        filter_tab.set(SearchFilter::All);
        has_searched.set(false);
        remote_loading.set(false);
        remote_results.set(None);
        close_detail();
        search_error.set(String::new());
        download_error.set(String::new());
        auto_download_error.set(None);
        download_options.set(None);
        source_searching.set(false);
        direct_mode.set(false);
        direct_options.set(None);
        direct_searching.set(false);
        direct_error.set(String::new());
        direct_deselect_keys.set(Vec::new());
        expanded_albums.write().clear();
        album_cache.write().clear();
    };

    // Honor SearchReset context
    use_effect(move || {
        if let Some(reset) = search_reset {
            if reset.0() > 0 {
                clear_all_state();
            }
        }
    });

    // Keep an album row and all of its cached track rows in lockstep across auto-download transitions
    let mut set_album_and_tracks_download_state =
        move |item_id: &str, state: DownloadRowState| {
            let cached_track_ids: Vec<String> = album_cache
                .peek()
                .get(item_id)
                .map(|c| c.tracks.iter().map(|t| t.id.clone()).collect())
                .unwrap_or_default();
            let mut states = download_states.write();
            states.insert(item_id.to_string(), state.clone());
            for tid in cached_track_ids {
                states.insert(tid, state.clone());
            }
        };

    let mut show_queued_notice = move |message: String, detail: Option<String>| {
        let notice_id = queued_notice_gen.peek().wrapping_add(1);
        queued_notice_gen.set(notice_id);
        queued_notice.set(Some(QueuedDownloadNotice { message, detail }));
        spawn(async move {
            sleep_ms(7000).await;
            if *queued_notice_gen.peek() == notice_id {
                queued_notice.set(None);
            }
        });
    };

    // Helper to apply an AutoDownloadEvent once its batch_id is known
    let mut apply_auto_dl_event = move |event: AutoDownloadEvent, item_id: String| match event {
        AutoDownloadEvent::Searching { .. } | AutoDownloadEvent::ScoringResults { .. } => {
            set_album_and_tracks_download_state(&item_id, DownloadRowState::Searching);
        }
        AutoDownloadEvent::PickedSource {
            batch_id,
            quality,
            track_count,
            ..
        } => {
            let item_id_timer = item_id.clone();
            set_album_and_tracks_download_state(&item_id, DownloadRowState::Done);
            if queued_toast_batches.write().insert(batch_id.clone()) {
                let label = batch_to_name
                    .peek()
                    .get(&batch_id)
                    .cloned()
                    .unwrap_or_else(|| "Download".to_string());
                let detail = if !quality.trim().is_empty() && track_count > 1 {
                    Some(format!("{track_count} tracks · {quality}"))
                } else if !quality.trim().is_empty() {
                    Some(quality)
                } else if track_count > 1 {
                    Some(format!("{track_count} tracks"))
                } else {
                    None
                };
                show_queued_notice(format!("Queued \"{label}\" for download"), detail);
            }
            spawn(async move {
                sleep_ms(5000).await;
                let cached_track_ids: Vec<String> = album_cache
                    .peek()
                    .get(&item_id_timer)
                    .map(|c| c.tracks.iter().map(|t| t.id.clone()).collect())
                    .unwrap_or_default();
                let mut states = download_states.write();
                if matches!(states.get(&item_id_timer), Some(DownloadRowState::Done)) {
                    states.insert(item_id_timer, DownloadRowState::Idle);
                }
                for tid in cached_track_ids {
                    if matches!(states.get(&tid), Some(DownloadRowState::Done)) {
                        states.insert(tid, DownloadRowState::Idle);
                    }
                }
            });
        }
        AutoDownloadEvent::Downloading { batch_id } => {
            let item_id_timer = item_id.clone();
            set_album_and_tracks_download_state(&item_id, DownloadRowState::Done);
            if queued_toast_batches.write().insert(batch_id.clone()) {
                let label = batch_to_name
                    .peek()
                    .get(&batch_id)
                    .cloned()
                    .unwrap_or_else(|| "Download".to_string());
                show_queued_notice(format!("Queued \"{label}\" for download"), None);
            }
            spawn(async move {
                sleep_ms(5000).await;
                let cached_track_ids: Vec<String> = album_cache
                    .peek()
                    .get(&item_id_timer)
                    .map(|c| c.tracks.iter().map(|t| t.id.clone()).collect())
                    .unwrap_or_default();
                let mut states = download_states.write();
                if matches!(states.get(&item_id_timer), Some(DownloadRowState::Done)) {
                    states.insert(item_id_timer, DownloadRowState::Idle);
                }
                for tid in cached_track_ids {
                    if matches!(states.get(&tid), Some(DownloadRowState::Done)) {
                        states.insert(tid, DownloadRowState::Idle);
                    }
                }
            });
        }
        AutoDownloadEvent::FallbackToManual {
            batch_id,
            search_id,
            results,
            reason,
            ..
        } => {
            set_album_and_tracks_download_state(&item_id, DownloadRowState::Idle);
            let track_name = batch_to_name
                .peek()
                .get(&batch_id)
                .cloned()
                .unwrap_or(item_id);
            let toast_id = batch_id.clone();
            fallback_toasts.write().push(FallbackToastData {
                id: batch_id,
                track_name,
                search_id,
                results,
                reason,
            });
            spawn(async move {
                sleep_ms(8000).await;
                fallback_toasts.write().retain(|t| t.id != toast_id);
            });
        }
        AutoDownloadEvent::Failed { batch_id, failure } => {
            set_album_and_tracks_download_state(
                &item_id,
                DownloadRowState::Failed(failure.message.clone()),
            );
            if let Some(query) = batch_to_query.peek().get(&batch_id).cloned() {
                let item_label = batch_to_name
                    .peek()
                    .get(&batch_id)
                    .cloned()
                    .unwrap_or(item_id);
                auto_download_error.set(Some(AutoDownloadFailureNotice {
                    item_label,
                    message: failure.message,
                    query,
                }));
            }
        }
    };

    // Route AutoDownloadEvents from WebSocket to per-row download states
    use_effect(move || {
        let Some(mut ctx) = auto_dl else { return };
        let Some(event) = (ctx.0)() else { return };
        (ctx.0).set(None);

        let mut events_to_process = pending_events.peek().clone();
        events_to_process.push(event);
        let mut still_pending = Vec::new();

        for event in events_to_process {
            let batch_id = auto_dl_batch_id(&event).to_string();
            let item_id = batch_to_item.peek().get(&batch_id).cloned();
            let Some(item_id) = item_id else {
                still_pending.push(event);
                continue;
            };
            apply_auto_dl_event(event, item_id);
        }
        pending_events.set(still_pending);
    });

    // Drain buffered AutoDownloadEvents once batch_to_item registers the batch
    use_effect(move || {
        let _trigger = batch_to_item.read().len();
        if pending_events.peek().is_empty() {
            return;
        }
        let events = pending_events.peek().clone();
        let mut still_pending = Vec::new();
        for event in events {
            let batch_id = auto_dl_batch_id(&event).to_string();
            let item_id = batch_to_item.peek().get(&batch_id).cloned();
            let Some(item_id) = item_id else {
                still_pending.push(event);
                continue;
            };
            apply_auto_dl_event(event, item_id);
        }
        pending_events.set(still_pending);
    });

    // Bootstrap can complete after the router has already applied a deep link.
    // Keep library work separate from catalog requests. The memo also isolates
    // playback ticks, and use_resource drops the old debounce or fetch on change.
    let mut local_delay_ms = use_signal(|| 0u32);
    let offline = use_memo(move || player.offline_only());
    let library_lookup = use_memo(move || {
        LibraryLookup::current(
            &search.read(),
            has_searched(),
            direct_mode(),
            offline(),
            studio.navidrome_info(),
        )
    });
    let local_hits = use_resource(move || async move {
        let lookup = library_lookup()?;
        let delay = local_delay_ms();
        if delay > 0 {
            sleep_ms(delay).await;
        }
        let hits = search_navidrome(&lookup.session, &lookup.query)
            .await
            .unwrap_or_default();
        Some((lookup, hits))
    });

    let mut run_remote_search = move |query: String, provider: Option<CatalogProvider>| {
        let trimmed = query.trim().to_string();
        let next_req = remote_req_id.peek().wrapping_add(1);
        remote_req_id.set(next_req);

        if trimmed.is_empty() || player.offline_only() {
            remote_results.set(None);
            remote_loading.set(false);
            return;
        }

        remote_results.set(None);
        search_error.set(String::new());
        remote_loading.set(true);
        spawn(async move {
            use futures::future::{select, Either};
            use futures::pin_mut;

            let req_fut = auth.call(api::search_unified(api::UnifiedSearchQuery {
                query: trimmed,
                provider,
                limit: None,
            }));
            let timeout_fut = ui::sleep_ms(REMOTE_SEARCH_TIMEOUT_MS);
            pin_mut!(req_fut);
            pin_mut!(timeout_fut);

            let outcome = match select(req_fut, timeout_fut).await {
                Either::Left((res, _)) => Some(res),
                Either::Right((_, _)) => None,
            };

            if *remote_req_id.peek() == next_req {
                match outcome {
                    Some(Ok(data)) => {
                        remote_results.set(Some(data));
                        search_error.set(String::new());
                    }
                    Some(Err(e)) => {
                        remote_results.set(None);
                        search_error.set(friendly_error(&e));
                    }
                    None => {
                        remote_results.set(None);
                        search_error.set("Catalog search timed out. Try searching again or pick sources directly.".to_string());
                    }
                }
                remote_loading.set(false);
            }
        });
    };

    // React cleanly when Offline Only mode is toggled on or off
    let mut prev_offline_only = use_signal(|| player.offline_only());
    use_effect(move || {
        let now_offline = player.offline_only();
        if now_offline == *prev_offline_only.peek() {
            return;
        }
        prev_offline_only.set(now_offline);

        if now_offline {
            cancel_remote_debounce();
            let next_remote = remote_req_id.peek().wrapping_add(1);
            remote_req_id.set(next_remote);
            let next_direct = direct_search_gen.peek().wrapping_add(1);
            direct_search_gen.set(next_direct);
            remote_loading.set(false);
            remote_results.set(None);
            search_error.set(String::new());
            direct_mode.set(false);
            direct_options.set(None);
            direct_searching.set(false);
            direct_error.set(String::new());
            close_detail();
        } else if !*direct_mode.peek() {
            let trimmed = search.peek().trim().to_string();
            if !trimmed.is_empty() {
                has_searched.set(true);
                local_delay_ms.set(0);
                run_remote_search(trimmed, None);
            }
        }
    });

    let mut trigger_immediate_search = move |raw_query: String| {
        cancel_remote_debounce();
        let trimmed = raw_query.trim().to_string();
        let next_src = source_search_gen.peek().wrapping_add(1);
        source_search_gen.set(next_src);
        let next_direct = direct_search_gen.peek().wrapping_add(1);
        direct_search_gen.set(next_direct);
        direct_mode.set(false);
        direct_searching.set(false);
        direct_error.set(String::new());
        download_options.set(None);
        source_searching.set(false);
        download_error.set(String::new());
        auto_download_error.set(None);
        close_detail();

        if trimmed.is_empty() {
            let next_remote = remote_req_id.peek().wrapping_add(1);
            remote_req_id.set(next_remote);
            has_searched.set(false);
            remote_results.set(None);
            remote_loading.set(false);
            search_error.set(String::new());
            return;
        }

        has_searched.set(true);
        let tab_slug = filter_tab.peek().as_slug();
        nav.replace(Route::SearchPage {
            query: SearchRouteQuery {
                q: Some(trimmed.clone()),
                tab: (tab_slug != "all").then(|| tab_slug.to_string()),
                mode: None,
                scope: None,
            },
        });
        local_delay_ms.set(0);
        run_remote_search(trimmed, None);
    };

    let mut schedule_live_search = move |raw_query: String| {
        cancel_remote_debounce();
        search.set(raw_query.clone());
        close_detail();
        download_error.set(String::new());
        auto_download_error.set(None);

        let trimmed = raw_query.trim().to_string();
        if trimmed.is_empty() {
            let next_remote = remote_req_id.peek().wrapping_add(1);
            remote_req_id.set(next_remote);
            has_searched.set(false);
            remote_results.set(None);
            remote_loading.set(false);
            search_error.set(String::new());
            return;
        }

        has_searched.set(true);
        if remote_results
            .peek()
            .as_ref()
            .is_some_and(|r| r.query != trimmed)
        {
            remote_results.set(None);
        }

        local_delay_ms.set(LOCAL_DEBOUNCE_MS);

        // Remote catalog search debounced at 250ms with generation cancellation
        let remote_q = trimmed;
        let next_remote = remote_req_id.peek().wrapping_add(1);
        remote_req_id.set(next_remote);
        if !player.offline_only() {
            // Avoid flashing an empty result between keystrokes.
            search_error.set(String::new());
            remote_loading.set(true);
            let task = spawn(async move {
                sleep_ms(REMOTE_DEBOUNCE_MS).await;
                if *remote_req_id.peek() != next_remote {
                    return;
                }
                use futures::future::{select, Either};
                use futures::pin_mut;

                let req_fut = auth.call(api::search_unified(api::UnifiedSearchQuery {
                    query: remote_q,
                    provider: None,
                    limit: None,
                }));
                let timeout_fut = ui::sleep_ms(REMOTE_SEARCH_TIMEOUT_MS);
                pin_mut!(req_fut);
                pin_mut!(timeout_fut);

                let outcome = match select(req_fut, timeout_fut).await {
                    Either::Left((res, _)) => Some(res),
                    Either::Right((_, _)) => None,
                };

                if *remote_req_id.peek() == next_remote {
                    match outcome {
                        Some(Ok(data)) => {
                            remote_results.set(Some(data));
                            search_error.set(String::new());
                        }
                        Some(Err(e)) => {
                            remote_results.set(None);
                            search_error.set(friendly_error(&e));
                        }
                        None => {
                            remote_results.set(None);
                            search_error.set("Catalog search timed out. Try searching again or pick sources directly.".to_string());
                        }
                    }
                    remote_loading.set(false);
                }
            });
            remote_debounce.set(Some(task));
        } else {
            remote_results.set(None);
            remote_loading.set(false);
        }
    };

    // Hydrate Search state from URL query params (supports direct deep links and Back/Forward).
    let mut last_applied_route_query = use_signal(|| None::<SearchRouteQuery>);
    use_effect(use_reactive(&query, move |incoming_q| {
        if last_applied_route_query.peek().as_ref() == Some(&incoming_q) {
            return;
        }
        last_applied_route_query.set(Some(incoming_q.clone()));
        close_detail();

        let next_tab = incoming_q
            .tab
            .as_deref()
            .and_then(SearchFilter::from_slug)
            .unwrap_or(SearchFilter::All);
        if *filter_tab.peek() != next_tab {
            filter_tab.set(next_tab);
        }

        let next_direct = incoming_q.mode.as_deref() == Some("direct");
        let was_direct = *direct_mode.peek();
        if was_direct != next_direct {
            direct_mode.set(next_direct);
        }
        let next_scope = if incoming_q.scope.as_deref() == Some("files") {
            DirectSearchScope::Files
        } else {
            DirectSearchScope::Folders
        };
        if *direct_scope.peek() != next_scope {
            direct_scope.set(next_scope);
        }

        if let Some(q_val) = incoming_q.q.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let needs_run = was_direct || search.peek().trim() != q_val || !*has_searched.peek();
            search.set(q_val.to_string());
            if needs_run && !next_direct {
                cancel_remote_debounce();
                has_searched.set(true);
                local_delay_ms.set(0);
                run_remote_search(q_val.to_string(), None);
            }
        } else if !next_direct {
            cancel_remote_debounce();
            let next_remote = remote_req_id.peek().wrapping_add(1);
            remote_req_id.set(next_remote);
            search.set(String::new());
            has_searched.set(false);
            remote_results.set(None);
            remote_loading.set(false);
        }
    }));

    // Honor Command Palette "Search for <query>" jumps automatically
    use_effect(move || {
        if let Some(incoming) = (studio.search_query_override)() {
            studio.search_query_override.set(None);
            filter_tab.set(SearchFilter::All);
            search.set(incoming.clone());
            trigger_immediate_search(incoming);
        }
    });

    // Honor SearchPrefill context
    use_effect(move || {
        if let Some(mut prefill) = search_prefill {
            if let Some((prefill_artist, prefill_query)) = (prefill.0)() {
                (prefill.0).set(None);
                let combined = combine_prefill_query(&prefill_artist, &prefill_query);
                filter_tab.set(SearchFilter::All);
                search.set(combined.clone());
                trigger_immediate_search(combined);
            }
        }
    });

    let mut open_catalog_artist = move |artist_id: String, artist_name: String| {
        if player.offline_only() {
            studio.show_toast("Offline Only mode is active: catalog lookup is unavailable.");
            return;
        }
        let next_detail = detail_requests.begin();
        let display_name = if artist_name.trim().is_empty() {
            "Artist".to_string()
        } else {
            artist_name.clone()
        };
        active_detail.set(Some(ActiveDetail::CatalogArtist {
            loading: true,
            artist_name: display_name.clone(),
            catalog: None,
            error: None,
        }));
        spawn(async move {
            let name_opt = (!artist_name.trim().is_empty()).then_some(artist_name);
            let res = auth
                .call(api::find_catalog_artist(api::ArtistCatalogQuery {
                    id: artist_id,
                    name: name_opt,
                }))
                .await;
            let Some(res) = detail_requests.accept(next_detail, res) else {
                return;
            };
            match res {
                Ok(Some(catalog)) => {
                    active_detail.set(Some(ActiveDetail::CatalogArtist {
                        loading: false,
                        artist_name: catalog.artist.name.clone(),
                        catalog: Some(catalog),
                        error: None,
                    }));
                }
                Ok(None) => {
                    active_detail.set(Some(ActiveDetail::CatalogArtist {
                        loading: false,
                        artist_name: display_name,
                        catalog: None,
                        error: Some("No artist discography found in catalog.".to_string()),
                    }));
                }
                Err(e) => {
                    active_detail.set(Some(ActiveDetail::CatalogArtist {
                        loading: false,
                        artist_name: display_name,
                        catalog: None,
                        error: Some(friendly_error(&e)),
                    }));
                }
            }
        });
    };

    let mut open_catalog_album = move |album_id: String,
                                       title: String,
                                       artist: String,
                                       return_to_artist: Option<(String, String)>| {
        if player.offline_only() {
            studio.show_toast("Offline Only mode is active: album lookup is unavailable.");
            return;
        }
        let next_detail = detail_requests.begin();
        let display_title = if title.trim().is_empty() {
            "Album".to_string()
        } else {
            title.clone()
        };

        if let Some(cached) = album_cache.peek().get(&album_id).cloned() {
            active_detail.set(Some(ActiveDetail::CatalogAlbum {
                album_id,
                title: cached.album.title.clone(),
                artist: cached.album.artist.clone(),
                loading: false,
                detail: Some(cached),
                error: None,
                return_to_artist,
            }));
            return;
        }

        active_detail.set(Some(ActiveDetail::CatalogAlbum {
            album_id: album_id.clone(),
            title: display_title.clone(),
            artist: artist.clone(),
            loading: true,
            detail: None,
            error: None,
            return_to_artist: return_to_artist.clone(),
        }));

        spawn(async move {
            let res = auth
                .call(api::find_catalog_album(api::AlbumQuery {
                    id: album_id.clone(),
                }))
                .await;
            let Some(res) = detail_requests.accept(next_detail, res) else {
                return;
            };
            match res {
                Ok(detail) => {
                    album_cache.write().insert(album_id.clone(), detail.clone());
                    active_detail.set(Some(ActiveDetail::CatalogAlbum {
                        album_id,
                        title: detail.album.title.clone(),
                        artist: detail.album.artist.clone(),
                        loading: false,
                        detail: Some(detail),
                        error: None,
                        return_to_artist,
                    }));
                }
                Err(e) => {
                    active_detail.set(Some(ActiveDetail::CatalogAlbum {
                        album_id,
                        title: display_title,
                        artist,
                        loading: false,
                        detail: None,
                        error: Some(friendly_error(&e)),
                        return_to_artist,
                    }));
                }
            }
        });
    };

    let mut open_editions_picker = move |album_id: String,
                                         mbid: Option<String>,
                                         title: String,
                                         artist: String,
                                         return_to_artist: Option<(String, String)>| {
        if player.offline_only() {
            studio.show_toast("Offline Only mode is active: editions lookup is unavailable.");
            return;
        }
        let cache_key = mbid.clone().unwrap_or_else(|| {
            format!(
                "{}::{}",
                canonical_artist_key(&artist),
                shared::search_norm::canonical_album_key(&title)
            )
        });
        let next_req = editions_requests.begin();

        if let Some(cached) = editions_cache.peek().get(&cache_key).cloned() {
            editions_modal.set(Some(EditionsModalState {
                album_id,
                title,
                artist,
                return_to_artist,
                loading: false,
                editions: cached,
                error: None,
            }));
            return;
        }

        editions_modal.set(Some(EditionsModalState {
            album_id: album_id.clone(),
            title: title.clone(),
            artist: artist.clone(),
            return_to_artist: return_to_artist.clone(),
            loading: true,
            editions: Vec::new(),
            error: None,
        }));

        spawn(async move {
            let query = api::AlbumEditionsQuery {
                id: mbid,
                artist: (!artist.trim().is_empty()).then_some(artist.clone()),
                title: (!title.trim().is_empty()).then_some(title.clone()),
            };
            let res = auth.call(api::find_album_editions(query)).await;
            let Some(res) = editions_requests.accept(next_req, res) else {
                return;
            };
            match res {
                Ok(editions) => {
                    editions_cache
                        .write()
                        .insert(cache_key, editions.clone());
                    editions_modal.set(Some(EditionsModalState {
                        album_id,
                        title,
                        artist,
                        return_to_artist,
                        loading: false,
                        editions,
                        error: None,
                    }));
                }
                Err(e) => {
                    editions_modal.set(Some(EditionsModalState {
                        album_id,
                        title,
                        artist,
                        return_to_artist,
                        loading: false,
                        editions: Vec::new(),
                        error: Some(friendly_error(&e)),
                    }));
                }
            }
        });
    };

    let mut start_auto_download = move |item_id: String, query: DownloadQuery| {
        if user_folder.read().is_none() {
            return;
        }
        auto_download_error.set(None);
        set_album_and_tracks_download_state(&item_id, DownloadRowState::Searching);

        let display_name = query
            .album
            .as_ref()
            .map(|a| a.title.clone())
            .or_else(|| {
                query
                    .tracks
                    .first()
                    .map(|t| format!("{} - {}", t.artist, t.title))
            })
            .unwrap_or_else(|| "Unknown".to_string());
        let query_for_recovery = query.clone();

        spawn(async move {
            let result = auth
                .call(api::auto_download(api::AutoDownloadRequest { query }))
                .await;

            match result {
                Ok(api::AutoDownloadResult::Accepted { batch_id }) => {
                    batch_to_item.write().insert(batch_id.clone(), item_id);
                    batch_to_name.write().insert(batch_id.clone(), display_name);
                    batch_to_query
                        .write()
                        .insert(batch_id, query_for_recovery);
                }
                Ok(api::AutoDownloadResult::Error(failure)) => {
                    set_album_and_tracks_download_state(
                        &item_id,
                        DownloadRowState::Failed(failure.message.clone()),
                    );
                    auto_download_error.set(Some(AutoDownloadFailureNotice {
                        item_label: display_name,
                        message: failure.message,
                        query: query_for_recovery,
                    }));
                }
                Err(e) => {
                    let msg = friendly_error(&e);
                    set_album_and_tracks_download_state(
                        &item_id,
                        DownloadRowState::Failed(msg.clone()),
                    );
                    auto_download_error.set(Some(AutoDownloadFailureNotice {
                        item_label: display_name,
                        message: msg,
                        query: query_for_recovery,
                    }));
                }
            }
        });
    };

    let mut handle_auto_download = move |item_id: String, query: DownloadQuery| {
        start_auto_download(item_id, query);
    };

    let mut open_source_picker = move |query: DownloadQuery| {
        auto_download_error.set(None);
        deselect_keys.set(Vec::new());
        let next_gen = source_search_gen.peek().wrapping_add(1);
        source_search_gen.set(next_gen);
        let backends = enabled_backends.peek().clone();
        spawn(run_multi_backend_source_search(
            auth,
            query,
            backends,
            download_options,
            source_searching,
            download_error,
            source_search_gen,
            next_gen,
        ));
    };

    let mut run_direct_search = move |raw_query: String| {
        cancel_remote_debounce();
        let trimmed = raw_query.trim().to_string();
        direct_error.set(String::new());
        direct_deselect_keys.set(Vec::new());
        close_detail();
        auto_download_error.set(None);

        if trimmed.is_empty() {
            let next_gen = direct_search_gen.peek().wrapping_add(1);
            direct_search_gen.set(next_gen);
            direct_options.set(None);
            direct_searching.set(false);
            return;
        }

        let all_direct: Vec<BackendMeta> = enabled_backends
            .peek()
            .iter()
            .copied()
            .filter(BackendMeta::supports_direct_search)
            .collect();
        let chosen_backends: Vec<BackendMeta> = if !*direct_backends_initialized.peek() {
            // Backends have not loaded yet: let `run_multi_backend_source_search` fetch and filter.
            Vec::new()
        } else if all_direct.is_empty() {
            direct_error.set("No enabled download source supports direct search.".to_string());
            return;
        } else {
            let selected = direct_selected_backends.peek();
            let filtered: Vec<BackendMeta> = all_direct
                .into_iter()
                .filter(|b| selected.contains(b.id))
                .collect();
            if filtered.is_empty() {
                direct_error.set("Select at least one source to search.".to_string());
                return;
            }
            filtered
        };

        let scope = *direct_scope.peek();
        direct_results_scope.set(scope);
        let next_gen = direct_search_gen.peek().wrapping_add(1);
        direct_search_gen.set(next_gen);
        let query = DownloadQuery::direct(trimmed, scope);
        spawn(run_multi_backend_source_search(
            auth,
            query,
            chosen_backends,
            direct_options,
            direct_searching,
            direct_error,
            direct_search_gen,
            next_gen,
        ));
    };

    let mut toggle_expand_album = move |album_id: String| {
        let is_expanded = expanded_albums.read().contains(&album_id);
        if is_expanded {
            expanded_albums.write().remove(&album_id);
        } else {
            expanded_albums.write().insert(album_id.clone());
            let needs_fetch = !album_cache.read().contains_key(&album_id);
            if needs_fetch {
                let aid = album_id.clone();
                spawn(async move {
                    match auth
                        .call(api::find_catalog_album(api::AlbumQuery { id: aid.clone() }))
                        .await
                    {
                        Ok(detail) => {
                            album_cache.write().insert(aid, detail);
                        }
                        Err(e) => {
                            info!("Failed to fetch catalog album details for {}: {:?}", aid, e);
                            expanded_albums.write().remove(&aid);
                        }
                    }
                });
            }
        }
    };

    let mut play_local_album = move |album_id: String| {
        if player.offline_only() {
            studio.show_toast("Offline Only mode is active: album streaming is unavailable.");
            return;
        }
        let Some(info) = studio.navidrome_info() else {
            return;
        };
        spawn(async move {
            if let Ok(mut tracks) = fetch_album_tracks(&info, &album_id).await {
                for t in &mut tracks {
                    studio.apply_curation_overrides(t);
                }
                if !tracks.is_empty() {
                    player.play_queue(tracks, 0);
                    player.set_album_source(Some(album_id));
                }
            }
        });
    };

    let offline_only = player.offline_only();
    let active_filter = filter_tab();
    let current_query = search();
    let trimmed_query = current_query.trim().to_string();

    // Visible triage tracks (all for dedup index, filtered with normalized multi-word matching)
    let all_visible_triage = studio.visible_triage_tracks();
    let matching_triage: Vec<PlayerTrack> = if trimmed_query.is_empty() {
        Vec::new()
    } else {
        all_visible_triage
            .iter()
            .filter(|t| matches_triage_query(&trimmed_query, &t.artist, &t.title, &t.album))
            .map(|t| studio.track_from_discovery(t))
            .collect()
    };

    // Prepare local Navidrome hits with curation overrides applied and triage IDs deduplicated
    let matching_hits = library_lookup.read().as_ref().and_then(|lookup| {
        lookup.matching_hits(local_hits.read().as_ref().and_then(Option::as_ref))
    });
    let local_loading = has_searched()
        && !offline_only
        && (!(studio.bootstrap_loaded)()
            || (library_lookup.read().is_some() && matching_hits.is_none()));
    let mut local_snapshot = matching_hits.unwrap_or_default();
    let triage_song_ids: HashSet<String> = matching_triage
        .iter()
        .filter(|t| !t.id.is_empty())
        .map(|t| t.id.clone())
        .collect();
    local_snapshot
        .songs
        .retain(|s| s.id.is_empty() || !triage_song_ids.contains(&s.id));
    for s in &mut local_snapshot.songs {
        studio.apply_curation_overrides(s);
    }

    // Build normalized local indexes for remote-vs-local deduplication
    let mut local_track_index = LocalTrackIndex::default();
    for s in &local_snapshot.songs {
        local_track_index.insert(&s.artist, &s.title, s.album.as_deref());
    }
    for dt in &all_visible_triage {
        let alb = (!dt.album.trim().is_empty()).then_some(dt.album.as_str());
        local_track_index.insert(&dt.artist, &dt.title, alb);
    }
    let local_album_index = build_local_album_index(&local_snapshot.albums);

    // Deduplicated remote results
    let remote_snapshot = remote_results.read().clone();
    let (deduped_remote_tracks, deduped_remote_albums, remote_artists) = match &remote_snapshot {
        Some(res) => {
            let tracks: Vec<CatalogTrack> = res
                .tracks
                .iter()
                .filter(|t| !local_track_index.matches_remote(t))
                .cloned()
                .collect();
            let albums: Vec<CatalogAlbum> = res
                .albums
                .iter()
                .filter(|a| !is_remote_album_owned(a, &local_album_index))
                .cloned()
                .collect();
            (tracks, albums, res.artists.clone())
        }
        None => (Vec::new(), Vec::new(), Vec::new()),
    };

    let local_tracks_count = matching_triage.len() + local_snapshot.songs.len();
    let total_tracks_count = local_tracks_count + deduped_remote_tracks.len();
    let total_albums_count = local_snapshot.albums.len() + deduped_remote_albums.len();
    let total_artists_count = local_snapshot.artists.len() + remote_artists.len();
    let total_all_count = total_tracks_count + total_albums_count + total_artists_count;

    let acquire_map = studio.acquire_states.read().clone();
    let has_folder = user_folder.read().is_some();
    let folder_missing = folder_checked() && !has_folder;
    let download_allowed = !folder_missing;
    let idle_ready = (studio.browse_loaded)() && (studio.mixes_loaded)();
    let in_direct_mode = direct_mode() && !offline_only;
    let direct_backends: Vec<BackendMeta> = enabled_backends
        .read()
        .iter()
        .copied()
        .filter(BackendMeta::supports_direct_search)
        .collect();
    let direct_selected_snapshot = direct_selected_backends.read().clone();
    let dc_selected_in_direct = direct_backends.iter().any(|b| {
        b.id == shared::airdcpp::BACKEND_ID && direct_selected_snapshot.contains(b.id)
    });
    let any_loading = if in_direct_mode {
        direct_searching()
    } else {
        local_loading || remote_loading()
    };

    let mixes: Vec<_> = studio
        .contextual_mixes
        .read()
        .iter()
        .filter(|m| !(m.kind == ContextualMixKind::Seasonal && m.track_count == 0))
        .cloned()
        .collect();
    let starred: Vec<_> = studio
        .starred_tracks
        .read()
        .iter()
        .cloned()
        .map(|mut t| {
            studio.apply_curation_overrides(&mut t);
            t
        })
        .collect();
    let detail_snapshot = active_detail.read().clone();

    rsx! {
        div {
            class: "space-y-6",

            if let Some(choices) = download_options.read().clone() {
                DownloadResults {
                    results: choices.groups.clone(),
                    backend_statuses: choices.backend_statuses.clone(),
                    unanswered_note: choices.unanswered_note.clone(),
                    error_message: {
                        let err = download_error();
                        (!err.is_empty()).then_some(err)
                    },
                    deselect_keys: Some(deselect_keys),
                    is_searching: source_searching(),
                    is_downloading,
                    on_download: move |items: Vec<DownloadableItem>| {
                        let choices_c = choices.clone();
                        spawn(async move {
                            download_error.set(String::new());
                            let single_album = common_album_title(&items);
                            let outcome =
                                submit_multi_backend_download(auth, &choices_c, items).await;
                            is_downloading.set(false);

                            if outcome.queued_count > 0 || outcome.already_running_count > 0 {
                                let message = outcome.confirmation_message(single_album.as_deref());
                                let detail = (outcome.queued_backends.len() > 1).then(|| {
                                    format!("Sources: {}", outcome.queued_backends.join(", "))
                                });
                                show_queued_notice(message, detail);
                            }

                            if let Some(err) = outcome.error_summary() {
                                if !outcome.succeeded_item_keys.is_empty() {
                                    deselect_keys.set(outcome.succeeded_item_keys.clone());
                                }
                                download_error.set(err);
                            } else if outcome.is_full_success() {
                                deselect_keys.set(Vec::new());
                                let next_gen = source_search_gen.peek().wrapping_add(1);
                                source_search_gen.set(next_gen);
                                download_options.set(None);
                                source_searching.set(false);
                            }
                        });
                    },
                    on_back: move |_| {
                        deselect_keys.set(Vec::new());
                        let next_gen = source_search_gen.peek().wrapping_add(1);
                        source_search_gen.set(next_gen);
                        download_options.set(None);
                        download_error.set(String::new());
                        source_searching.set(false);
                    },
                }
            } else {
                // Single-Box Live Search Bar + Filter Pills + Direct Controls Strip + System Status
                div { class: "space-y-3",
                    form {
                        onsubmit: move |evt| {
                            evt.prevent_default();
                            if direct_mode() && !offline_only {
                                run_direct_search(search.peek().clone());
                            } else {
                                trigger_immediate_search(search.peek().clone());
                            }
                        },
                        div {
                            class: "relative flex items-center gap-2 rounded-[12px] bg-beet-surface border border-beet-border-default focus-within:border-beet-accent/60 focus-within:bg-beet-surface-high px-3.5 min-h-[50px] transition-colors",

                            // Leading search / spinner icon
                            div { class: "text-beet-text-tertiary shrink-0 flex items-center",
                                if any_loading {
                                    IconLoader { size: 18, class: "text-beet-leaf-text".to_string() }
                                } else {
                                    IconSearch { size: 18 }
                                }
                            }

                            // Single unified search input (no inner focus-visible ring inside pill)
                            input {
                                id: "search-query",
                                r#type: "search",
                                value: "{current_query}",
                                placeholder: if offline_only {
                                    "Search cached library tracks..."
                                } else if in_direct_mode {
                                    "Search artist, album, track, or filename..."
                                } else {
                                    "Search tracks, albums, or artists..."
                                },
                                aria_label: if in_direct_mode {
                                    "Search sources directly by artist, album, track, or filename"
                                } else {
                                    "Search tracks, albums, or artists"
                                },
                                autocomplete: "off",
                                spellcheck: "false",
                                class: "beet-pill-input w-full min-w-0 bg-transparent text-[15px] text-beet-text-primary placeholder:text-beet-text-tertiary py-2.5",
                                oninput: move |evt| {
                                    if direct_mode() && !offline_only {
                                        search.set(evt.value());
                                        direct_error.set(String::new());
                                    } else {
                                        schedule_live_search(evt.value());
                                    }
                                },
                                onkeydown: move |evt| {
                                    if evt.key() == Key::Enter {
                                        evt.prevent_default();
                                        if direct_mode() && !offline_only {
                                            run_direct_search(search.peek().clone());
                                        } else {
                                            trigger_immediate_search(search.peek().clone());
                                        }
                                    } else if evt.key() == Key::Escape && !search.peek().is_empty() {
                                        evt.prevent_default();
                                        if direct_mode() && !offline_only {
                                            let next_gen = direct_search_gen.peek().wrapping_add(1);
                                            direct_search_gen.set(next_gen);
                                            search.set(String::new());
                                            direct_options.set(None);
                                            direct_searching.set(false);
                                            direct_error.set(String::new());
                                        } else {
                                            clear_all_state();
                                        }
                                    }
                                },
                            }

                            // Clear button
                            if !current_query.is_empty() {
                                button {
                                    r#type: "button",
                                    aria_label: "Clear search",
                                    title: "Clear search",
                                    class: "min-w-[36px] min-h-[36px] w-[36px] h-[36px] inline-flex items-center justify-center rounded-full text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface-highest transition-colors cursor-pointer shrink-0",
                                    onclick: move |evt| {
                                        evt.stop_propagation();
                                        if direct_mode() && !offline_only {
                                            let next_gen = direct_search_gen.peek().wrapping_add(1);
                                            direct_search_gen.set(next_gen);
                                            search.set(String::new());
                                            direct_options.set(None);
                                            direct_searching.set(false);
                                            direct_error.set(String::new());
                                        } else {
                                            clear_all_state();
                                        }
                                    },
                                    IconX { size: 15 }
                                }
                            }

                            // Submit search button (accessible for keyboard, mouse, and E2E)
                            button {
                                r#type: "submit",
                                aria_label: if in_direct_mode { "Search sources" } else { "Search" },
                                title: if in_direct_mode { "Search sources" } else { "Search" },
                                class: if in_direct_mode {
                                    "inline-flex items-center justify-center min-h-[36px] h-[36px] px-3.5 rounded-full bg-beet-surface-highest hover:bg-beet-surface-highest/90 border border-beet-border-default text-[12px] font-semibold text-beet-text-primary transition-colors cursor-pointer shrink-0"
                                } else {
                                    "inline-flex items-center justify-center min-h-[36px] h-[36px] px-3.5 rounded-full bg-beet-surface-high hover:bg-beet-surface-highest border border-beet-border-subtle text-[12px] font-medium text-beet-text-secondary hover:text-beet-text-primary transition-colors cursor-pointer shrink-0"
                                },
                                if in_direct_mode {
                                    "Search sources"
                                } else {
                                    "Search"
                                }
                            }
                        }
                    }

                    // Filter Pills (All | Tracks | Albums | Artists) + right-aligned Direct search mode pill
                    div { class: "flex flex-wrap items-center justify-between gap-2",
                        div { class: "flex flex-wrap items-center gap-1.5",
                            for (tab, label, count) in [
                                (SearchFilter::All, "All", total_all_count),
                                (SearchFilter::Tracks, "Tracks", total_tracks_count),
                                (SearchFilter::Albums, "Albums", total_albums_count),
                                (SearchFilter::Artists, "Artists", total_artists_count),
                            ] {
                                {
                                    let active = !in_direct_mode && active_filter == tab && detail_snapshot.is_none();
                                    let cls = if active {
                                        "bg-beet-accent-surface border-beet-accent/40 text-beet-accent-text"
                                    } else {
                                        "bg-beet-surface-high border-beet-border-subtle text-beet-text-secondary hover:text-beet-text-primary"
                                    };
                                    let show_count = has_searched() && count > 0;
                                    rsx! {
                                        button {
                                            key: "filter-{label}",
                                            r#type: "button",
                                            class: "inline-flex items-center justify-center gap-1.5 min-h-[36px] py-1.5 px-3.5 rounded-full border text-[12px] font-medium transition-colors cursor-pointer {cls}",
                                            onclick: move |_| {
                                                let was_direct = *direct_mode.peek();
                                                direct_mode.set(false);
                                                filter_tab.set(tab);
                                                let cur_q = search.peek().trim().to_string();
                                                nav.replace(Route::SearchPage {
                                                    query: SearchRouteQuery {
                                                        q: (!cur_q.is_empty()).then_some(cur_q.clone()),
                                                        tab: (tab != SearchFilter::All)
                                                            .then(|| tab.as_slug().to_string()),
                                                        mode: None,
                                                        scope: None,
                                                    },
                                                });
                                                close_detail();
                                                if was_direct {
                                                    let q = cur_q;
                                                    let needs_catalog = !q.is_empty()
                                                        && remote_results
                                                            .peek()
                                                            .as_ref()
                                                            .map(|r| r.query != q)
                                                            .unwrap_or(true);
                                                    if needs_catalog {
                                                        trigger_immediate_search(q);
                                                    }
                                                }
                                            },
                                            span { "{label}" }
                                            if show_count {
                                                span { class: "tabular-nums-mono text-[10px] opacity-80",
                                                    "{count}"
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        if !offline_only {
                            button {
                                r#type: "button",
                                aria_pressed: if in_direct_mode { "true" } else { "false" },
                                class: if in_direct_mode {
                                    "inline-flex items-center justify-center gap-2 min-h-[36px] py-1.5 px-3.5 rounded-full border text-[12px] font-medium transition-colors cursor-pointer bg-beet-accent-surface border-beet-accent/40 text-beet-accent-text"
                                } else {
                                    "inline-flex items-center justify-center gap-2 min-h-[36px] py-1.5 px-3.5 rounded-full border text-[12px] font-medium transition-colors cursor-pointer bg-beet-surface-high border-beet-border-default text-beet-text-primary hover:border-beet-border-strong"
                                },
                                onclick: move |_| {
                                    let next = !*direct_mode.peek();
                                    cancel_remote_debounce();
                                    close_detail();
                                    direct_error.set(String::new());
                                    if !next {
                                        let next_gen = direct_search_gen.peek().wrapping_add(1);
                                        direct_search_gen.set(next_gen);
                                        direct_searching.set(false);
                                        direct_mode.set(false);
                                        let q = search.peek().trim().to_string();
                                        let needs_catalog = !q.is_empty()
                                            && remote_results
                                                .peek()
                                                .as_ref()
                                                .map(|r| r.query != q)
                                                .unwrap_or(true);
                                        if needs_catalog {
                                            trigger_immediate_search(q);
                                        }
                                    } else {
                                        direct_mode.set(true);
                                    }
                                },
                                IconSlidersHorizontal { size: 13 }
                                span { "Direct search" }
                            }
                        }
                    }

                    // Compact Direct Search Controls Strip (Scope segmented control + source query checkboxes)
                    if in_direct_mode {
                        div { class: "rounded-[12px] bg-beet-surface-low border border-beet-border-subtle px-3 py-2 flex flex-wrap items-center justify-between gap-3",
                            div { class: "flex flex-wrap items-center gap-3",
                                // Scope segmented control: Folders / Albums vs Files / Tracks
                                div {
                                    class: "inline-flex items-center p-0.5 rounded-[8px] bg-beet-sunken border border-beet-border-subtle",
                                    role: "group",
                                    aria_label: "Direct search scope",
                                    button {
                                        r#type: "button",
                                        aria_pressed: if direct_scope() == DirectSearchScope::Folders { "true" } else { "false" },
                                        class: if direct_scope() == DirectSearchScope::Folders {
                                            "inline-flex items-center gap-1.5 h-[30px] px-3 rounded-[6px] text-[12px] font-medium bg-beet-surface-highest text-beet-text-primary transition-colors cursor-pointer"
                                        } else {
                                            "inline-flex items-center gap-1.5 h-[30px] px-3 rounded-[6px] text-[12px] font-medium text-beet-text-secondary hover:text-beet-text-primary transition-colors cursor-pointer"
                                        },
                                        onclick: move |_| direct_scope.set(DirectSearchScope::Folders),
                                        svg {
                                            class: "w-3.5 h-3.5 shrink-0",
                                            fill: "none",
                                            stroke: "currentColor",
                                            stroke_width: "1.75",
                                            stroke_linecap: "round",
                                            stroke_linejoin: "round",
                                            view_box: "0 0 24 24",
                                            path { d: "M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z" }
                                        }
                                        span { "Folders / Albums" }
                                    }
                                    button {
                                        r#type: "button",
                                        aria_pressed: if direct_scope() == DirectSearchScope::Files { "true" } else { "false" },
                                        class: if direct_scope() == DirectSearchScope::Files {
                                            "inline-flex items-center gap-1.5 h-[30px] px-3 rounded-[6px] text-[12px] font-medium bg-beet-surface-highest text-beet-text-primary transition-colors cursor-pointer"
                                        } else {
                                            "inline-flex items-center gap-1.5 h-[30px] px-3 rounded-[6px] text-[12px] font-medium text-beet-text-secondary hover:text-beet-text-primary transition-colors cursor-pointer"
                                        },
                                        onclick: move |_| direct_scope.set(DirectSearchScope::Files),
                                        IconMusic { size: 13 }
                                        span { "Files / Tracks" }
                                    }
                                }

                                // Toggleable source query checkboxes
                                if !direct_backends.is_empty() {
                                    div {
                                        class: "flex flex-wrap items-center gap-1.5",
                                        role: "group",
                                        aria_label: "Direct search sources",
                                        span { class: "text-[11px] tabular-nums-mono font-semibold uppercase tracking-wider text-beet-text-tertiary mr-1",
                                            "Query"
                                        }
                                        for backend in direct_backends.iter().copied() {
                                            {
                                                let bid = backend.id.to_string();
                                                let checked = direct_selected_snapshot.contains(backend.id);
                                                let btn_cls = if checked {
                                                    "bg-beet-surface border-beet-border-default text-beet-text-primary"
                                                } else {
                                                    "bg-transparent border-beet-border-subtle text-beet-text-tertiary hover:text-beet-text-secondary"
                                                };
                                                let box_cls = if checked {
                                                    "bg-beet-leaf-solid border-beet-leaf-solid text-beet-leaf-ink"
                                                } else {
                                                    "border-beet-border-strong"
                                                };
                                                rsx! {
                                                    button {
                                                        key: "direct-src-{backend.id}",
                                                        r#type: "button",
                                                        aria_pressed: if checked { "true" } else { "false" },
                                                        class: "inline-flex items-center gap-1.5 h-[30px] px-2.5 rounded-[8px] border text-[12px] font-medium transition-colors cursor-pointer {btn_cls}",
                                                        onclick: move |_| {
                                                            direct_error.set(String::new());
                                                            let mut set = direct_selected_backends.write();
                                                            if set.contains(&bid) {
                                                                set.remove(&bid);
                                                            } else {
                                                                set.insert(bid.clone());
                                                            }
                                                        },
                                                        span { class: "w-3.5 h-3.5 rounded-[4px] border inline-flex items-center justify-center shrink-0 {box_cls}",
                                                            if checked {
                                                                IconCheck { size: 10 }
                                                            }
                                                        }
                                                        span { "{backend.name}" }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }

                            if dc_selected_in_direct {
                                span { class: "text-[12px] text-beet-text-tertiary",
                                    "Direct Connect searches run one at a time (~20-30s)"
                                }
                            }
                        }
                    }

                    if !offline_only && (has_searched() || in_direct_mode) && folder_missing {
                        div { class: "flex flex-wrap items-center justify-between gap-2 rounded-[8px] bg-beet-surface-low border border-beet-border-subtle px-3.5 py-2 text-[12px] text-beet-text-secondary",
                            span { "Configure a music download folder in Settings to enable direct folder downloads." }
                            Link {
                                to: Route::SettingsPage {
                                    tab: Some("library".to_string()),
                                },
                                class: "font-semibold text-beet-leaf-text hover:underline shrink-0",
                                "Open Settings"
                            }
                        }
                    }

                    if !in_direct_mode {
                        SystemStatus {
                            health: system_health.get(),
                            navidrome_status: auth.navidrome_status(),
                            loaded: system_health.is_loaded(),
                        }
                    }
                }

                if !search_error().is_empty() {
                    p { class: "rounded-[8px] bg-beet-crimson-surface border border-beet-crimson-text/30 px-4 py-2.5 text-[13px] text-beet-crimson-text",
                        "{search_error}"
                    }
                }
                if !download_error().is_empty() {
                    p { class: "rounded-[8px] bg-beet-crimson-surface border border-beet-crimson-text/30 px-4 py-2.5 text-[13px] text-beet-crimson-text",
                        "{download_error}"
                    }
                }

                if in_direct_mode {
                    if !direct_error().is_empty() && direct_options.read().is_none() {
                        p { class: "rounded-[8px] bg-beet-crimson-surface border border-beet-crimson-text/30 px-4 py-2.5 text-[13px] text-beet-crimson-text",
                            "{direct_error}"
                        }
                    }
                    if let Some(choices) = direct_options.read().clone() {
                        {
                            let note = match direct_results_scope() {
                                DirectSearchScope::Folders => {
                                    "Multi-file folder picks queue as an album import. Unmatched releases pause in Activity for 1-click Import as-is or tag edits."
                                }
                                DirectSearchScope::Files => {
                                    "Queues selected files as individual tracks. Unmatched files pause in Activity for 1-click Import as-is or tag edits."
                                }
                            };
                            let results_key = format!("direct-results-{}", direct_search_gen());
                            rsx! {
                                DownloadResults {
                                    key: "{results_key}",
                                    results: choices.groups.clone(),
                                    backend_statuses: choices.backend_statuses.clone(),
                                    unanswered_note: choices.unanswered_note.clone(),
                                    error_message: {
                                        let err = direct_error();
                                        (!err.is_empty()).then_some(err)
                                    },
                                    deselect_keys: Some(direct_deselect_keys),
                                    embedded: true,
                                    footer_note: Some(note.to_string()),
                                    is_searching: direct_searching(),
                                    is_downloading,
                                    on_download: move |items: Vec<DownloadableItem>| {
                                        let choices_c = choices.clone();
                                        spawn(async move {
                                            direct_error.set(String::new());
                                            let single_album = common_album_title(&items);
                                            let outcome =
                                                submit_multi_backend_download(auth, &choices_c, items).await;
                                            is_downloading.set(false);

                                            if outcome.queued_count > 0 || outcome.already_running_count > 0 {
                                                let message = outcome.confirmation_message(single_album.as_deref());
                                                let detail = (outcome.queued_backends.len() > 1).then(|| {
                                                    format!("Sources: {}", outcome.queued_backends.join(", "))
                                                });
                                                show_queued_notice(message, detail);
                                            }

                                            if let Some(err) = outcome.error_summary() {
                                                if !outcome.succeeded_item_keys.is_empty() {
                                                    direct_deselect_keys.set(outcome.succeeded_item_keys.clone());
                                                }
                                                direct_error.set(err);
                                            } else if outcome.is_full_success() {
                                                direct_deselect_keys.set(outcome.succeeded_item_keys.clone());
                                            }
                                        });
                                    },
                                    on_back: move |_| {
                                        direct_mode.set(false);
                                    },
                                }
                            }
                        }
                    } else {
                        div { class: "rounded-[16px] bg-beet-surface-low border border-beet-border-subtle p-6 text-center space-y-3",
                            p { class: "text-[14px] font-medium text-beet-text-primary",
                                "Search enabled sources without a catalog entry"
                            }
                            p { class: "text-[13px] text-beet-text-secondary max-w-xl mx-auto",
                                "Type an artist, album, track, or filename above, choose Folders / Albums or Files / Tracks, and press Search sources."
                            }
                            if !trimmed_query.is_empty() {
                                div { class: "pt-1",
                                    button {
                                        r#type: "button",
                                        class: "inline-flex items-center justify-center gap-2 min-h-[36px] px-4 rounded-full bg-beet-surface-high hover:bg-beet-surface-highest border border-beet-border-default text-[12px] font-semibold text-beet-text-primary transition-colors cursor-pointer",
                                        onclick: {
                                            let q = trimmed_query.clone();
                                            move |_| run_direct_search(q.clone())
                                        },
                                        IconSearch { size: 13 }
                                        span { "Search sources for “{trimmed_query}”" }
                                    }
                                }
                            }
                        }
                    }
                } else if let Some(detail) = detail_snapshot {
                    match detail {
                        ActiveDetail::CatalogArtist { loading, artist_name, catalog, error } => {
                            rsx! {
                                section { class: "rounded-[16px] bg-beet-surface-low border border-beet-border-subtle p-4 sm:p-5 space-y-5",
                                    div { class: "flex items-center justify-between gap-2",
                                        button {
                                            r#type: "button",
                                            class: "inline-flex items-center justify-center gap-1.5 min-h-[36px] py-1.5 px-3 rounded-full bg-beet-surface hover:bg-beet-surface-high border border-beet-border-subtle text-[12px] font-medium text-beet-text-secondary hover:text-beet-text-primary transition-colors cursor-pointer",
                                            onclick: move |_| close_detail(),
                                            IconChevronLeft { size: 14 }
                                            span { "Back to results" }
                                        }
                                        if let Some(ref cat) = catalog {
                                            span { class: "tabular-nums-mono text-[10px] uppercase tracking-wider px-2.5 py-1 rounded-full bg-beet-surface border border-beet-border-subtle text-beet-text-tertiary",
                                                "{cat.provider.display_name()}"
                                            }
                                        }
                                    }

                                    if loading {
                                        div { class: "flex flex-col items-center justify-center py-12 gap-3",
                                            div { class: "size-9 animate-spin motion-reduce:animate-none rounded-full border-2 border-beet-border-default border-t-beet-leaf-text" }
                                            p { class: "text-[12px] tabular-nums-mono text-beet-text-tertiary",
                                                "Loading {artist_name} discography..."
                                            }
                                        }
                                    } else if let Some(err) = error {
                                        div { class: "text-center py-8 space-y-2",
                                            p { class: "text-[14px] font-semibold text-beet-text-primary", "{artist_name}" }
                                            p { class: "text-[13px] text-beet-text-tertiary", "{err}" }
                                        }
                                    } else if let Some(cat) = catalog {
                                        // Artist header
                                        div { class: "flex items-center gap-4 border-b border-beet-border-subtle pb-4",
                                            ArtistAvatar {
                                                key: "detail-art-avatar-{cat.artist.id}",
                                                name: cat.artist.name.clone(),
                                                picture_url: cat.artist.picture_url.clone(),
                                                size_class: "w-16 h-16 text-[18px]".to_string(),
                                            }
                                            div { class: "min-w-0 space-y-1",
                                                h2 { class: "text-[20px] font-semibold text-beet-text-primary truncate",
                                                    "{cat.artist.name}"
                                                }
                                                div { class: "flex flex-wrap items-center gap-2 text-[12px] text-beet-text-secondary",
                                                    if let Some(ref disambig) = cat.artist.disambiguation {
                                                        span { "{disambig}" }
                                                    }
                                                    if let Some(fans) = cat.artist.fan_count.filter(|&f| f > 0) {
                                                        span { class: "tabular-nums-mono text-beet-text-tertiary",
                                                            "{format_fan_count(fans)}"
                                                        }
                                                    }
                                                }
                                            }
                                        }

                                        // MusicBrainz disambiguation chips ("others")
                                        if !cat.others.is_empty() {
                                            div { class: "space-y-2",
                                                p { class: "text-[11px] tabular-nums-mono uppercase tracking-wider text-beet-text-tertiary",
                                                    "Other artists named {cat.artist.name}"
                                                }
                                                div { class: "flex flex-wrap gap-1.5",
                                                    for other in cat.others.iter() {
                                                        {
                                                            let oid = other.id.clone();
                                                            let oname = other.name.clone();
                                                            let chip_label = match other.disambiguation.as_deref() {
                                                                Some(d) if !d.trim().is_empty() => format!("{} ({})", other.name, d),
                                                                _ => other.name.clone(),
                                                            };
                                                            rsx! {
                                                                button {
                                                                    key: "other-artist-{other.id}",
                                                                    r#type: "button",
                                                                    class: "inline-flex items-center justify-center min-h-[36px] py-1.5 px-3 rounded-full bg-beet-surface hover:bg-beet-surface-high border border-beet-border-subtle hover:border-beet-accent/40 text-[12px] text-beet-text-secondary hover:text-beet-text-primary transition-colors cursor-pointer",
                                                                    onclick: move |_| open_catalog_artist(oid.clone(), oname.clone()),
                                                                    "{chip_label}"
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }

                                        // Artist Top Tracks
                                        if !cat.top_tracks.is_empty() {
                                            div { class: "space-y-2.5",
                                                div { class: "flex items-center justify-between",
                                                    h3 { class: "text-[14px] font-semibold text-beet-text-primary",
                                                        "Top Tracks"
                                                    }
                                                    span { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary",
                                                        "{cat.top_tracks.len()}"
                                                    }
                                                }
                                                ul { class: "list-none p-0 space-y-2",
                                                    for (track_idx, track) in cat.top_tracks.iter().enumerate() {
                                                        {
                                                            let open_upward = cat.top_tracks.len() > 1
                                                                && track_idx >= 1
                                                                && track_idx + 2 >= cat.top_tracks.len();
                                                            let track_for_src = track.clone();
                                                            let track_for_dl = track.clone();
                                                            let dl_state = download_states.read().get(&track.id).cloned().unwrap_or_default();
                                                            let eff_state = resolve_catalog_track_download_state(
                                                                dl_state,
                                                                folder_missing,
                                                                &studio.downloads.read(),
                                                                &track.artist,
                                                                &track.title,
                                                            );
                                                            let key = acquire_key(
                                                                track.mbid.as_deref(),
                                                                Some(&track.id),
                                                                &track.artist,
                                                                &track.title,
                                                            );
                                                            let acq_entry = acquire_map.get(&key).cloned();
                                                            let acq_req = build_acquire_request(track);
                                                            let acq_track_id = track.id.clone();
                                                            let artist_id_click = track.artist_id.clone().unwrap_or_default();
                                                            let artist_name_click = track.artist.clone();
                                                            let return_artist = (cat.artist.id.clone(), cat.artist.name.clone());
                                                            rsx! {
                                                                li { key: "art-top-{track.id}",
                                                                    CatalogTrackRow {
                                                                        track: track.clone(),
                                                                        acquire_entry: acq_entry,
                                                                        download_state: eff_state,
                                                                        open_upward,
                                                                        on_acquire_and_play: move |_| {
                                                                            studio.trigger_acquire_and_play(
                                                                                auth,
                                                                                player,
                                                                                acq_req.clone(),
                                                                                Some(acq_track_id.clone()),
                                                                            );
                                                                        },
                                                                        on_pick_acquire_source: move |modal: ManualChoiceModalState| {
                                                                            studio.manual_choice_modal.set(Some(modal));
                                                                        },
                                                                        on_artist_click: move |_| {
                                                                            open_catalog_artist(artist_id_click.clone(), artist_name_click.clone());
                                                                        },
                                                                        on_album_click: {
                                                                            let aid = track.album_id.clone();
                                                                            let atitle = track.album_title.clone().unwrap_or_default();
                                                                            let aartist = track.artist.clone();
                                                                            let ret = return_artist.clone();
                                                                            move |_| {
                                                                                if let Some(ref id) = aid {
                                                                                    open_catalog_album(
                                                                                        id.clone(),
                                                                                        atitle.clone(),
                                                                                        aartist.clone(),
                                                                                        Some(ret.clone()),
                                                                                    );
                                                                                }
                                                                            }
                                                                        },
                                                                        on_search_sources: move |_| {
                                                                            open_source_picker(DownloadQuery::from(track_for_src.to_track()));
                                                                        },
                                                                        on_download: move |_| {
                                                                            handle_auto_download(
                                                                                track_for_dl.id.clone(),
                                                                                DownloadQuery::from(track_for_dl.to_track()),
                                                                            );
                                                                        },
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }

                                        // Artist Albums / EPs / Singles
                                        if !cat.albums.is_empty() {
                                            div { class: "space-y-2.5",
                                                div { class: "flex flex-wrap items-center justify-between gap-2",
                                                    h3 { class: "text-[14px] font-semibold text-beet-text-primary",
                                                        "Albums, EPs & Singles"
                                                    }
                                                    span { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary",
                                                        if !cat.albums_complete || !cat.singles_complete {
                                                            "SHOWING {cat.albums.len()} RELEASES"
                                                        } else {
                                                            "{cat.albums.len()} RELEASES"
                                                        }
                                                    }
                                                }
                                                ul { class: "list-none p-0 space-y-2.5",
                                                    for album in cat.albums.iter() {
                                                        {
                                                            let aid = album.id.clone();
                                                            let is_expanded = expanded_albums.read().contains(&aid);
                                                            let detail = if is_expanded {
                                                                album_cache.read().get(&aid).cloned()
                                                            } else {
                                                                None
                                                            };
                                                            let dl_state = download_states.read().get(&aid).cloned().unwrap_or_default();
                                                            let eff_state = if folder_missing { DownloadRowState::Disabled } else { dl_state };
                                                            let alb_src = album.clone();
                                                            let alb_dl = album.clone();
                                                            let alb_ed = album.clone();
                                                            let return_artist_ed = (cat.artist.id.clone(), cat.artist.name.clone());
                                                            let on_editions = alb_ed.mbid.is_some().then(|| {
                                                                let id_c = alb_ed.id.clone();
                                                                let mbid_c = alb_ed.mbid.clone();
                                                                let title_c = alb_ed.title.clone();
                                                                let artist_c = alb_ed.artist.clone();
                                                                let ret_c = return_artist_ed.clone();
                                                                EventHandler::new(move |()| {
                                                                    open_editions_picker(
                                                                        id_c.clone(),
                                                                        mbid_c.clone(),
                                                                        title_c.clone(),
                                                                        artist_c.clone(),
                                                                        Some(ret_c.clone()),
                                                                    );
                                                                })
                                                            });
                                                            let art_id = album.artist_id.clone().unwrap_or_default();
                                                            let art_name = album.artist.clone();
                                                            rsx! {
                                                                li { key: "art-alb-{album.id}",
                                                                    CatalogAlbumRow {
                                                                        album: album.clone(),
                                                                        is_expanded,
                                                                        detail,
                                                                        download_state: eff_state,
                                                                        download_states,
                                                                        acquire_map: acquire_map.clone(),
                                                                        has_folder: download_allowed,
                                                                        on_toggle: move |_| toggle_expand_album(aid.clone()),
                                                                        on_artist_click: move |_| open_catalog_artist(art_id.clone(), art_name.clone()),
                                                                        on_editions,
                                                                        on_search_sources: move |_| {
                                                                            open_source_picker(DownloadQuery::new(vec![]).album(alb_src.to_album()));
                                                                        },
                                                                        on_download: move |_| {
                                                                            handle_auto_download(
                                                                                alb_dl.id.clone(),
                                                                                DownloadQuery::new(vec![]).album(alb_dl.to_album()),
                                                                            );
                                                                        },
                                                                        on_track_acquire: move |t: CatalogTrack| {
                                                                            let req = build_acquire_request(&t);
                                                                            studio.trigger_acquire_and_play(
                                                                                auth,
                                                                                player,
                                                                                req,
                                                                                Some(t.id.clone()),
                                                                            );
                                                                        },
                                                                        on_track_pick_acquire: move |modal: ManualChoiceModalState| {
                                                                            studio.manual_choice_modal.set(Some(modal));
                                                                        },
                                                                        on_track_search_sources: move |t: CatalogTrack| {
                                                                            open_source_picker(DownloadQuery::from(t.to_track()));
                                                                        },
                                                                        on_track_download: move |t: CatalogTrack| {
                                                                            handle_auto_download(t.id.clone(), DownloadQuery::from(t.to_track()));
                                                                        },
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }

                                        if cat.top_tracks.is_empty() && cat.albums.is_empty() {
                                            p { class: "text-center text-[13px] text-beet-text-tertiary py-8",
                                                "No releases listed for this artist."
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        ActiveDetail::CatalogAlbum {
                            album_id: _,
                            title,
                            artist,
                            loading,
                            detail,
                            error,
                            return_to_artist,
                        } => {
                            let back_label = return_to_artist
                                .as_ref()
                                .map(|(_, name)| format!("Back to {name}"))
                                .unwrap_or_else(|| "Back to results".to_string());
                            let return_target = return_to_artist.clone();
                            rsx! {
                                section { class: "rounded-[16px] bg-beet-surface-low border border-beet-border-subtle p-4 sm:p-5 space-y-5",
                                    div { class: "flex items-center justify-between gap-2",
                                        button {
                                            r#type: "button",
                                            class: "inline-flex items-center justify-center gap-1.5 min-h-[36px] py-1.5 px-3 rounded-full bg-beet-surface hover:bg-beet-surface-high border border-beet-border-subtle text-[12px] font-medium text-beet-text-secondary hover:text-beet-text-primary transition-colors cursor-pointer",
                                            onclick: move |_| {
                                                if let Some((ref aid, ref aname)) = return_target {
                                                    open_catalog_artist(aid.clone(), aname.clone());
                                                } else {
                                                    close_detail();
                                                }
                                            },
                                            IconChevronLeft { size: 14 }
                                            span { "{back_label}" }
                                        }
                                        if let Some(ref det) = detail {
                                            span { class: "tabular-nums-mono text-[10px] uppercase tracking-wider px-2.5 py-1 rounded-full bg-beet-surface border border-beet-border-subtle text-beet-text-tertiary",
                                                "{det.album.provider.display_name()}"
                                            }
                                        }
                                    }

                                    if loading {
                                        div { class: "flex flex-col items-center justify-center py-12 gap-3",
                                            div { class: "size-9 animate-spin motion-reduce:animate-none rounded-full border-2 border-beet-border-default border-t-beet-leaf-text" }
                                            p { class: "text-[12px] tabular-nums-mono text-beet-text-tertiary",
                                                "Loading {title}..."
                                            }
                                        }
                                    } else if let Some(err) = error {
                                        div { class: "text-center py-8 space-y-2",
                                            p { class: "text-[14px] font-semibold text-beet-text-primary", "{title}" }
                                            if !artist.trim().is_empty() {
                                                p { class: "text-[12px] text-beet-text-secondary", "{artist}" }
                                            }
                                            p { class: "text-[13px] text-beet-text-tertiary", "{err}" }
                                        }
                                    } else if let Some(det) = detail {
                                        {
                                            let alb = det.album.clone();
                                            let mut alb_for_facts = alb.clone();
                                            if alb_for_facts.track_count.is_none() && !det.tracks.is_empty() {
                                                alb_for_facts.track_count = Some(det.tracks.len() as u32);
                                            }
                                            let facts = catalog_album_facts(&alb_for_facts);
                                            let alb_art_id = alb.artist_id.clone().unwrap_or_default();
                                            let alb_art_name = alb.artist.clone();
                                            let alb_src = alb.clone();
                                            let alb_src_pick = alb.clone();
                                            let alb_dl = alb.clone();
                                            let alb_ed_id = alb.id.clone();
                                            let alb_ed_mbid = alb.mbid.clone();
                                            let alb_ed_title = alb.title.clone();
                                            let alb_ed_artist = alb.artist.clone();
                                            let alb_ed_ret = return_to_artist.clone();
                                            let alb_dl_state = download_states
                                                .read()
                                                .get(&alb.id)
                                                .cloned()
                                                .unwrap_or_default();
                                            let alb_eff_state = if folder_missing {
                                                DownloadRowState::Disabled
                                            } else {
                                                alb_dl_state
                                            };

                                            rsx! {
                                                // Album header
                                                div { class: "flex flex-col sm:flex-row sm:items-center gap-4 border-b border-beet-border-subtle pb-4",
                                                    AlbumCoverArt {
                                                        key: "detail-alb-cover-{alb.id}",
                                                        cover_url: alb.cover_url.clone(),
                                                        size_class: "w-24 h-24 rounded-[8px]".to_string(),
                                                        icon_size: 28,
                                                    }
                                                    div { class: "flex-grow min-w-0 space-y-1",
                                                        h2 { class: "text-[20px] font-semibold text-beet-text-primary truncate",
                                                            "{alb.title}"
                                                        }
                                                        button {
                                                            r#type: "button",
                                                            class: "text-[14px] text-beet-text-secondary hover:text-beet-leaf-text transition-colors truncate block max-w-full text-left cursor-pointer",
                                                            onclick: move |_| {
                                                                open_catalog_artist(alb_art_id.clone(), alb_art_name.clone());
                                                            },
                                                            "{alb.artist}"
                                                        }
                                                        if let Some(f) = facts {
                                                            p { class: "text-[12px] text-beet-text-tertiary tabular-nums-mono",
                                                                "{f}"
                                                            }
                                                        }
                                                    }
                                                    div { class: "flex flex-wrap items-center gap-1.5 shrink-0",
                                                        button {
                                                            r#type: "button",
                                                            class: "inline-flex items-center justify-center gap-1.5 min-h-[36px] py-1.5 px-3 rounded-full bg-beet-accent-surface hover:bg-beet-accent-surface/80 border border-beet-accent/35 hover:border-beet-accent/60 text-[12px] font-medium text-beet-accent-text transition-colors cursor-pointer",
                                                            aria_label: "Switch album edition",
                                                            title: "Browse pressings and switch edition",
                                                            onclick: move |evt: MouseEvent| {
                                                                evt.stop_propagation();
                                                                open_editions_picker(
                                                                    alb_ed_id.clone(),
                                                                    alb_ed_mbid.clone(),
                                                                    alb_ed_title.clone(),
                                                                    alb_ed_artist.clone(),
                                                                    alb_ed_ret.clone(),
                                                                );
                                                            },
                                                            IconDisc3 { size: 13 }
                                                            span { "Editions" }
                                                        }
                                                        button {
                                                            r#type: "button",
                                                            class: "inline-flex items-center justify-center gap-1.5 min-h-[36px] py-1.5 px-3 rounded-full bg-beet-surface hover:bg-beet-surface-high border border-beet-border-subtle hover:border-beet-border-default text-[12px] font-medium text-beet-text-secondary hover:text-beet-text-primary transition-colors cursor-pointer",
                                                            aria_label: "Search sources",
                                                            title: "Pick source manually",
                                                            onclick: move |evt: MouseEvent| {
                                                                evt.stop_propagation();
                                                                open_source_picker(DownloadQuery::new(vec![]).album(alb_src.to_album()));
                                                            },
                                                            IconSlidersHorizontal { size: 13 }
                                                            span { "Search sources" }
                                                        }
                                                        DownloadIcon {
                                                            state: alb_eff_state,
                                                            on_download: move |_| {
                                                                handle_auto_download(
                                                                    alb_dl.id.clone(),
                                                                    DownloadQuery::new(vec![]).album(alb_dl.to_album()),
                                                                );
                                                            },
                                                            on_pick_source: Some(EventHandler::new(move |_| {
                                                                open_source_picker(DownloadQuery::new(vec![]).album(alb_src_pick.to_album()));
                                                            })),
                                                        }
                                                    }
                                                }

                                                // Ordered Album Tracklist
                                                if det.tracks.is_empty() {
                                                    p { class: "text-center text-[13px] text-beet-text-tertiary py-8",
                                                        "No tracklist available for this release."
                                                    }
                                                } else {
                                                    ul { class: "list-none p-0 space-y-0.5",
                                                        for (idx, track) in det.tracks.iter().enumerate() {
                                                            {
                                                                let track_acq = track.clone();
                                                                let track_src = track.clone();
                                                                let track_src_pick = track.clone();
                                                                let track_dl = track.clone();
                                                                let dl_state = download_states
                                                                    .read()
                                                                    .get(&track.id)
                                                                    .cloned()
                                                                    .unwrap_or_default();
                                                                let eff_state = if folder_missing {
                                                                    DownloadRowState::Disabled
                                                                } else {
                                                                    dl_state
                                                                };
                                                                let key = acquire_key(
                                                                    track.mbid.as_deref(),
                                                                    Some(&track.id),
                                                                    &track.artist,
                                                                    &track.title,
                                                                );
                                                                let acq_entry = acquire_map.get(&key).cloned();
                                                                let stage = acq_entry.as_ref().map(|e| e.badge.clone());
                                                                let manual_choice = acq_entry.and_then(|e| e.manual_choice);
                                                                let in_flight = stage
                                                                    .as_ref()
                                                                    .is_some_and(AcquireStageBadge::is_in_flight);
                                                                let dur = format_catalog_duration(
                                                                    track.duration.as_deref(),
                                                                    track.duration_secs,
                                                                );

                                                                rsx! {
                                                                    li {
                                                                        key: "det-alb-trk-{track.id}-{idx}",
                                                                        class: "relative flex items-center gap-2.5 py-2.5 px-2.5 rounded-[8px] hover:bg-beet-surface/70 transition-colors",
                                                                        TrackIndex {
                                                                            number: (idx + 1) as u32,
                                                                            class: "text-[11px]".to_string(),
                                                                        }
                                                                        div { class: "flex-grow min-w-0 flex items-center gap-2",
                                                                            span { class: "text-[14px] text-beet-text-primary truncate",
                                                                                "{track.title}"
                                                                            }
                                                                            if let Some(ref variant) = track.variant_label {
                                                                                span { class: "shrink-0 px-1.5 py-0.5 rounded-[6px] bg-beet-surface-highest border border-beet-border-subtle tabular-nums-mono text-[10px] text-beet-text-secondary",
                                                                                    "{variant}"
                                                                                }
                                                                            }
                                                                        }
                                                                        if let Some(d) = dur {
                                                                            span { class: "tabular-nums-mono text-[12px] text-beet-text-tertiary shrink-0 hidden sm:block",
                                                                                "{d}"
                                                                            }
                                                                        }
                                                                        div { class: "flex items-center gap-1 shrink-0",
                                                                            AcquireActionPill {
                                                                                stage,
                                                                                manual_choice,
                                                                                recording_mbid: track.mbid.clone(),
                                                                                catalog_id: Some(track.id.clone()),
                                                                                artist: track.artist.clone(),
                                                                                title: track.title.clone(),
                                                                                compact: true,
                                                                                on_acquire: move |_| {
                                                                                    let req = build_acquire_request(&track_acq);
                                                                                    studio.trigger_acquire_and_play(
                                                                                        auth,
                                                                                        player,
                                                                                        req,
                                                                                        Some(track_acq.id.clone()),
                                                                                    );
                                                                                },
                                                                                on_pick_source: move |modal: ManualChoiceModalState| {
                                                                                    studio.manual_choice_modal.set(Some(modal));
                                                                                },
                                                                            }
                                                                            AlbumTrackOverflowActions {
                                                                                track_title: track.title.clone(),
                                                                                download_state: eff_state,
                                                                                on_download: move |_| {
                                                                                    handle_auto_download(
                                                                                        track_dl.id.clone(),
                                                                                        DownloadQuery::from(track_dl.to_track()),
                                                                                    );
                                                                                },
                                                                                on_pick_source: move |_| {
                                                                                    open_source_picker(DownloadQuery::from(track_src.to_track()));
                                                                                },
                                                                                on_pick_source_badge: move |_| {
                                                                                    open_source_picker(DownloadQuery::from(track_src_pick.to_track()));
                                                                                },
                                                                            }
                                                                        }
                                                                        if in_flight {
                                                                            span {
                                                                                class: "beet-seam-light absolute inset-x-2 bottom-0 rounded-full",
                                                                                aria_hidden: "true",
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
                } else if !has_searched() {
                    // Idle State (Never Blank!)
                    div { class: "space-y-6 pt-1",
                        if !idle_ready {
                            div {
                                aria_busy: "true",
                                aria_label: "Loading stations and favorites",
                                class: "space-y-6",
                                section { class: "space-y-3",
                                    div { class: "h-4 w-52 rounded bg-white/[0.06] animate-pulse motion-reduce:animate-none" }
                                    div { class: "grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-3",
                                        for (idx, title_w) in ["w-2/3", "w-3/4", "w-1/2"].into_iter().enumerate() {
                                            div {
                                                key: "srch-skel-mix-{idx}",
                                                class: "flex items-center justify-between gap-3 p-3.5 rounded-[12px] bg-beet-surface border border-beet-border-subtle",
                                                div { class: "min-w-0 flex-1 space-y-2",
                                                    div { class: "h-3.5 {title_w} rounded bg-white/[0.06] animate-pulse motion-reduce:animate-none" }
                                                    div { class: "h-3 w-1/3 rounded bg-white/[0.06] animate-pulse motion-reduce:animate-none" }
                                                }
                                                div { class: "w-9 h-9 rounded-full bg-white/[0.06] animate-pulse motion-reduce:animate-none shrink-0" }
                                            }
                                        }
                                    }
                                }

                                section { class: "space-y-2",
                                    div { class: "h-4 w-32 rounded bg-white/[0.06] animate-pulse motion-reduce:animate-none" }
                                    div { class: "space-y-1.5",
                                        for (idx, (title_w, sub_w)) in [
                                            ("w-2/5", "w-1/4"),
                                            ("w-1/2", "w-1/3"),
                                            ("w-1/3", "w-1/4"),
                                            ("w-2/5", "w-1/3"),
                                        ]
                                        .into_iter()
                                        .enumerate()
                                        {
                                            div {
                                                key: "srch-skel-star-{idx}",
                                                class: "flex items-center gap-3 px-2.5 py-2 rounded-[8px] bg-beet-surface-low border border-beet-border-subtle",
                                                div { class: "w-10 h-10 rounded-[6px] bg-white/[0.06] animate-pulse motion-reduce:animate-none shrink-0" }
                                                div { class: "min-w-0 flex-1 space-y-1.5",
                                                    div { class: "h-3.5 {title_w} rounded bg-white/[0.06] animate-pulse motion-reduce:animate-none" }
                                                    div { class: "h-3 {sub_w} rounded bg-white/[0.06] animate-pulse motion-reduce:animate-none" }
                                                }
                                                div { class: "h-3 w-10 rounded bg-white/[0.06] animate-pulse motion-reduce:animate-none shrink-0" }
                                            }
                                        }
                                    }
                                }
                            }
                        } else {
                            if !mixes.is_empty() {
                                section { class: "space-y-3",
                                    h2 { class: "text-[16px] font-semibold text-beet-text-primary",
                                        "Quick Mood & Seasonal Stations"
                                    }
                                    div { class: "grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-3",
                                        for mix in mixes.iter().take(6) {
                                            {
                                                let slug_play = mix.slug.clone();
                                                let track_word = if mix.track_count == 1 { "TRACK" } else { "TRACKS" };
                                                rsx! {
                                                    article {
                                                        key: "srch-mix-{mix.slug}",
                                                        class: "group relative flex items-center justify-between gap-3 p-3.5 rounded-[12px] bg-beet-surface hover:bg-beet-surface-high border border-beet-border-subtle hover:border-beet-border-default text-left transition-colors",
                                                        div { class: "min-w-0",
                                                            Link {
                                                                to: Route::MixDetailPage { slug: mix.slug.clone() },
                                                                class: "block text-[14px] font-semibold text-beet-text-primary truncate rounded-[4px] after:absolute after:inset-0 after:content-[''] after:rounded-[12px]",
                                                                "{format_mix_title(mix)}"
                                                            }
                                                            p { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary mt-0.5",
                                                                "{mix.track_count} {track_word}"
                                                            }
                                                        }
                                                        button {
                                                            r#type: "button",
                                                            aria_label: format!("Play {}", format_mix_title(mix)),
                                                            class: "relative z-10 min-w-[40px] min-h-[40px] w-[40px] h-[40px] sm:min-w-[36px] sm:min-h-[36px] sm:w-[36px] sm:h-[36px] rounded-full bg-beet-leaf-solid text-beet-leaf-ink flex items-center justify-center shrink-0 hover:scale-105 transition-transform cursor-pointer",
                                                            onclick: move |_| {
                                                                studio.play_contextual_mix(auth, player, slug_play.clone());
                                                            },
                                                            IconPlay { size: 13, filled: true, class: "ml-0.5".to_string() }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }

                            if !starred.is_empty() {
                                section { class: "space-y-2",
                                    h2 { class: "text-[16px] font-semibold text-beet-text-primary",
                                        "Recently Starred"
                                    }
                                    div { class: "space-y-1", role: "list",
                                        for (idx, track) in starred.iter().take(6).enumerate() {
                                            {
                                                let queue = starred.clone();
                                                let t_next = track.clone();
                                                let t_queue = track.clone();
                                                let t_pl = track.clone();
                                                let t_star = track.clone();
                                                let t_rate = track.clone();
                                                let t_inspect = track.clone();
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
                                                        key: "srch-star-{track.id}",
                                                        title: track.title.clone(),
                                                        artist: track.artist.clone(),
                                                        album: track.album.clone(),
                                                        cover_art_url: track.cover_art_url.clone(),
                                                        duration_secs: track.duration_secs,
                                                        is_playing: player.is_track_playing(&track.id),
                                                        state: row_state,
                                                        on_play: move |_| player.play_queue(queue.clone(), idx),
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
                                                        on_album_click: move |album| studio.navigate_to_album(nav, album),
                                                        on_star: move |next| studio.star_track(auth, player, t_star.clone(), next),
                                                        on_rate: move |r| studio.rate_track(auth, player, t_rate.clone(), r),
                                                        on_inspect: move |_| studio.inspect_track(auth, t_inspect.clone()),
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        div { class: "rounded-[12px] bg-beet-surface-low border border-beet-border-subtle px-4 py-3 text-[12px] text-beet-text-secondary",
                            "Type any track, album, or artist to search your library and the remote catalog simultaneously."
                        }
                    }
                } else {
                    // 1. In Your Library (Local Navidrome Artists, Albums, Tracks + Pending Triage)
                    {
                        let show_local_artists = active_filter.shows_artists() && !local_snapshot.artists.is_empty();
                        let show_local_albums = active_filter.shows_albums() && !local_snapshot.albums.is_empty();
                        let show_local_tracks = active_filter.shows_tracks()
                            && (!matching_triage.is_empty() || !local_snapshot.songs.is_empty());
                        let has_visible_local = show_local_artists || show_local_albums || show_local_tracks;

                        if has_visible_local || offline_only {
                            let visible_local_count = (if show_local_artists { local_snapshot.artists.len() } else { 0 })
                                + (if show_local_albums { local_snapshot.albums.len() } else { 0 })
                                + (if show_local_tracks { local_tracks_count } else { 0 });
                            rsx! {
                                section { class: "space-y-4",
                                    div { class: "flex items-center justify-between",
                                        h2 { class: "text-[16px] font-semibold text-beet-text-primary",
                                            "In Your Library"
                                        }
                                        span { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary",
                                            "{visible_local_count} MATCHES"
                                        }
                                    }

                                    // Local Artists
                                    if show_local_artists {
                                        div { class: "space-y-2",
                                            p { class: "tabular-nums-mono text-[11px] uppercase tracking-wider text-beet-text-tertiary",
                                                "Artists"
                                            }
                                            div { class: "grid grid-cols-2 sm:grid-cols-3 lg:grid-cols-4 gap-2.5",
                                                for art in local_snapshot.artists.iter() {
                                                    {
                                                        let aid = art.id.clone();
                                                        rsx! {
                                                            button {
                                                                key: "loc-art-{art.id}",
                                                                r#type: "button",
                                                                class: "flex items-center gap-3 p-2.5 rounded-[12px] bg-beet-surface hover:bg-beet-surface-high border border-beet-border-subtle hover:border-beet-border-default text-left transition-colors cursor-pointer min-w-0",
                                                                onclick: move |_| {
                                                                    nav.push(Route::ArtistDetailPage { id: aid.clone() });
                                                                },
                                                                ArtistAvatar {
                                                                    name: art.name.clone(),
                                                                    picture_url: art.cover_art_url.clone(),
                                                                    size_class: "w-10 h-10 text-[13px]".to_string(),
                                                                }
                                                                div { class: "min-w-0",
                                                                    p { class: "text-[13px] font-semibold text-beet-text-primary truncate",
                                                                        "{art.name}"
                                                                    }
                                                                    p { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary truncate",
                                                                        if art.album_count == 1 {
                                                                            "1 album"
                                                                        } else {
                                                                            "{art.album_count} albums"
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

                                    // Local Albums
                                    if show_local_albums {
                                        div { class: "space-y-2",
                                            p { class: "tabular-nums-mono text-[11px] uppercase tracking-wider text-beet-text-tertiary",
                                                "Albums"
                                            }
                                            div { class: "grid grid-cols-2 sm:grid-cols-4 gap-3",
                                                for alb in local_snapshot.albums.iter().take(if active_filter == SearchFilter::Albums { 8 } else { 4 }) {
                                                    {
                                                        let aid_play = alb.id.clone();
                                                        rsx! {
                                                            article {
                                                                key: "srch-alb-{alb.id}",
                                                                class: "group relative p-2.5 rounded-[12px] bg-beet-surface hover:bg-beet-surface-high border border-beet-border-subtle hover:border-beet-border-default text-left transition-colors space-y-2",
                                                                div { class: "relative aspect-square rounded-[8px] overflow-hidden bg-beet-surface-low flex items-center justify-center",
                                                                    CoverImage {
                                                                        src: alb.cover_art_url.clone(),
                                                                        alt: alb.name.clone(),
                                                                        kind: ArtFallbackKind::Album,
                                                                        icon_size: 24,
                                                                    }
                                                                    button {
                                                                        r#type: "button",
                                                                        aria_label: format!("Play {}", alb.name),
                                                                        class: "hidden [@media(hover:hover)]:md:flex absolute bottom-2 right-2 z-10 min-w-[36px] min-h-[36px] w-[36px] h-[36px] rounded-full bg-beet-leaf-solid text-beet-leaf-ink items-center justify-center opacity-0 group-hover:opacity-100 focus-visible:opacity-100 hover:scale-105 transition-[opacity,transform] shadow-lg cursor-pointer",
                                                                        onclick: move |_| {
                                                                            play_local_album(aid_play.clone());
                                                                        },
                                                                        IconPlay { size: 13, filled: true, class: "ml-0.5".to_string() }
                                                                    }
                                                                }
                                                                div {
                                                                    Link {
                                                                        to: Route::AlbumDetailPage { id: alb.id.clone() },
                                                                        class: "block text-[13px] font-semibold text-beet-text-primary truncate rounded-[4px] after:absolute after:inset-0 after:content-[''] after:rounded-[12px]",
                                                                        "{alb.name}"
                                                                    }
                                                                    p { class: "text-[11px] text-beet-text-secondary truncate", "{alb.artist}" }
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }

                                    // Local Tracks (Triage + Navidrome Songs)
                                    if show_local_tracks {
                                        div { class: "space-y-2",
                                            p { class: "tabular-nums-mono text-[11px] uppercase tracking-wider text-beet-text-tertiary",
                                                "Tracks"
                                            }
                                            div { class: "space-y-1", role: "list", aria_label: "Library matches",
                                                for dt in matching_triage.iter() {
                                                    {
                                                        let t_play = dt.clone();
                                                        let t_next = dt.clone();
                                                        let t_queue = dt.clone();
                                                        let t_pl = dt.clone();
                                                        let t_keep = dt.clone();
                                                        let t_drop = dt.clone();
                                                        let t_rate = dt.clone();
                                                        let t_inspect = dt.clone();
                                                        rsx! {
                                                            TrackRow {
                                                                key: "srch-disc-{dt.id}",
                                                                title: dt.title.clone(),
                                                                artist: dt.artist.clone(),
                                                                album: dt.album.clone(),
                                                                cover_art_url: dt.cover_art_url.clone(),
                                                                is_playing: !dt.id.is_empty() && player.is_track_playing(&dt.id),
                                                                state: TrackRowState::PendingDiscovery {
                                                                    days_remaining: dt.days_remaining,
                                                                    reason_label: dt.reason_label.clone(),
                                                                    rating: dt.rating,
                                                                },
                                                                on_play: move |_| player.play_track(t_play.clone()),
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
                                                                on_album_click: move |album| studio.navigate_to_album(nav, album),
                                                                on_keep: move |_| studio.keep_track(auth, player, t_keep.clone()),
                                                                on_drop: move |_| studio.drop_track(auth, player, t_drop.clone()),
                                                                on_rate: move |r| studio.rate_track(auth, player, t_rate.clone(), r),
                                                                on_inspect: move |_| studio.inspect_track(auth, t_inspect.clone()),
                                                            }
                                                        }
                                                    }
                                                }
                                                for (idx, song) in local_snapshot.songs.iter().enumerate() {
                                                    {
                                                        let all_songs = local_snapshot.songs.clone();
                                                        let t_next = song.clone();
                                                        let t_queue = song.clone();
                                                        let t_pl = song.clone();
                                                        let t_star = song.clone();
                                                        let t_rate = song.clone();
                                                        let t_inspect = song.clone();
                                                        let row_state = if offline_only && !song.is_offline_cached {
                                                            TrackRowState::OfflineUnavailable
                                                        } else {
                                                            TrackRowState::Owned {
                                                                is_offline_cached: song.is_offline_cached,
                                                                starred: song.starred,
                                                                rating: song.rating,
                                                            }
                                                        };
                                                        rsx! {
                                                            TrackRow {
                                                                key: "srch-lib-{song.id}",
                                                                title: song.title.clone(),
                                                                artist: song.artist.clone(),
                                                                album: song.album.clone(),
                                                                cover_art_url: song.cover_art_url.clone(),
                                                                duration_secs: song.duration_secs,
                                                                codec_badge: song.codec_badge.clone(),
                                                                is_playing: player.is_track_playing(&song.id),
                                                                state: row_state,
                                                                on_play: move |_| player.play_queue(all_songs.clone(), idx),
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
                                                                on_album_click: move |album| studio.navigate_to_album(nav, album),
                                                                on_star: move |next| studio.star_track(auth, player, t_star.clone(), next),
                                                                on_rate: move |r| studio.rate_track(auth, player, t_rate.clone(), r),
                                                                on_inspect: move |_| studio.inspect_track(auth, t_inspect.clone()),
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    } else if offline_only && !has_visible_local {
                                        p { class: "text-[13px] text-beet-text-tertiary py-2",
                                            "No matching cached tracks in your library."
                                        }
                                    }
                                }
                            }
                        } else {
                            rsx! {}
                        }
                    }

                    // 2. Catalog Section (Unified Deezer + MusicBrainz)
                    if offline_only {
                        div { class: "rounded-[12px] bg-beet-surface-low border border-beet-border-subtle p-4 flex items-center gap-3 text-[13px] text-beet-text-secondary",
                            IconWifiOff { size: 17, class: "text-beet-leaf-text".to_string() }
                            span { "Remote catalog search is hidden while Offline Only mode is active." }
                        }
                    } else if remote_loading() {
                        div { class: "rounded-[16px] bg-beet-surface-low border border-beet-border-subtle flex flex-col items-center justify-center py-12 gap-3",
                            div { class: "size-9 animate-spin motion-reduce:animate-none rounded-full border-2 border-beet-border-default border-t-beet-leaf-text" }
                            p { class: "text-[12px] tabular-nums-mono text-beet-text-tertiary",
                                "Searching catalog..."
                            }
                        }
                    } else if let Some(ref res) = remote_snapshot {
                        {
                            let show_remote_artists = active_filter.shows_artists() && !remote_artists.is_empty();
                            let show_remote_tracks = active_filter.shows_tracks() && !deduped_remote_tracks.is_empty();
                            let show_remote_albums = active_filter.shows_albums() && !deduped_remote_albums.is_empty();
                            let has_visible_remote = show_remote_artists || show_remote_tracks || show_remote_albums;

                            rsx! {
                                section { class: "rounded-[16px] bg-beet-surface-low border border-beet-border-subtle p-4 sm:p-5 space-y-5",
                                    // Section Header
                                    div { class: "flex flex-wrap items-center justify-between gap-2 border-b border-beet-border-subtle pb-3",
                                        div { class: "flex items-center gap-2.5",
                                            h2 { class: "text-[17px] font-semibold text-beet-text-primary",
                                                "Catalog"
                                            }
                                            span { class: "tabular-nums-mono text-[10px] uppercase tracking-wider px-2 py-0.5 rounded-full bg-beet-surface border border-beet-border-subtle text-beet-text-tertiary",
                                                "{res.provider.display_name()}"
                                            }
                                        }
                                    }

                                    // Subtle fallback notice when MusicBrainz served fallback results
                                    if res.fallback_used {
                                        div { class: "rounded-[8px] bg-beet-surface border border-beet-border-subtle px-3.5 py-2 flex items-center gap-2 text-[12px] text-beet-text-secondary",
                                            IconSparkles { size: 14, class: "text-beet-accent-text".to_string() }
                                            span { "Showing deeper catalog results from MusicBrainz" }
                                        }
                                    }

                                    // Remote Artists strip/grid
                                    if show_remote_artists {
                                        div { class: "space-y-2.5",
                                            div { class: "flex items-center justify-between",
                                                h3 { class: "tabular-nums-mono text-[11px] uppercase tracking-wider text-beet-text-tertiary",
                                                    "Artists"
                                                }
                                                span { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary",
                                                    "{remote_artists.len()}"
                                                }
                                            }
                                            div { class: "grid grid-cols-2 sm:grid-cols-3 lg:grid-cols-4 gap-2.5",
                                                for artist in remote_artists.iter() {
                                                    {
                                                        let aid = artist.id.clone();
                                                        let aname = artist.name.clone();
                                                        let subtitle = artist_subtitle(artist);
                                                        rsx! {
                                                            button {
                                                                key: "cat-art-{artist.id}",
                                                                r#type: "button",
                                                                class: "flex items-center gap-3 p-2.5 rounded-[12px] bg-beet-surface hover:bg-beet-surface-high border border-beet-border-subtle hover:border-beet-border-default text-left transition-colors cursor-pointer min-w-0 group",
                                                                onclick: move |_| open_catalog_artist(aid.clone(), aname.clone()),
                                                                ArtistAvatar {
                                                                    name: artist.name.clone(),
                                                                    picture_url: artist.picture_url.clone(),
                                                                    size_class: "w-11 h-11 text-[13px]".to_string(),
                                                                }
                                                                div { class: "min-w-0",
                                                                    p { class: "text-[13px] font-semibold text-beet-text-primary truncate group-hover:text-beet-leaf-text transition-colors",
                                                                        "{artist.name}"
                                                                    }
                                                                    if let Some(sub) = subtitle {
                                                                        p { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary truncate",
                                                                            "{sub}"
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

                                    // Remote Tracks list
                                    if show_remote_tracks {
                                        div { class: "space-y-2.5",
                                            div { class: "flex items-center justify-between",
                                                h3 { class: "tabular-nums-mono text-[11px] uppercase tracking-wider text-beet-text-tertiary",
                                                    "Tracks"
                                                }
                                                span { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary",
                                                    "{deduped_remote_tracks.len()}"
                                                }
                                            }
                                            ul { class: "list-none p-0 space-y-2",
                                                for (track_idx, track) in deduped_remote_tracks.iter().enumerate() {
                                                    {
                                                        let open_upward = deduped_remote_tracks.len() > 1
                                                            && track_idx >= 1
                                                            && track_idx + 2 >= deduped_remote_tracks.len();
                                                        let track_for_src = track.clone();
                                                        let track_for_dl = track.clone();
                                                        let dl_state = download_states.read().get(&track.id).cloned().unwrap_or_default();
                                                        let eff_state = resolve_catalog_track_download_state(
                                                            dl_state,
                                                            folder_missing,
                                                            &studio.downloads.read(),
                                                            &track.artist,
                                                            &track.title,
                                                        );
                                                        let key = acquire_key(
                                                            track.mbid.as_deref(),
                                                            Some(&track.id),
                                                            &track.artist,
                                                            &track.title,
                                                        );
                                                        let acq_entry = acquire_map.get(&key).cloned();
                                                        let acq_req = build_acquire_request(track);
                                                        let acq_track_id = track.id.clone();
                                                        let art_id = track.artist_id.clone().unwrap_or_default();
                                                        let art_name = track.artist.clone();
                                                        let album_id_opt = track.album_id.clone();
                                                        let album_title_click = track.album_title.clone().unwrap_or_default();
                                                        let album_artist_click = track.artist.clone();

                                                        rsx! {
                                                            li { key: "cat-trk-{track.id}",
                                                                CatalogTrackRow {
                                                                    track: track.clone(),
                                                                    acquire_entry: acq_entry,
                                                                    download_state: eff_state,
                                                                    open_upward,
                                                                    on_acquire_and_play: move |_| {
                                                                        studio.trigger_acquire_and_play(
                                                                            auth,
                                                                            player,
                                                                            acq_req.clone(),
                                                                            Some(acq_track_id.clone()),
                                                                        );
                                                                    },
                                                                    on_pick_acquire_source: move |modal: ManualChoiceModalState| {
                                                                        studio.manual_choice_modal.set(Some(modal));
                                                                    },
                                                                    on_artist_click: move |_| {
                                                                        open_catalog_artist(art_id.clone(), art_name.clone());
                                                                    },
                                                                    on_album_click: move |_| {
                                                                        if let Some(ref aid) = album_id_opt {
                                                                            open_catalog_album(
                                                                                aid.clone(),
                                                                                album_title_click.clone(),
                                                                                album_artist_click.clone(),
                                                                                None,
                                                                            );
                                                                        }
                                                                    },
                                                                    on_search_sources: move |_| {
                                                                        open_source_picker(DownloadQuery::from(track_for_src.to_track()));
                                                                    },
                                                                    on_download: move |_| {
                                                                        handle_auto_download(
                                                                            track_for_dl.id.clone(),
                                                                            DownloadQuery::from(track_for_dl.to_track()),
                                                                        );
                                                                    },
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }

                                    // Remote Albums list
                                    if show_remote_albums {
                                        div { class: "space-y-2.5",
                                            div { class: "flex items-center justify-between",
                                                h3 { class: "tabular-nums-mono text-[11px] uppercase tracking-wider text-beet-text-tertiary",
                                                    "Albums"
                                                }
                                                span { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary",
                                                    "{deduped_remote_albums.len()}"
                                                }
                                            }
                                            ul { class: "list-none p-0 space-y-2.5",
                                                for album in deduped_remote_albums.iter() {
                                                    {
                                                        let aid = album.id.clone();
                                                        let alb_title_open = album.title.clone();
                                                        let alb_artist_open = album.artist.clone();
                                                        let dl_state = download_states.read().get(&aid).cloned().unwrap_or_default();
                                                        let eff_state = if folder_missing { DownloadRowState::Disabled } else { dl_state };
                                                        let alb_src = album.clone();
                                                        let alb_dl = album.clone();
                                                        let alb_ed = album.clone();
                                                        let on_editions = alb_ed.mbid.is_some().then(|| {
                                                            let id_c = alb_ed.id.clone();
                                                            let mbid_c = alb_ed.mbid.clone();
                                                            let title_c = alb_ed.title.clone();
                                                            let artist_c = alb_ed.artist.clone();
                                                            EventHandler::new(move |()| {
                                                                open_editions_picker(
                                                                    id_c.clone(),
                                                                    mbid_c.clone(),
                                                                    title_c.clone(),
                                                                    artist_c.clone(),
                                                                    None,
                                                                );
                                                            })
                                                        });
                                                        let art_id = album.artist_id.clone().unwrap_or_default();
                                                        let art_name = album.artist.clone();

                                                        rsx! {
                                                            li { key: "cat-alb-{album.id}",
                                                                CatalogAlbumRow {
                                                                    album: album.clone(),
                                                                    is_expanded: false,
                                                                    detail: None,
                                                                    download_state: eff_state,
                                                                    download_states,
                                                                    acquire_map: acquire_map.clone(),
                                                                    has_folder: download_allowed,
                                                                    on_toggle: move |_| {
                                                                        open_catalog_album(
                                                                            aid.clone(),
                                                                            alb_title_open.clone(),
                                                                            alb_artist_open.clone(),
                                                                            None,
                                                                        );
                                                                    },
                                                                    on_artist_click: move |_| open_catalog_artist(art_id.clone(), art_name.clone()),
                                                                    on_editions,
                                                                    on_search_sources: move |_| {
                                                                        open_source_picker(DownloadQuery::new(vec![]).album(alb_src.to_album()));
                                                                    },
                                                                    on_download: move |_| {
                                                                        handle_auto_download(
                                                                            alb_dl.id.clone(),
                                                                            DownloadQuery::new(vec![]).album(alb_dl.to_album()),
                                                                        );
                                                                    },
                                                                    on_track_acquire: move |t: CatalogTrack| {
                                                                        let req = build_acquire_request(&t);
                                                                        studio.trigger_acquire_and_play(
                                                                            auth,
                                                                            player,
                                                                            req,
                                                                            Some(t.id.clone()),
                                                                        );
                                                                    },
                                                                    on_track_pick_acquire: move |modal: ManualChoiceModalState| {
                                                                        studio.manual_choice_modal.set(Some(modal));
                                                                    },
                                                                    on_track_search_sources: move |t: CatalogTrack| {
                                                                        open_source_picker(DownloadQuery::from(t.to_track()));
                                                                    },
                                                                    on_track_download: move |t: CatalogTrack| {
                                                                        handle_auto_download(t.id.clone(), DownloadQuery::from(t.to_track()));
                                                                    },
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }

                                    // Empty state for current filter or whole catalog
                                    if !has_visible_remote {
                                        div { class: "text-center text-beet-text-tertiary py-6 text-[13px]",
                                            if res.tracks.is_empty() && res.albums.is_empty() && res.artists.is_empty() {
                                                p { "No catalog matches for \"{trimmed_query}\"." }
                                            } else if active_filter == SearchFilter::Tracks && !res.tracks.is_empty() {
                                                p { "All matching catalog tracks are already in your library." }
                                            } else if active_filter == SearchFilter::Albums && !res.albums.is_empty() {
                                                p { "All matching catalog albums are already in your library." }
                                            } else {
                                                p { "No additional catalog items in this category." }
                                            }
                                        }
                                    }

                                    // Escalation Footer: deeper catalog (MusicBrainz) + Direct Source Search
                                    if !trimmed_query.is_empty() {
                                        div { class: "pt-4 border-t border-beet-border-subtle flex flex-wrap items-center justify-between gap-3 text-[13px] text-beet-text-tertiary",
                                            span { "Didn't find a niche or out-of-print release?" }
                                            div { class: "flex flex-wrap items-center gap-2",
                                                if res.provider == CatalogProvider::Deezer {
                                                    button {
                                                        r#type: "button",
                                                        class: "inline-flex items-center justify-center gap-2 min-h-[36px] py-1.5 px-3.5 rounded-full bg-beet-surface hover:bg-beet-surface-high border border-beet-border-default hover:border-beet-border-strong text-[12px] text-beet-text-secondary hover:text-beet-text-primary font-medium transition-colors cursor-pointer",
                                                        onclick: {
                                                            let q = trimmed_query.clone();
                                                            move |_| {
                                                                cancel_remote_debounce();
                                                                run_remote_search(q.clone(), Some(CatalogProvider::Musicbrainz));
                                                            }
                                                        },
                                                        IconSearch { size: 13 }
                                                        span { "Search deeper catalog (MusicBrainz)" }
                                                    }
                                                }
                                                button {
                                                    r#type: "button",
                                                    class: "inline-flex items-center justify-center gap-2 min-h-[36px] py-1.5 px-3.5 rounded-full bg-beet-surface-high hover:bg-beet-surface-highest border border-beet-border-strong text-[12px] text-beet-text-primary font-medium transition-colors cursor-pointer",
                                                    onclick: {
                                                        let q = trimmed_query.clone();
                                                        move |_| {
                                                            direct_mode.set(true);
                                                            run_direct_search(q.clone());
                                                        }
                                                    },
                                                    IconSlidersHorizontal { size: 13 }
                                                    span { "Search sources directly" }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    } else if !trimmed_query.is_empty() {
                        div { class: "rounded-[16px] bg-beet-surface-low border border-beet-border-subtle p-6 text-center space-y-3",
                            p { class: "text-[13px] text-beet-text-secondary",
                                "No catalog results found for “{trimmed_query}”."
                            }
                            div { class: "flex flex-wrap items-center justify-center gap-2",
                                button {
                                    r#type: "button",
                                    class: "inline-flex items-center justify-center gap-2 min-h-[36px] py-1.5 px-3.5 rounded-full bg-beet-surface hover:bg-beet-surface-high border border-beet-border-default text-[12px] text-beet-text-secondary hover:text-beet-text-primary font-medium transition-colors cursor-pointer",
                                    onclick: {
                                        let q = trimmed_query.clone();
                                        move |_| {
                                            cancel_remote_debounce();
                                            run_remote_search(q.clone(), Some(CatalogProvider::Musicbrainz));
                                        }
                                    },
                                    IconSearch { size: 13 }
                                    span { "Search deeper catalog (MusicBrainz)" }
                                }
                                button {
                                    r#type: "button",
                                    class: "inline-flex items-center justify-center gap-2 min-h-[36px] py-1.5 px-3.5 rounded-full bg-beet-surface-high hover:bg-beet-surface-highest border border-beet-border-strong text-[12px] text-beet-text-primary font-medium transition-colors cursor-pointer",
                                    onclick: {
                                        let q = trimmed_query.clone();
                                        move |_| {
                                            direct_mode.set(true);
                                            run_direct_search(q.clone());
                                        }
                                    },
                                    IconSlidersHorizontal { size: 13 }
                                    span { "Search sources directly" }
                                }
                            }
                        }
                    }
                }
            }

            if let Some(modal) = editions_modal.read().clone() {
                {
                    let modal_artist = modal.artist.clone();
                    let modal_ret = modal.return_to_artist.clone();
                    rsx! {
                        AlbumEditionsPickerModal {
                            album_title: modal.title,
                            album_artist: modal.artist,
                            active_edition_id: Some(modal.album_id),
                            editions: modal.editions,
                            loading: modal.loading,
                            error: modal.error,
                            on_select: move |edition: AlbumEdition| {
                                close_editions();
                                open_catalog_album(
                                    edition.id,
                                    edition.title,
                                    modal_artist.clone(),
                                    modal_ret.clone(),
                                );
                            },
                            on_close: move |_| close_editions(),
                        }
                    }
                }
            }

            // Queued confirmation, auto-download failure, & fallback toasts lifted cleanly above mobile bottom chrome & Studio player bar
            if queued_notice.read().is_some()
                || auto_download_error.read().is_some()
                || !fallback_toasts.read().is_empty()
            {
                div { class: "fixed bottom-[calc(168px+env(safe-area-inset-bottom,0px))] md:bottom-[calc(152px+env(safe-area-inset-bottom,0px))] lg:bottom-[calc(6rem+env(safe-area-inset-bottom,0px))] inset-x-3 sm:inset-x-auto sm:right-[calc(1.25rem+env(safe-area-inset-right,0px))] flex flex-col-reverse gap-2 z-40 w-auto sm:w-80 md:w-96 max-w-[calc(100vw-1.5rem)]",
                    if let Some(err_notice) = auto_download_error.read().clone() {
                        div {
                            role: "alert",
                            class: "bg-beet-surface-high border border-beet-crimson-text/45 rounded-[12px] shadow-xl p-4 relative",
                            button {
                                r#type: "button",
                                aria_label: "Dismiss error notice",
                                class: "absolute top-1.5 right-1.5 min-w-[36px] min-h-[36px] w-[36px] h-[36px] inline-flex items-center justify-center rounded-full text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface-highest/60 transition-colors cursor-pointer",
                                onclick: move |_| auto_download_error.set(None),
                                IconX { size: 15 }
                            }
                            div { class: "pr-11 space-y-1.5",
                                div { class: "text-[13px] font-semibold text-beet-crimson-text leading-snug",
                                    "Could not auto-download {err_notice.item_label}"
                                }
                                div { class: "text-[12px] text-beet-text-secondary leading-snug break-words",
                                    "{err_notice.message}"
                                }
                                button {
                                    r#type: "button",
                                    class: "inline-flex items-center gap-1.5 text-[12px] text-beet-accent-text font-semibold cursor-pointer hover:underline rounded mt-0.5",
                                    onclick: move |_| {
                                        let q = err_notice.query.clone();
                                        auto_download_error.set(None);
                                        open_source_picker(q);
                                    },
                                    IconSlidersHorizontal { size: 12 }
                                    span { "Pick Source" }
                                }
                            }
                        }
                    }
                    if let Some(notice) = queued_notice.read().clone() {
                        div {
                            role: "status",
                            class: "bg-beet-surface-high border border-beet-leaf/40 rounded-[12px] shadow-xl p-4 relative",
                            button {
                                r#type: "button",
                                aria_label: "Dismiss notice",
                                class: "absolute top-1.5 right-1.5 min-w-[36px] min-h-[36px] w-[36px] h-[36px] inline-flex items-center justify-center rounded-full text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface-highest/60 transition-colors cursor-pointer",
                                onclick: move |_| queued_notice.set(None),
                                IconX { size: 15 }
                            }
                            div { class: "flex items-start gap-2.5 pr-11",
                                span { class: "mt-0.5 inline-flex items-center justify-center w-5 h-5 rounded-full bg-beet-leaf-surface border border-beet-leaf/30 text-beet-leaf-text shrink-0",
                                    IconCheck { size: 12 }
                                }
                                div { class: "min-w-0 space-y-1",
                                    p { class: "text-[13px] font-medium text-beet-text-primary leading-snug",
                                        "{notice.message}"
                                    }
                                    if let Some(detail) = notice.detail {
                                        p { class: "text-[11px] tabular-nums-mono text-beet-text-tertiary",
                                            "{detail}"
                                        }
                                    }
                                    button {
                                        r#type: "button",
                                        class: "inline-flex items-center gap-1 text-[12px] text-beet-leaf-text font-semibold cursor-pointer hover:underline rounded mt-0.5",
                                        onclick: move |_| {
                                            studio.open_downloads_drawer();
                                            queued_notice.set(None);
                                        },
                                        "View Transfers"
                                    }
                                }
                            }
                        }
                    }
                    for toast_data in fallback_toasts.read().iter() {
                        FallbackToast {
                            key: "{toast_data.id}",
                            toast: toast_data.clone(),
                            on_pick_source: move |choices: SourceChoices| {
                                deselect_keys.set(Vec::new());
                                let next_gen = source_search_gen.peek().wrapping_add(1);
                                source_search_gen.set(next_gen);
                                download_options.set(Some(choices));
                                source_searching.set(false);
                            },
                            on_dismiss: move |id: String| {
                                fallback_toasts.write().retain(|t| t.id != id);
                            },
                        }
                    }
                }
            }
        }
    }
}

fn auto_dl_batch_id(event: &AutoDownloadEvent) -> &str {
    match event {
        AutoDownloadEvent::Searching { batch_id, .. }
        | AutoDownloadEvent::ScoringResults { batch_id, .. }
        | AutoDownloadEvent::PickedSource { batch_id, .. }
        | AutoDownloadEvent::Downloading { batch_id }
        | AutoDownloadEvent::FallbackToManual { batch_id, .. }
        | AutoDownloadEvent::Failed { batch_id, .. } => batch_id,
    }
}

fn artist_subtitle(artist: &CatalogArtist) -> Option<String> {
    if let Some(d) = artist
        .disambiguation
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(d.to_string());
    }
    artist
        .fan_count
        .filter(|&f| f > 0)
        .map(format_fan_count)
}

fn build_acquire_request(track: &CatalogTrack) -> AcquireAndPlayRequest {
    let duration_s = track
        .duration_secs
        .or_else(|| parse_duration_secs(track.duration.as_deref()));
    AcquireAndPlayRequest {
        artist: track.artist.clone(),
        title: track.title.clone(),
        album: track.album_title.clone(),
        recording_mbid: track.mbid.clone(),
        release_mbid: track.release_mbid.clone(),
        duration_s,
        prefer_fast: true,
    }
}

#[component]
fn ArtistAvatar(name: String, picture_url: Option<String>, size_class: String) -> Element {
    let mut failed_url = use_signal(|| None::<String>);
    let initials = artist_initials(&name);
    let active_url = picture_url
        .map(|u| u.trim().to_string())
        .filter(|u| !u.is_empty() && failed_url.read().as_deref() != Some(u.as_str()));

    rsx! {
        div {
            class: "rounded-full overflow-hidden bg-beet-surface-highest border border-beet-border-subtle flex items-center justify-center shrink-0 font-semibold text-beet-text-secondary {size_class}",
            if let Some(url) = active_url {
                {
                    let failed_target = url.clone();
                    rsx! {
                        img {
                            key: "{url}",
                            src: "{url}",
                            alt: "",
                            class: "w-full h-full object-cover",
                            onerror: move |_| failed_url.set(Some(failed_target.clone())),
                        }
                    }
                }
            } else {
                span { "{initials}" }
            }
        }
    }
}

#[component]
fn AlbumCoverArt(cover_url: Option<String>, size_class: String, icon_size: u32) -> Element {
    let mut failed_url = use_signal(|| None::<String>);
    let active_url = cover_url
        .map(|u| u.trim().to_string())
        .filter(|u| !u.is_empty() && failed_url.read().as_deref() != Some(u.as_str()));

    rsx! {
        div {
            class: "shrink-0 overflow-hidden bg-beet-surface-low border border-beet-border-subtle flex items-center justify-center {size_class}",
            if let Some(url) = active_url {
                {
                    let failed_target = url.clone();
                    rsx! {
                        img {
                            key: "{url}",
                            src: "{url}",
                            alt: "",
                            class: "w-full h-full object-cover",
                            onerror: move |_| failed_url.set(Some(failed_target.clone())),
                        }
                    }
                }
            } else {
                IconDisc3 { size: icon_size, class: "text-beet-text-disabled".to_string() }
            }
        }
    }
}

#[derive(Props, PartialEq, Clone)]
struct CatalogTrackRowProps {
    track: CatalogTrack,
    acquire_entry: Option<AcquireTrackState>,
    download_state: DownloadRowState,
    #[props(default)]
    open_upward: bool,
    on_acquire_and_play: EventHandler<()>,
    on_pick_acquire_source: EventHandler<ManualChoiceModalState>,
    on_artist_click: EventHandler<()>,
    on_album_click: EventHandler<()>,
    on_search_sources: EventHandler<()>,
    on_download: EventHandler<()>,
}

#[component]
fn CatalogTrackRow(props: CatalogTrackRowProps) -> Element {
    let mut failed_url = use_signal(|| None::<String>);
    let mut menu_open = use_signal(|| false);
    let mut menu_trigger_el = use_signal(|| None::<MenuTriggerRef>);
    let track = &props.track;
    let stage = props.acquire_entry.as_ref().map(|e| e.badge.clone());
    let manual_choice = props
        .acquire_entry
        .as_ref()
        .and_then(|e| e.manual_choice.clone());
    let in_flight = stage.as_ref().is_some_and(AcquireStageBadge::is_in_flight);
    let duration = format_catalog_duration(track.duration.as_deref(), track.duration_secs);
    let active_cover_url = track
        .cover_url
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty() && failed_url.read().as_deref() != Some(*u))
        .map(str::to_string);

    let mbid_for_pick = track.mbid.clone();
    let catalog_id_for_pick = Some(track.id.clone());
    let artist_for_pick = track.artist.clone();
    let title_for_pick = track.title.clone();

    let trigger_primary = {
        let stage = stage.clone();
        let manual_choice = manual_choice.clone();
        let on_acquire = props.on_acquire_and_play;
        let on_pick = props.on_pick_acquire_source;
        let mbid = mbid_for_pick.clone();
        let catalog_id = catalog_id_for_pick.clone();
        let artist = artist_for_pick.clone();
        let title = title_for_pick.clone();
        move |evt: MouseEvent| {
            evt.stop_propagation();
            match &stage {
                Some(s) if s.is_in_flight() => {}
                Some(AcquireStageBadge::NeedsManualChoice { .. }) => {
                    if let Some((search_id, groups)) = manual_choice.clone() {
                        on_pick.call(ManualChoiceModalState {
                            recording_mbid: mbid.clone(),
                            catalog_id: catalog_id.clone(),
                            artist: artist.clone(),
                            title: title.clone(),
                            search_id,
                            groups,
                        });
                    }
                }
                _ => on_acquire.call(()),
            }
        }
    };
    let on_art_click = trigger_primary.clone();
    let on_title_click = trigger_primary;
    let has_folder = !matches!(props.download_state, DownloadRowState::Disabled);
    let show_download_badge = !matches!(
        props.download_state,
        DownloadRowState::Idle | DownloadRowState::Disabled
    );

    rsx! {
        div {
            class: "relative rounded-[8px] border border-transparent hover:bg-beet-surface-low transition-colors duration-150 group flex items-center gap-2.5 sm:gap-3 px-2.5 sm:px-3 py-2 min-h-[56px]",

            // Cover art with 1-tap Acquire & Play surface
            button {
                r#type: "button",
                class: "relative w-10 h-10 sm:w-11 sm:h-11 shrink-0 bg-beet-surface border border-beet-border-subtle rounded-[6px] flex items-center justify-center overflow-hidden cursor-pointer disabled:cursor-default",
                aria_label: "Acquire and play {track.title}",
                disabled: in_flight,
                onclick: on_art_click,
                if let Some(url) = active_cover_url {
                    {
                        let failed_target = url.clone();
                        rsx! {
                            img {
                                key: "{url}",
                                src: "{url}",
                                alt: "",
                                class: "w-full h-full object-cover",
                                onerror: move |_| failed_url.set(Some(failed_target.clone())),
                            }
                        }
                    }
                } else {
                    IconMusic { size: 18, class: "text-beet-text-disabled".to_string() }
                }
                if !in_flight {
                    span { class: "absolute inset-0 bg-beet-canvas/45 sm:bg-beet-canvas/65 opacity-0 group-hover:opacity-100 [@media(hover:none)]:opacity-100 [@media(pointer:coarse)]:opacity-100 transition-opacity flex items-center justify-center text-beet-leaf-text",
                        IconPlay { size: 15, filled: true, class: "ml-0.5".to_string() }
                    }
                }
            }

            // Track title (clickable primary action), variant badge, clickable artist & album
            div { class: "flex-1 min-w-0",
                div { class: "flex items-center gap-2 min-w-0",
                    button {
                        r#type: "button",
                        disabled: in_flight,
                        class: "text-[14px] sm:text-[15px] font-medium leading-[1.35] text-beet-text-primary truncate group-hover:text-beet-leaf-text transition-colors text-left cursor-pointer disabled:cursor-default",
                        onclick: on_title_click,
                        "{track.title}"
                    }
                    if let Some(ref variant) = track.variant_label {
                        span { class: "shrink-0 px-1.5 py-0.5 rounded-[6px] bg-beet-surface-highest border border-beet-border-subtle tabular-nums-mono text-[10px] font-medium text-beet-text-secondary",
                            "{variant}"
                        }
                    }
                }
                div { class: "flex items-center gap-1.5 mt-0.5 min-w-0 text-[12px] sm:text-[13px] text-beet-text-secondary",
                    button {
                        r#type: "button",
                        class: "truncate hover:text-beet-text-primary hover:underline transition-colors cursor-pointer text-left max-w-full",
                        onclick: move |evt| {
                            evt.stop_propagation();
                            props.on_artist_click.call(());
                        },
                        "{track.artist}"
                    }
                    if let Some(ref album_title) = track.album_title {
                        span { class: "hidden sm:inline text-beet-text-disabled shrink-0", "·" }
                        if track.album_id.is_some() {
                            button {
                                r#type: "button",
                                class: "hidden sm:inline text-[12px] text-beet-text-tertiary truncate hover:text-beet-text-primary hover:underline transition-colors cursor-pointer text-left min-w-0",
                                onclick: move |evt| {
                                    evt.stop_propagation();
                                    props.on_album_click.call(());
                                },
                                "{album_title}"
                            }
                        } else {
                            span { class: "hidden sm:inline text-[12px] text-beet-text-tertiary truncate min-w-0",
                                "{album_title}"
                            }
                        }
                    }
                }
            }

            // Duration
            if let Some(dur) = duration {
                span { class: "hidden sm:block text-[12px] tabular-nums-mono text-beet-text-tertiary whitespace-nowrap shrink-0",
                    "{dur}"
                }
            }

            // Calm right actions: single primary Acquire & Play pill + unified `...` overflow menu
            div { class: "flex items-center gap-1.5 shrink-0",
                AcquireActionPill {
                    stage,
                    manual_choice,
                    recording_mbid: mbid_for_pick,
                    catalog_id: catalog_id_for_pick,
                    artist: artist_for_pick,
                    title: title_for_pick,
                    compact: false,
                    on_acquire: props.on_acquire_and_play,
                    on_pick_source: props.on_pick_acquire_source,
                }

                if show_download_badge {
                    DownloadIcon {
                        state: props.download_state.clone(),
                        on_download: props.on_download,
                        on_pick_source: Some(props.on_search_sources),
                    }
                }

                div {
                    class: "relative",
                    button {
                        r#type: "button",
                        aria_haspopup: "menu",
                        aria_expanded: if menu_open() { "true" } else { "false" },
                        aria_label: format!("More options for {}", track.title),
                        title: "More options",
                        class: "min-w-[36px] min-h-[36px] w-[36px] h-[36px] rounded-[8px] inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface-high transition-colors cursor-pointer",
                        onmounted: move |evt| menu_trigger_el.set(Some(MenuTriggerRef(evt.data()))),
                        onkeydown: move |evt: KeyboardEvent| {
                            if evt.key() == Key::ArrowDown && !menu_open() {
                                evt.prevent_default();
                                evt.stop_propagation();
                                menu_open.set(true);
                            } else if evt.key() == Key::Escape && menu_open() {
                                evt.prevent_default();
                                evt.stop_propagation();
                                menu_open.set(false);
                                restore_focus_to_trigger(menu_trigger_el.read().clone());
                            }
                        },
                        onclick: move |evt: MouseEvent| {
                            evt.stop_propagation();
                            menu_open.toggle();
                        },
                        IconMoreHorizontal { size: 16 }
                    }

                    if menu_open() {
                        {
                            let menu_pos = if props.open_upward {
                                "bottom-full mb-1"
                            } else {
                                "top-full mt-1"
                            };
                            rsx! {
                                StudioMenu {
                                    aria_label: format!("More options for {}", track.title),
                                    popover_class: format!("absolute right-0 {menu_pos} z-50 w-56"),
                                    trigger_el: menu_trigger_el.read().clone(),
                                    on_close: move |_| menu_open.set(false),

                                    button {
                                        r#type: "button",
                                        role: "menuitem",
                                        class: "w-full flex items-center gap-2.5 px-2.5 py-2 rounded-[8px] min-h-[38px] text-[13px] text-beet-text-primary hover:bg-beet-surface-highest text-left cursor-pointer transition-colors",
                                        onclick: move |_| {
                                            menu_open.set(false);
                                            props.on_search_sources.call(());
                                        },
                                        IconSlidersHorizontal { size: 14, class: "text-beet-text-secondary".to_string() }
                                        span { "Pick source manually" }
                                    }

                                    if has_folder {
                                        button {
                                            r#type: "button",
                                            role: "menuitem",
                                            class: "w-full flex items-center gap-2.5 px-2.5 py-2 rounded-[8px] min-h-[38px] text-[13px] text-beet-text-primary hover:bg-beet-surface-highest text-left cursor-pointer transition-colors",
                                            onclick: move |_| {
                                                menu_open.set(false);
                                                props.on_download.call(());
                                            },
                                            IconDownload { size: 14, class: "text-beet-text-secondary".to_string() }
                                            span { "Download to library" }
                                        }
                                    } else {
                                        div { class: "px-2.5 py-2 text-[11px] text-beet-text-tertiary",
                                            "Configure your music library folder in Settings to download directly."
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // Seam-light while Acquire & Play is active
            if in_flight {
                span {
                    class: "beet-seam-light absolute inset-x-3 bottom-0 rounded-full",
                    aria_hidden: "true",
                }
            }
        }
    }
}

#[component]
fn AlbumTrackOverflowActions(
    track_title: String,
    download_state: DownloadRowState,
    on_download: EventHandler<()>,
    on_pick_source: EventHandler<()>,
    on_pick_source_badge: EventHandler<()>,
) -> Element {
    let mut menu_open = use_signal(|| false);
    let mut trigger_el = use_signal(|| None::<MenuTriggerRef>);
    let has_folder = !matches!(download_state, DownloadRowState::Disabled);
    let show_badge = !matches!(
        download_state,
        DownloadRowState::Idle | DownloadRowState::Disabled
    );

    rsx! {
        if show_badge {
            DownloadIcon {
                state: download_state,
                on_download,
                on_pick_source: Some(on_pick_source_badge),
            }
        }
        div { class: "relative",
            button {
                r#type: "button",
                aria_haspopup: "menu",
                aria_expanded: if menu_open() { "true" } else { "false" },
                aria_label: format!("More options for {track_title}"),
                title: "More options",
                class: "min-w-[36px] min-h-[36px] w-[36px] h-[36px] rounded-[8px] inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface-high transition-colors cursor-pointer",
                onmounted: move |evt| trigger_el.set(Some(MenuTriggerRef(evt.data()))),
                onclick: move |evt: MouseEvent| {
                    evt.stop_propagation();
                    menu_open.toggle();
                },
                IconMoreHorizontal { size: 15 }
            }
            if menu_open() {
                StudioMenu {
                    aria_label: format!("More options for {track_title}"),
                    popover_class: "absolute right-0 top-full mt-1 z-50 w-52".to_string(),
                    trigger_el: trigger_el.read().clone(),
                    on_close: move |_| menu_open.set(false),
                    if has_folder {
                        button {
                            r#type: "button",
                            role: "menuitem",
                            class: "w-full flex items-center gap-2.5 px-2.5 py-2 rounded-[8px] min-h-[38px] text-[13px] text-beet-text-primary hover:bg-beet-surface-highest text-left cursor-pointer transition-colors",
                            onclick: move |_| {
                                menu_open.set(false);
                                on_download.call(());
                            },
                            IconDownload { size: 14, class: "text-beet-text-secondary".to_string() }
                            span { "Download to library" }
                        }
                    }
                    button {
                        r#type: "button",
                        role: "menuitem",
                        class: "w-full flex items-center gap-2.5 px-2.5 py-2 rounded-[8px] min-h-[38px] text-[13px] text-beet-text-primary hover:bg-beet-surface-highest text-left cursor-pointer transition-colors",
                        onclick: move |_| {
                            menu_open.set(false);
                            on_pick_source.call(());
                        },
                        IconSlidersHorizontal { size: 14, class: "text-beet-text-secondary".to_string() }
                        span { "Pick source manually" }
                    }
                }
            }
        }
    }
}

#[derive(Props, PartialEq, Clone)]
struct AcquireActionPillProps {
    stage: Option<AcquireStageBadge>,
    manual_choice: Option<(String, Vec<shared::download::DownloadableGroup>)>,
    recording_mbid: Option<String>,
    catalog_id: Option<String>,
    artist: String,
    title: String,
    compact: bool,
    on_acquire: EventHandler<()>,
    on_pick_source: EventHandler<ManualChoiceModalState>,
}

#[component]
fn AcquireActionPill(props: AcquireActionPillProps) -> Element {
    let h_cls = if props.compact {
        "min-h-[36px] py-1.5 px-2.5"
    } else {
        "min-h-[36px] py-1.5 px-3"
    };
    match &props.stage {
        Some(stage) if stage.is_in_flight() => rsx! {
            span {
                class: "inline-flex items-center gap-1.5 {h_cls} rounded-full bg-beet-accent-surface border border-beet-accent/35 text-beet-accent-text tabular-nums-mono text-[10px] font-semibold uppercase tracking-wide shrink-0",
                IconLoader { size: 12 }
                span { "{stage.badge_label()}" }
            }
        },
        Some(AcquireStageBadge::NeedsManualChoice { message }) => {
            let tip = message
                .clone()
                .unwrap_or_else(|| "Pick a source".to_string());
            let manual_choice = props.manual_choice.clone();
            let mbid = props.recording_mbid.clone();
            let catalog_id = props.catalog_id.clone();
            let artist = props.artist.clone();
            let title = props.title.clone();
            rsx! {
                button {
                    r#type: "button",
                    title: "{tip}",
                    class: "inline-flex items-center gap-1.5 {h_cls} rounded-full bg-beet-accent-surface border border-beet-accent/40 text-beet-accent-text hover:bg-beet-accent-solid hover:text-beet-text-primary text-[11px] font-semibold transition-colors cursor-pointer shrink-0",
                    onclick: move |evt: MouseEvent| {
                        evt.stop_propagation();
                        if let Some((search_id, groups)) = manual_choice.clone() {
                            props.on_pick_source.call(ManualChoiceModalState {
                                recording_mbid: mbid.clone(),
                                catalog_id: catalog_id.clone(),
                                artist: artist.clone(),
                                title: title.clone(),
                                search_id,
                                groups,
                            });
                        }
                    },
                    IconSlidersHorizontal { size: 12 }
                    span { "Pick Source" }
                }
            }
        }
        Some(AcquireStageBadge::Failed { message }) => {
            let tip = message
                .clone()
                .unwrap_or_else(|| "Retry Acquire & Play".to_string());
            rsx! {
                button {
                    r#type: "button",
                    title: "{tip}",
                    class: "inline-flex items-center gap-1.5 {h_cls} rounded-full bg-beet-crimson-surface border border-beet-crimson-text/35 text-beet-crimson-text hover:bg-beet-crimson-solid hover:text-beet-text-primary text-[11px] font-semibold transition-colors cursor-pointer shrink-0",
                    onclick: move |evt: MouseEvent| {
                        evt.stop_propagation();
                        props.on_acquire.call(());
                    },
                    IconRefreshCw { size: 12 }
                    span { "Retry" }
                }
            }
        }
        _ => rsx! {
            button {
                r#type: "button",
                aria_label: "Acquire and play",
                title: "Acquire & Play",
                class: "inline-flex items-center gap-1.5 {h_cls} rounded-full bg-beet-leaf-surface border border-beet-leaf/25 text-beet-leaf-text hover:bg-beet-leaf-solid hover:text-beet-leaf-ink text-[11px] font-semibold transition-colors cursor-pointer shrink-0",
                onclick: move |evt: MouseEvent| {
                    evt.stop_propagation();
                    props.on_acquire.call(());
                },
                IconPlay { size: 11, filled: true }
                if !props.compact {
                    span { class: "hidden sm:inline", "Acquire" }
                }
            }
        },
    }
}

#[derive(Props, PartialEq, Clone)]
struct CatalogAlbumRowProps {
    album: CatalogAlbum,
    is_expanded: bool,
    detail: Option<CatalogAlbumDetail>,
    download_state: DownloadRowState,
    download_states: Signal<HashMap<String, DownloadRowState>>,
    acquire_map: HashMap<String, AcquireTrackState>,
    has_folder: bool,
    on_toggle: EventHandler<()>,
    on_artist_click: EventHandler<()>,
    #[props(default)]
    on_editions: Option<EventHandler<()>>,
    on_search_sources: EventHandler<()>,
    on_download: EventHandler<()>,
    on_track_acquire: EventHandler<CatalogTrack>,
    on_track_pick_acquire: EventHandler<ManualChoiceModalState>,
    on_track_search_sources: EventHandler<CatalogTrack>,
    on_track_download: EventHandler<CatalogTrack>,
}

#[component]
fn CatalogAlbumRow(props: CatalogAlbumRowProps) -> Element {
    let mut failed_url = use_signal(|| None::<String>);
    let album = &props.album;
    let facts = catalog_album_facts(album);
    let has_folder = props.has_folder;
    let active_cover_url = album
        .cover_url
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty() && failed_url.read().as_deref() != Some(*u))
        .map(str::to_string);

    rsx! {
        div { class: "space-y-0",
            // Album header row
            div {
                class: "bg-beet-surface hover:bg-beet-surface-high border transition-colors duration-150 flex items-center gap-3 p-3 group cursor-pointer",
                class: if props.is_expanded {
                    "rounded-t-[12px] border-beet-accent/40"
                } else {
                    "rounded-[12px] border-beet-border-subtle hover:border-beet-border-default"
                },
                onclick: move |_| props.on_toggle.call(()),

                // Cover art
                div { class: "w-14 h-14 shrink-0 rounded-[8px] overflow-hidden bg-beet-surface-low border border-beet-border-subtle flex items-center justify-center",
                    if let Some(url) = active_cover_url {
                        {
                            let failed_target = url.clone();
                            rsx! {
                                img {
                                    key: "{url}",
                                    src: "{url}",
                                    alt: "",
                                    class: "w-full h-full object-cover",
                                    onerror: move |_| failed_url.set(Some(failed_target.clone())),
                                }
                            }
                        }
                    } else {
                        IconDisc3 { size: 22, class: "text-beet-text-disabled".to_string() }
                    }
                }

                // Album info
                div { class: "flex-grow min-w-0",
                    p { class: "text-[15px] font-semibold text-beet-text-primary truncate group-hover:text-beet-leaf-text transition-colors",
                        "{album.title}"
                    }
                    button {
                        r#type: "button",
                        class: "text-[13px] text-beet-text-secondary hover:text-beet-leaf-text transition-colors truncate block max-w-full text-left cursor-pointer",
                        onclick: move |evt| {
                            evt.stop_propagation();
                            props.on_artist_click.call(());
                        },
                        "{album.artist}"
                    }
                    if let Some(f) = facts {
                        p { class: "text-[12px] text-beet-text-tertiary tabular-nums-mono mt-0.5 truncate",
                            "{f}"
                        }
                    }
                }

                // Chevron indicator
                svg {
                    class: "w-4 h-4 transition-transform duration-200 shrink-0",
                    class: if props.is_expanded {
                        "rotate-90 text-beet-accent-text"
                    } else {
                        "text-beet-text-tertiary group-hover:text-beet-text-primary"
                    },
                    fill: "none",
                    stroke: "currentColor",
                    stroke_width: "2",
                    view_box: "0 0 24 24",
                    path {
                        stroke_linecap: "round",
                        stroke_linejoin: "round",
                        d: "M8.25 4.5l7.5 7.5-7.5 7.5",
                    }
                }

                // Action buttons: Editions (when MBID available) + Search sources + Download Album
                div { class: "flex items-center gap-2 shrink-0",
                    if let Some(on_editions) = props.on_editions {
                        button {
                            r#type: "button",
                            class: "inline-flex items-center justify-center gap-1 min-h-[36px] py-1.5 px-2.5 rounded-full bg-beet-accent-surface hover:bg-beet-accent-surface/80 border border-beet-accent/35 hover:border-beet-accent/60 text-[11px] font-medium text-beet-accent-text transition-colors cursor-pointer",
                            aria_label: "Choose album edition",
                            title: "Browse pressings and switch edition",
                            onclick: move |evt: MouseEvent| {
                                evt.stop_propagation();
                                on_editions.call(());
                            },
                            IconDisc3 { size: 12 }
                            span { class: "hidden sm:inline", "Editions" }
                        }
                    }

                    button {
                        r#type: "button",
                        class: "min-w-[36px] min-h-[36px] w-[36px] h-[36px] rounded-full inline-flex items-center justify-center hover:bg-beet-surface-highest transition-colors cursor-pointer group/src",
                        aria_label: "Search sources",
                        title: "Pick source manually",
                        onclick: move |evt: MouseEvent| {
                            evt.stop_propagation();
                            props.on_search_sources.call(());
                        },
                        IconSlidersHorizontal {
                            size: 15,
                            class: "text-beet-text-secondary group-hover/src:text-beet-text-primary transition-colors".to_string(),
                        }
                    }

                    DownloadIcon {
                        state: props.download_state.clone(),
                        on_download: props.on_download,
                        on_pick_source: Some(props.on_search_sources),
                    }
                }
            }

            // Expandable Tracklist Panel
            if props.is_expanded {
                div { class: "border-x border-b border-beet-accent/40 rounded-b-[12px] bg-beet-canvas/60 px-3 py-2.5",
                    match &props.detail {
                        None => rsx! {
                            div { class: "flex items-center justify-center py-5 gap-2.5 text-beet-text-tertiary",
                                IconLoader { size: 16, class: "text-beet-leaf-text".to_string() }
                                span { class: "tabular-nums-mono text-[11px]", "Loading tracklist..." }
                            }
                        },
                        Some(detail) if detail.tracks.is_empty() => rsx! {
                            p { class: "text-center text-[12px] text-beet-text-tertiary py-4",
                                "No tracklist available for this release."
                            }
                        },
                        Some(detail) => rsx! {
                            ul { class: "list-none p-0 space-y-0.5",
                                for (idx, track) in detail.tracks.iter().enumerate() {
                                    {
                                        let track_acq = track.clone();
                                        let track_src = track.clone();
                                        let track_src_pick = track.clone();
                                        let track_dl = track.clone();
                                        let dl_state = props
                                            .download_states
                                            .read()
                                            .get(&track.id)
                                            .cloned()
                                            .unwrap_or_default();
                                        let eff_state = if !has_folder {
                                            DownloadRowState::Disabled
                                        } else {
                                            dl_state
                                        };
                                        let key = acquire_key(
                                            track.mbid.as_deref(),
                                            Some(&track.id),
                                            &track.artist,
                                            &track.title,
                                        );
                                        let acq_entry = props.acquire_map.get(&key).cloned();
                                        let stage = acq_entry.as_ref().map(|e| e.badge.clone());
                                        let manual_choice = acq_entry.and_then(|e| e.manual_choice);
                                        let in_flight = stage.as_ref().is_some_and(AcquireStageBadge::is_in_flight);
                                        let dur = format_catalog_duration(track.duration.as_deref(), track.duration_secs);

                                        rsx! {
                                            li {
                                                key: "alb-trk-{track.id}-{idx}",
                                                class: "relative flex items-center gap-2.5 py-2 px-2.5 rounded-[8px] hover:bg-beet-surface/70 transition-colors",
                                                TrackIndex {
                                                    number: (idx + 1) as u32,
                                                    class: "text-[11px]".to_string(),
                                                }
                                                div { class: "flex-grow min-w-0 flex items-center gap-2",
                                                    span { class: "text-[13px] text-beet-text-primary truncate",
                                                        "{track.title}"
                                                    }
                                                    if let Some(ref variant) = track.variant_label {
                                                        span { class: "shrink-0 px-1.5 py-0.5 rounded-[6px] bg-beet-surface-highest border border-beet-border-subtle tabular-nums-mono text-[10px] text-beet-text-secondary",
                                                            "{variant}"
                                                        }
                                                    }
                                                }
                                                if let Some(d) = dur {
                                                    span { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary shrink-0 hidden sm:block",
                                                        "{d}"
                                                    }
                                                }
                                                div { class: "flex items-center gap-1 shrink-0",
                                                    AcquireActionPill {
                                                        stage,
                                                        manual_choice,
                                                        recording_mbid: track.mbid.clone(),
                                                        catalog_id: Some(track.id.clone()),
                                                        artist: track.artist.clone(),
                                                        title: track.title.clone(),
                                                        compact: true,
                                                        on_acquire: move |_| props.on_track_acquire.call(track_acq.clone()),
                                                        on_pick_source: props.on_track_pick_acquire,
                                                    }
                                                    AlbumTrackOverflowActions {
                                                        track_title: track.title.clone(),
                                                        download_state: eff_state,
                                                        on_download: move |_| props.on_track_download.call(track_dl.clone()),
                                                        on_pick_source: move |_| props.on_track_search_sources.call(track_src.clone()),
                                                        on_pick_source_badge: move |_| props.on_track_search_sources.call(track_src_pick.clone()),
                                                    }
                                                }
                                                if in_flight {
                                                    span {
                                                        class: "beet-seam-light absolute inset-x-2 bottom-0 rounded-full",
                                                        aria_hidden: "true",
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

#[derive(Props, PartialEq, Clone)]
pub(crate) struct AlbumEditionsPickerPanelProps {
    pub album_title: String,
    pub album_artist: String,
    #[props(default)]
    pub active_edition_id: Option<String>,
    pub editions: Vec<AlbumEdition>,
    #[props(default)]
    pub loading: bool,
    #[props(default)]
    pub error: Option<String>,
    pub on_select: EventHandler<AlbumEdition>,
    pub on_close: EventHandler<()>,
}

/// Presentational Album Edition Picker card showing each official audio pressing's
/// Title, Disambiguation, Year, Country, Format, and Track Count.
#[component]
pub(crate) fn AlbumEditionsPickerPanel(props: AlbumEditionsPickerPanelProps) -> Element {
    let edition_count = props.editions.len();
    rsx! {
        div {
            class: "w-full max-w-2xl rounded-[16px] bg-beet-surface-low border border-beet-border-subtle shadow-2xl overflow-hidden flex flex-col max-h-[min(85dvh,100%)]",
            onclick: move |evt: MouseEvent| evt.stop_propagation(),

            // Header
            div { class: "px-5 py-4 border-b border-beet-border-subtle flex items-start justify-between gap-4 bg-beet-sunken/40",
                div { class: "min-w-0",
                    span { class: "tabular-nums-mono text-[11px] font-semibold uppercase tracking-wider px-2 py-0.5 rounded-full bg-beet-accent-surface border border-beet-accent/35 text-beet-accent-text inline-block",
                        "SELECT EDITION"
                    }
                    h2 { class: "text-[18px] font-bold tracking-[-0.015em] text-beet-text-primary mt-1.5 truncate",
                        "{props.album_title}"
                    }
                    p { class: "text-[12px] text-beet-text-secondary mt-0.5 truncate",
                        if props.album_artist.trim().is_empty() {
                            "Choose a pressing to load its exact tracklist and release metadata."
                        } else {
                            "{props.album_artist} · Choose a pressing to load its exact tracklist."
                        }
                    }
                }
                button {
                    r#type: "button",
                    aria_label: "Close edition picker",
                    title: "Close",
                    class: "min-w-[36px] min-h-[36px] w-9 h-9 rounded-[8px] inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface-high transition-colors cursor-pointer shrink-0",
                    onclick: move |_| props.on_close.call(()),
                    IconX { size: 18 }
                }
            }

            // Body
            div { class: "p-4 overflow-y-auto space-y-2.5",
                if props.loading {
                    div { class: "py-10 flex items-center justify-center gap-2.5 text-beet-text-tertiary text-[13px]",
                        IconLoader { size: 16, class: "text-beet-leaf-text".to_string() }
                        span { "Loading official audio editions..." }
                    }
                } else if let Some(ref err) = props.error {
                    div { class: "rounded-[8px] bg-beet-crimson-surface border border-beet-crimson-text/30 px-4 py-3 text-[13px] text-beet-crimson-text",
                        "{err}"
                    }
                } else if props.editions.is_empty() {
                    div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-6 text-center space-y-1",
                        p { class: "text-[14px] font-medium text-beet-text-primary",
                            "No alternate audio editions found"
                        }
                        p { class: "text-[12px] text-beet-text-tertiary",
                            "MusicBrainz did not list any additional official audio pressings for this release group."
                        }
                    }
                } else {
                    div {
                        role: "listbox",
                        aria_label: "Available album editions",
                        class: "space-y-2",
                        for edition in props.editions.iter() {
                            {
                                let is_selected = props
                                    .active_edition_id
                                    .as_deref()
                                    .is_some_and(|aid| aid == edition.id);
                                let ed_click = edition.clone();
                                let track_label = if edition.track_count == 1 {
                                    "1 track".to_string()
                                } else {
                                    format!("{} tracks", edition.track_count)
                                };
                                let card_cls = if is_selected {
                                    "bg-beet-leaf-surface/55 border-beet-leaf-solid/50"
                                } else {
                                    "bg-beet-surface hover:bg-beet-surface-high border-beet-border-subtle hover:border-beet-border-default"
                                };
                                rsx! {
                                    button {
                                        key: "ed-{edition.id}",
                                        r#type: "button",
                                        role: "option",
                                        aria_selected: if is_selected { "true" } else { "false" },
                                        class: "w-full text-left rounded-[12px] border p-3.5 transition-colors cursor-pointer {card_cls}",
                                        onclick: move |_| props.on_select.call(ed_click.clone()),
                                        div { class: "flex items-start justify-between gap-3",
                                            div { class: "min-w-0",
                                                p { class: "text-[14px] font-semibold text-beet-text-primary leading-snug break-words",
                                                    "{edition.title}"
                                                }
                                                if let Some(ref disambig) = edition.disambiguation {
                                                    p { class: "text-[12px] text-beet-accent-text mt-0.5 break-words",
                                                        "{disambig}"
                                                    }
                                                }
                                            }
                                            div { class: "flex items-center gap-1.5 shrink-0",
                                                if is_selected {
                                                    span { class: "inline-flex items-center gap-1 px-2 py-0.5 rounded-full bg-beet-leaf-surface border border-beet-leaf-solid/40 text-beet-leaf-text tabular-nums-mono text-[10px] font-semibold uppercase tracking-wide",
                                                        IconCheck { size: 11 }
                                                        span { "Selected" }
                                                    }
                                                }
                                                span { class: "inline-flex items-center px-2.5 py-1 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-primary tabular-nums-mono text-[11px] font-semibold",
                                                    "{track_label}"
                                                }
                                            }
                                        }
                                        div { class: "flex flex-wrap items-center gap-1.5 mt-2.5",
                                            if let Some(ref yr) = edition.year {
                                                span { class: "px-2 py-0.5 rounded-[6px] bg-beet-surface border border-beet-border-subtle tabular-nums-mono text-[11px] text-beet-text-secondary",
                                                    "{yr}"
                                                }
                                            }
                                            if let Some(ref country) = edition.country {
                                                span { class: "px-2 py-0.5 rounded-[6px] bg-beet-surface border border-beet-border-subtle tabular-nums-mono text-[11px] text-beet-text-secondary",
                                                    "{country}"
                                                }
                                            }
                                            if let Some(ref fmt) = edition.format {
                                                span { class: "px-2 py-0.5 rounded-[6px] bg-beet-surface border border-beet-border-subtle tabular-nums-mono text-[11px] text-beet-text-tertiary",
                                                    "{fmt}"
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

            // Footer
            div { class: "px-5 py-3 border-t border-beet-border-subtle bg-beet-sunken/40 flex flex-wrap items-center justify-between gap-2 text-[11px] text-beet-text-tertiary",
                span { class: "tabular-nums-mono uppercase tracking-wide",
                    if edition_count == 1 {
                        "1 AUDIO EDITION"
                    } else {
                        "{edition_count} AUDIO EDITIONS"
                    }
                }
                span { "Audio tracks only (DVD-Video & bonus video discs excluded)" }
            }
        }
    }
}

#[derive(Props, PartialEq, Clone)]
pub(crate) struct AlbumEditionsPickerModalProps {
    pub album_title: String,
    pub album_artist: String,
    #[props(default)]
    pub active_edition_id: Option<String>,
    pub editions: Vec<AlbumEdition>,
    #[props(default)]
    pub loading: bool,
    #[props(default)]
    pub error: Option<String>,
    pub on_select: EventHandler<AlbumEdition>,
    pub on_close: EventHandler<()>,
}

/// Modal wrapper around `AlbumEditionsPickerPanel` using native `<dialog>`
/// for browser focus trapping, `inert` background, Escape handling, and focus return.
#[component]
pub(crate) fn AlbumEditionsPickerModal(props: AlbumEditionsPickerModalProps) -> Element {
    let dialog_id = "album-editions-picker-dialog";
    let shown = use_hook(|| std::rc::Rc::new(std::cell::Cell::new(false)));
    let open = {
        let shown = shown.clone();
        move |_| {
            shown.set(true);
            document::eval(&format!(
                r#"const dialog = document.getElementById("{dialog_id}");
                if (dialog && !dialog.open) {{
                    window["{dialog_id}-return"] = document.activeElement;
                    dialog.showModal();
                }}"#
            ));
        }
    };
    {
        let shown = shown.clone();
        use_drop(move || {
            if shown.get() {
                document::eval(&format!(
                    r#"const dialog = document.getElementById("{dialog_id}");
                    if (dialog && dialog.open) dialog.close();
                    const back = window["{dialog_id}-return"];
                    delete window["{dialog_id}-return"];
                    back?.focus({{ preventScroll: true }});"#
                ));
            }
        });
    }

    rsx! {
        dialog {
            id: "{dialog_id}",
            aria_modal: "true",
            aria_label: "Select album edition",
            class: "m-0 h-full w-full max-h-none max-w-none bg-transparent text-beet-text-primary backdrop:bg-beet-sunken/75 backdrop:backdrop-blur-md",
            onmounted: open,
            oncancel: move |evt| {
                evt.prevent_default();
                props.on_close.call(());
            },
            div {
                class: "flex h-full w-full items-center justify-center pt-[calc(1rem+env(safe-area-inset-top,0px))] pb-[calc(1rem+env(safe-area-inset-bottom,0px))] pl-[calc(1rem+env(safe-area-inset-left,0px))] pr-[calc(1rem+env(safe-area-inset-right,0px))]",
                onclick: move |_| props.on_close.call(()),
                AlbumEditionsPickerPanel {
                    album_title: props.album_title,
                    album_artist: props.album_artist,
                    active_edition_id: props.active_edition_id,
                    editions: props.editions,
                    loading: props.loading,
                    error: props.error,
                    on_select: props.on_select,
                    on_close: props.on_close,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_catalog_track(
        artist: &str,
        title: &str,
        album: Option<&str>,
        variant_label: Option<&str>,
    ) -> CatalogTrack {
        CatalogTrack {
            id: format!("deezer:track:{artist}:{title}"),
            title: title.to_string(),
            artist: artist.to_string(),
            artist_id: None,
            album_id: None,
            album_title: album.map(str::to_string),
            release_date: None,
            duration: Some("3:45".to_string()),
            duration_secs: Some(225),
            mbid: None,
            release_mbid: None,
            cover_url: None,
            variant_label: variant_label.map(str::to_string),
            provider: CatalogProvider::Deezer,
        }
    }

    fn library_session() -> NavidromeSessionInfo {
        NavidromeSessionInfo {
            base_url: "/api/navidrome-proxy".into(),
            username: "listener".into(),
            subsonic_salt: String::new(),
            subsonic_token: String::new(),
            api_version: "1.16.1".into(),
            client_name: "Soulbeet".into(),
            server_version: None,
        }
    }

    #[test]
    fn delayed_library_connection_reconciles_owned_matches_for_an_applied_route() {
        let dom = VirtualDom::new(|| rsx! {});
        dom.in_scope(ScopeId::ROOT, || {
            let route = SearchRouteQuery::from("q=Empty+Walls");
            let mut query = Signal::new(route.q.unwrap());
            let mut session = Signal::new(None);
            let lookup = Memo::new(move || {
                LibraryLookup::current(&query.read(), true, false, false, session())
            });
            let remote = sample_catalog_track("Serj Tankian", "Empty Walls", None, None);
            assert!(lookup().is_none());
            assert!(!LocalTrackIndex::default().matches_remote(&remote));

            // Only the connection changes. No second route or input event.
            session.set(Some(library_session()));
            let key = lookup().unwrap();
            assert_eq!(key.query, "Empty Walls");
            let result = (
                key.clone(),
                NavidromeSearchHits {
                    songs: vec![PlayerTrack {
                        artist: remote.artist.clone(),
                        title: remote.title.clone(),
                        ..Default::default()
                    }],
                    ..Default::default()
                },
            );
            let hits = key.matching_hits(Some(&result)).unwrap();
            let mut index = LocalTrackIndex::default();
            for song in &hits.songs {
                index.insert(&song.artist, &song.title, song.album.as_deref());
            }
            assert_eq!(hits.songs.len(), 1);
            assert!(index.matches_remote(&remote));

            session.set(Some(NavidromeSessionInfo {
                username: "another listener".into(),
                ..library_session()
            }));
            assert!(lookup().unwrap().matching_hits(Some(&result)).is_none());

            session.set(None);
            query.set("  New search  ".into());
            assert!(lookup().is_none());
            session.set(Some(library_session()));
            let next = lookup().unwrap();
            assert_eq!(next.query, "New search");
            assert!(next.matching_hits(Some(&result)).is_none());
        });
    }

    #[test]
    fn connecting_cannot_start_a_cleared_direct_or_offline_lookup() {
        for (query, searched, direct, offline) in [
            ("   ", true, false, false),
            ("Song", false, false, false),
            ("Song", true, true, false),
            ("Song", true, false, true),
        ] {
            let request = LibraryLookup::current(
                query,
                searched,
                direct,
                offline,
                Some(library_session()),
            );
            assert!(request.is_none());
        }
    }

    #[test]
    fn dismissed_and_superseded_details_reject_late_successes_and_errors() {
        let dom = VirtualDom::new(|| rsx! {});
        dom.in_scope(ScopeId::ROOT, || {
            let requests = DetailRequests(Signal::new(0));
            let mut panel = Signal::new(None);
            for outcome in [Ok("discography"), Err("unavailable")] {
                let artist = requests.begin();
                panel.set(Some("artist"));
                requests.dismiss(panel);
                assert!(requests.accept(artist, outcome).is_none());
                assert!(panel.peek().is_none());

                let album = requests.begin();
                panel.set(Some("album"));
                requests.dismiss(panel);
                let newer = requests.begin();
                panel.set(Some("new artist"));
                assert!(requests.accept(album, outcome).is_none());
                assert_eq!(*panel.peek(), Some("new artist"));
                assert_eq!(requests.accept(newer, outcome), Some(outcome));
                let newest = requests.begin();
                assert!(requests.accept(newer, outcome).is_none());
                assert_eq!(requests.accept(newest, outcome), Some(outcome));
            }
        });
    }

    #[test]
    fn dedup_hides_owned_studio_track_across_accents_and_remaster_tags() {
        let mut idx = LocalTrackIndex::default();
        idx.insert("Blue Oyster Cult", "Don't Fear the Reaper", Some("Agents of Fortune"));

        let remote_remaster = sample_catalog_track(
            "Blue Öyster Cult",
            "(Don’t Fear) The Reaper (Remastered 2001)",
            Some("Agents of Fortune"),
            None,
        );
        assert!(idx.matches_remote(&remote_remaster));
    }

    #[test]
    fn dedup_keeps_non_studio_variants_when_only_studio_is_owned() {
        let mut idx = LocalTrackIndex::default();
        idx.insert("Serj Tankian", "Empty Walls", Some("Elect the Dead"));

        let remote_acoustic = sample_catalog_track(
            "Serj Tankian",
            "Empty Walls (Acoustic)",
            Some("Elect the Dead"),
            Some("Acoustic"),
        );
        assert!(!idx.matches_remote(&remote_acoustic));

        let remote_live = sample_catalog_track(
            "Serj Tankian",
            "Empty Walls (Live)",
            Some("Live in Concert"),
            None,
        );
        assert!(!idx.matches_remote(&remote_live));
    }

    #[test]
    fn dedup_hides_owned_album_with_deluxe_suffix() {
        let local = vec![SubsonicAlbumSummary {
            id: "alb-1".into(),
            name: "Agents of Fortune".into(),
            artist: "Blue Oyster Cult".into(),
            song_count: 10,
            year: Some(1976),
            cover_art_url: None,
        }];
        let keys = build_local_album_index(&local);
        let remote = CatalogAlbum {
            id: "deezer:album:123".into(),
            title: "Agents of Fortune (Deluxe Edition)".into(),
            artist: "Blue Öyster Cult".into(),
            artist_id: None,
            release_date: Some("1976-05-21".into()),
            first_release_date: None,
            cover_url: None,
            mbid: None,
            release_types: Some(vec!["Album".into()]),
            track_count: Some(14),
            provider: CatalogProvider::Deezer,
        };
        assert!(is_remote_album_owned(&remote, &keys));
    }

    #[test]
    fn formats_fan_counts_and_album_facts_cleanly() {
        assert_eq!(format_fan_count(1_250_000), "1.2M fans");
        assert_eq!(format_fan_count(42_500), "42.5K fans");
        assert_eq!(format_fan_count(1), "1 fan");
        assert_eq!(format_fan_count(320), "320 fans");

        let alb = CatalogAlbum {
            id: "deezer:album:1".into(),
            title: "Discovery".into(),
            artist: "Daft Punk".into(),
            artist_id: None,
            release_date: Some("2001-03-12".into()),
            first_release_date: None,
            cover_url: None,
            mbid: None,
            release_types: Some(vec!["Album".into()]),
            track_count: Some(14),
            provider: CatalogProvider::Deezer,
        };
        assert_eq!(
            catalog_album_facts(&alb).as_deref(),
            Some("2001 · Album · 14 tracks")
        );
    }

    #[test]
    fn combines_prefill_query_and_extracts_initials() {
        assert_eq!(combine_prefill_query("Daft Punk", "One More Time"), "Daft Punk One More Time");
        assert_eq!(combine_prefill_query("  Daft Punk ", ""), "Daft Punk");
        assert_eq!(combine_prefill_query("", "Discovery"), "Discovery");
        assert_eq!(artist_initials("Daft Punk"), "DP");
        assert_eq!(artist_initials("Enya"), "E");
    }

    #[test]
    fn triage_query_matches_normalized_multi_word_queries() {
        assert!(matches_triage_query(
            "Blue Oyster Reaper",
            "Blue Öyster Cult",
            "(Don't Fear) The Reaper",
            "Agents of Fortune",
        ));
        assert!(matches_triage_query(
            "don't fear fortune",
            "Blue Öyster Cult",
            "(Don’t Fear) The Reaper",
            "Agents of Fortune",
        ));
        assert!(!matches_triage_query(
            "Blue Oyster Godzilla",
            "Blue Öyster Cult",
            "(Don't Fear) The Reaper",
            "Agents of Fortune",
        ));
        assert!(!matches_triage_query(
            "   ",
            "Blue Öyster Cult",
            "(Don't Fear) The Reaper",
            "Agents of Fortune",
        ));
    }

    #[cfg(feature = "server")]
    #[test]
    fn album_editions_picker_renders_pressings_with_badges_and_selection() {
        #[component]
        fn Harness() -> Element {
            let editions = vec![
                AlbumEdition {
                    id: "11111111-1111-4111-8111-111111111111".into(),
                    title: "Agents of Fortune".into(),
                    year: Some("1976".into()),
                    country: Some("US".into()),
                    disambiguation: None,
                    track_count: 10,
                    format: Some("12\" Vinyl".into()),
                    release_group_id: Some("rg-aof".into()),
                },
                AlbumEdition {
                    id: "22222222-2222-4222-8222-222222222222".into(),
                    title: "Agents of Fortune".into(),
                    year: Some("2009".into()),
                    country: Some("GB".into()),
                    disambiguation: Some("2009 Remastered Edition".into()),
                    track_count: 12,
                    format: Some("CD".into()),
                    release_group_id: Some("rg-aof".into()),
                },
                AlbumEdition {
                    id: "33333333-3333-4333-8333-333333333333".into(),
                    title: "Agents of Fortune (Deluxe Edition)".into(),
                    year: Some("2019".into()),
                    country: Some("XW".into()),
                    disambiguation: Some("Deluxe Edition + Bonus Sessions".into()),
                    track_count: 18,
                    format: Some("2xCD".into()),
                    release_group_id: Some("rg-aof".into()),
                },
            ];
            rsx! {
                AlbumEditionsPickerPanel {
                    album_title: "Agents of Fortune".to_string(),
                    album_artist: "Blue Öyster Cult".to_string(),
                    active_edition_id: Some("22222222-2222-4222-8222-222222222222".to_string()),
                    editions,
                    loading: false,
                    error: None,
                    on_select: move |_| {},
                    on_close: move |_| {},
                }
            }
        }

        let mut dom = VirtualDom::new(Harness);
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom).replace("<!-- -->", "");

        assert!(html.contains("SELECT EDITION"));
        assert!(html.contains("Agents of Fortune"));
        assert!(html.contains("Blue Öyster Cult"));
        assert!(html.contains("10 tracks"));
        assert!(html.contains("2009 Remastered Edition"));
        assert!(html.contains("12 tracks"));
        assert!(html.contains("Selected"));
        assert!(html.contains("Deluxe Edition + Bonus Sessions"));
        assert!(html.contains("18 tracks"));
        assert!(html.contains("2xCD"));
        assert!(html.contains("3 AUDIO EDITIONS"));

        if let Ok(dump_path) = std::env::var("SOULBEET_DUMP_EDITION_PICKER_HTML") {
            std::fs::write(dump_path, &html).expect("write edition picker SSR HTML");
        }
    }

    #[cfg(feature = "server")]
    #[test]
    fn album_editions_picker_modal_does_not_nest_duplicate_dialog_roles() {
        let mut dom = VirtualDom::new(|| {
            rsx! {
                AlbumEditionsPickerModal {
                    album_title: "Agents of Fortune".to_string(),
                    album_artist: "Blue Öyster Cult".to_string(),
                    active_edition_id: None,
                    editions: vec![],
                    loading: false,
                    error: None,
                    on_select: move |_| {},
                    on_close: move |_| {},
                }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        assert!(html.contains("<dialog id=\"album-editions-picker-dialog\""), "{html}");
        assert!(html.contains("aria-label=\"Select album edition\""), "{html}");
        assert!(!html.contains("role=\"dialog\""), "{html}");
    }
}
