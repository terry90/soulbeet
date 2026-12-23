//! Unified Single-Box Studio Search: live local library & discovery matches
//! alongside Deezer + MusicBrainz unified catalog search, normalized local-vs-remote
//! deduplication, pages for artists, albums and songs of the catalog, `Download & play`,
//! auto-download across all enabled backends, and a parallel multi-backend manual
//! source picker (`Download options`).

mod library;

use std::collections::{HashMap, HashSet};
use std::fmt::{self, Display, Formatter};
use std::rc::Rc;

use dioxus::dioxus_core::Task;
use dioxus::prelude::*;
use shared::backends::BackendMeta;
use shared::client::NavidromeSessionInfo;
use shared::download::{AcquireAndPlayRequest, DirectSearchScope, DownloadQuery};
use shared::metadata::{
    AlbumEdition, ArtistCatalog, CatalogAlbum, CatalogAlbumDetail, CatalogProvider, CatalogTrack,
    UnifiedCatalogSearch,
};
use shared::search_norm::{
    album_dedup_key, base_song_title_key, canonical_artist_key, classify_track_variant,
    fold_search_text, track_dedup_key, TrackVariantKind,
};
use shared::standing::{has_whole_album, OnItsWay};
use soulbeet_i18n::use_i18n;
use ui::{
    bare_album, friendly_error, use_album_asks, use_folder_answer, use_player, use_search_commands,
    use_system_health, search_for_album, AlbumEditionsPickerModal, CatalogActions, CatalogAlbumPage,
    CatalogArtistPage, CatalogResults, CatalogSlot, CatalogSongPage, DownloadOptions, FolderCheck,
    IconCheck, IconMusic, IconSearch, PlayerTrack, ReleaseKind, SearchBack, SearchCommandSet, SearchField,
    SearchFilter, SearchHead, SearchPrefill, SearchReset, SearchTabs, SystemStatus,
};

use crate::auth::use_auth;
use crate::navidrome_web::{
    fetch_album_tracks, find_albums, search_navidrome, NavidromeSearchHits, SubsonicAlbumSummary,
};
use crate::source_picks::SourcePicks;
use crate::web_player::{acquire_key, use_studio};
use crate::Route;

use library::{LibraryResults, SearchIdle};

const LOCAL_DEBOUNCE_MS: u32 = 120;
const REMOTE_DEBOUNCE_MS: u32 = 250;
const REMOTE_SEARCH_TIMEOUT_MS: u32 = 12_000;
/// Longer than this the catalog does not wait for the library.
const LIBRARY_WAIT_MS: u32 = 1_500;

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

#[derive(Debug, Clone, PartialEq)]
struct EditionsModalState {
    album: CatalogAlbum,
    loading: bool,
    editions: Vec<AlbumEdition>,
    error: Option<String>,
}

/// A page of the catalog over the results. Back leads to the one it was opened from.
#[derive(Debug, Clone, PartialEq)]
struct Page {
    /// Which answer belongs to it.
    request: u64,
    /// The row that gets the focus back.
    opened_by: String,
    /// The tab chosen on the page of an artist.
    releases: Option<ReleaseKind>,
    error: Option<String>,
    shows: PageOf,
}

#[derive(Debug, Clone, PartialEq)]
enum PageOf {
    Artist {
        id: String,
        name: String,
        catalog: Option<ArtistCatalog>,
    },
    Album {
        album: CatalogAlbum,
        tracks: Option<Vec<CatalogTrack>>,
    },
    Song(CatalogTrack),
}

impl PageOf {
    fn name(&self) -> &str {
        match self {
            Self::Artist { name, .. } => name,
            Self::Album { album, .. } => &album.title,
            Self::Song(track) => &track.title,
        }
    }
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
        session: Option<NavidromeSessionInfo>,
    ) -> Option<Self> {
        let query = query.trim();
        if !has_searched || direct || query.is_empty() {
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

/// How many songs the library has of each album.
fn build_local_album_index(albums: &[SubsonicAlbumSummary]) -> HashMap<(String, String), u32> {
    let mut index = HashMap::new();
    for album in albums {
        let songs = index.entry(album_dedup_key(&album.artist, &album.name)).or_default();
        *songs = album.song_count.max(*songs);
    }
    index
}

fn is_remote_album_owned(
    album: &CatalogAlbum,
    local_albums: &HashMap<(String, String), u32>,
) -> bool {
    let songs = local_albums.get(&album_dedup_key(&album.artist, &album.title));
    has_whole_album(songs.copied().unwrap_or(0), album.track_count)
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

/// The library comes above the catalog. When it is late, what is in view keeps its place, so that no
/// finger lands on another row. A row that the library has goes away, so the next one is held, and
/// with all of them gone their list. After a scroll or a touch the place is the listener's.
async fn hold_first_row() {
    let held = document::eval(
        "const panel = document.querySelector('[role=tabpanel][id^=search-]'); \
        const held = [...(panel?.querySelectorAll('[role=listitem]') ?? [])] \
            .map((row) => [row, row.getBoundingClientRect().top]) \
            .filter(([, top]) => top >= 64 && top < innerHeight); \
        if (held.length) { \
            const list = held[0][0].parentElement; \
            held.push([list, list.getBoundingClientRect().top]); \
            let box = list; \
            while (box && !(/auto|scroll/.test(getComputedStyle(box).overflowY) && box.scrollHeight > box.clientHeight)) box = box.parentElement; \
            box ??= document.scrollingElement; \
            const heard = box === document.scrollingElement ? document : box; \
            const moves = ['scroll', 'touchstart']; \
            const end = () => { \
                watch.disconnect(); \
                moves.forEach((move) => heard.removeEventListener(move, end)); \
            }; \
            const watch = new MutationObserver(() => { \
                const still = held.find(([row]) => row.isConnected); \
                const by = still ? still[0].getBoundingClientRect().top - still[1] : 0; \
                if (by) { end(); box.scrollTop += by; } \
            }); \
            watch.observe(panel, { childList: true, subtree: true }); \
            moves.forEach((move) => heard.addEventListener(move, end, { passive: true })); \
            setTimeout(end, 1000); \
        } \
        return true;",
    );
    let _ = held.await;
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
    let t = use_i18n();
    let auth = use_auth();
    let player = use_player();
    let mut studio = use_studio();
    let system_health = use_system_health();
    let nav = use_navigator();
    let search_reset = try_use_context::<SearchReset>();
    let search_prefill = try_use_context::<SearchPrefill>();
    let picks = use_context::<SourcePicks>();
    let (sources, direct_sources) = (picks.album, picks.direct);
    let left_open = use_hook(|| picks.left_open(&query));
    let shown = left_open.as_ref().unwrap_or(&query);

    let initial_q = shown.q.clone().unwrap_or_default();
    let initial_tab = shown
        .tab
        .as_deref()
        .and_then(SearchFilter::from_slug)
        .unwrap_or(SearchFilter::All);
    let initial_direct = shown.mode.as_deref() == Some("direct");
    let initial_scope = if shown.scope.as_deref() == Some("files") {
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
    // The catalog they were asked from, none for the usual one.
    let mut remote_provider = use_hook(|| CopyValue::new(None::<CatalogProvider>));
    let mut pages = use_signal(Vec::<Page>::new);

    let mut album_cache = use_signal::<HashMap<String, CatalogAlbumDetail>>(HashMap::new);
    let mut editions_modal = use_signal(|| None::<EditionsModalState>);
    let editions_requests = DetailRequests(use_signal(|| 0u64));
    let mut editions_cache = use_signal::<HashMap<String, Vec<AlbumEdition>>>(HashMap::new);

    // Enabled download backends, personal library folder, auto-download tracking & multi-backend source picker
    let mut enabled_backends = use_signal::<Vec<BackendMeta>>(Vec::new);
    let folder = use_folder_answer();
    let albums = use_album_asks();
    let mut returned = use_signal(|| None::<String>);
    let mut pressed = use_hook(|| CopyValue::new(None::<String>));

    // Direct Source Search mode (catalog-free P2P / archive search inside the unified Search bar)
    let mut direct_mode = use_signal(move || initial_direct);
    let mut direct_scope = use_signal(move || initial_scope);
    let mut direct_results_scope = use_signal(move || initial_scope);
    let mut direct_selected_backends = picks.direct_services;
    let mut direct_backends_initialized = use_signal(move || {
        direct_sources.is_open_now() && !direct_selected_backends.peek().is_empty()
    });
    let mut direct_error = use_signal(String::new);

    use_effect(move || {
        let asked = search().trim().to_string();
        let is_direct = direct_mode();
        picks.remember_search(SearchRouteQuery {
            q: (!asked.is_empty()).then_some(asked),
            tab: Some(filter_tab().as_slug().to_string()),
            mode: is_direct.then(|| "direct".to_string()),
            scope: (is_direct && direct_results_scope() == DirectSearchScope::Files)
                .then(|| "files".to_string()),
        });
    });

    // Asked on every visit, because the way back from Settings leads here.
    use_hook(|| folder.check());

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
    let mut close_detail = move || {
        close_editions();
        if !pages.peek().is_empty() {
            pages.write().clear();
        }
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
        sources.close();
        direct_sources.close();

        search.set(String::new());
        filter_tab.set(SearchFilter::All);
        has_searched.set(false);
        remote_loading.set(false);
        remote_results.set(None);
        close_detail();
        search_error.set(String::new());
        direct_mode.set(false);
        direct_error.set(String::new());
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

    // Bootstrap can complete after the router has already applied a deep link.
    // Keep library work separate from catalog requests; use_resource drops the
    // old debounce or fetch on change.
    let mut local_delay_ms = use_signal(|| 0u32);
    let library_lookup = use_memo(move || {
        LibraryLookup::current(
            &search.read(),
            has_searched(),
            direct_mode(),
            studio.navidrome_info(),
        )
    });
    // What was found stays while only what is on this device counts.
    let mut found = use_signal(|| None::<(LibraryLookup, NavidromeSearchHits)>);
    use_resource(move || async move {
        let offline = player.offline_only();
        let Some(lookup) = library_lookup().filter(|_| !offline) else {
            return;
        };
        if (found.peek().as_ref()).is_some_and(|(known, _)| *known == lookup) {
            return;
        }
        let delay = *local_delay_ms.peek();
        if delay > 0 {
            sleep_ms(delay).await;
        }
        let hits = search_navidrome(&lookup.session, &lookup.query)
            .await
            .unwrap_or_default();
        hold_first_row().await;
        found.set(Some((lookup, hits)));
    });
    // The catalog waits a moment for the library, which stands above it.
    let library_late = use_resource(move || async move {
        let lookup = library_lookup();
        sleep_ms(LIBRARY_WAIT_MS).await;
        lookup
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

        // What is found stays while the same is asked again.
        let known = (remote_results.peek().as_ref()).is_some_and(|known| known.query == trimmed);
        if !known || *remote_provider.peek() != provider {
            remote_results.set(None);
        }
        remote_provider.set(provider);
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
                        search_error.set(t.search_catalog_timeout().to_string());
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
            remote_loading.set(false);
            remote_results.set(None);
            search_error.set(String::new());
            direct_mode.set(false);
            direct_sources.close();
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
        direct_mode.set(false);
        direct_error.set(String::new());
        sources.close();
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
            remote_provider.set(None);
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
                            search_error.set(t.search_catalog_timeout().to_string());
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
        let applied = last_applied_route_query.peek().clone();
        if applied.as_ref() == Some(&incoming_q) {
            return;
        }
        last_applied_route_query.set(Some(incoming_q.clone()));
        // A page of sources that is open stays, with its search around it, until another is asked.
        let left_open = match applied {
            None => left_open.clone(),
            Some(_) if sources.is_open_now() => picks.left_open(&incoming_q),
            Some(_) => None,
        };
        if left_open.is_none() {
            sources.close();
            if applied.is_none() {
                direct_sources.close();
            }
        }
        let incoming_q = left_open.unwrap_or(incoming_q);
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

    let mut answer_page = move |request: u64, answer: Result<PageOf, String>| {
        // A page that was left in the meantime is not there any more.
        if let Some(page) = pages.write().iter_mut().find(|page| page.request == request) {
            match answer {
                Ok(shows) => page.shows = shows,
                Err(message) => page.error = Some(message),
            }
        }
    };
    let ask_page = use_callback(move |request: u64| {
        let shows = {
            let mut pages = pages.write();
            let Some(page) = pages.iter_mut().find(|page| page.request == request) else {
                return;
            };
            page.error = None;
            page.shows.clone()
        };
        spawn(async move {
            match shows {
                PageOf::Song(_) => {}
                PageOf::Album { album, .. } => {
                    let query = api::AlbumQuery {
                        id: album.id.clone(),
                    };
                    let answer = auth.call(api::find_catalog_album(query)).await;
                    if let Ok(detail) = &answer {
                        album_cache.write().insert(album.id, detail.clone());
                    }
                    let shown = answer.map(|detail| PageOf::Album {
                        album: detail.album,
                        tracks: Some(detail.tracks),
                    });
                    answer_page(request, shown.map_err(|error| friendly_error(&error)));
                }
                PageOf::Artist { id, name, .. } => {
                    let query = api::ArtistCatalogQuery {
                        id: id.clone(),
                        name: Some(name).filter(|name| !name.trim().is_empty()),
                    };
                    let answer = match auth.call(api::find_catalog_artist(query)).await {
                        Ok(Some(catalog)) => Ok(PageOf::Artist {
                            id,
                            name: catalog.artist.name.clone(),
                            catalog: Some(catalog),
                        }),
                        Ok(None) => Err(t.search_no_discography().to_string()),
                        Err(error) => Err(friendly_error(&error)),
                    };
                    answer_page(request, answer);
                }
            }
        });
    });
    let mut open_page = move |shows: PageOf, row: String, known: bool| {
        let request = detail_requests.begin();
        pages.write().push(Page {
            request,
            opened_by: pressed.take().unwrap_or(row),
            releases: None,
            error: None,
            shows,
        });
        if !known {
            ask_page.call(request);
        }
    };
    let open_catalog_artist = use_callback(move |(id, name): (String, String)| {
        if player.offline_only() {
            studio.show_toast(t.search_offline_catalog_err());
            return;
        }
        let row = id.clone();
        let shows = PageOf::Artist {
            id,
            name: name.trim().to_string(),
            catalog: None,
        };
        open_page(shows, row, false);
    });
    let open_catalog_album = use_callback(move |album: CatalogAlbum| {
        if player.offline_only() {
            studio.show_toast(t.search_offline_album_err());
            return;
        }
        let row = album.id.clone();
        let known = album_cache.peek().get(&row).cloned();
        let (album, tracks) = match known {
            Some(detail) => (detail.album, Some(detail.tracks)),
            None => (album, None),
        };
        let known = tracks.is_some();
        open_page(PageOf::Album { album, tracks }, row, known);
    });
    let open_catalog_song = use_callback(move |track: CatalogTrack| {
        let row = track.id.clone();
        open_page(PageOf::Song(track), row, true);
    });
    let go_back = use_callback(move |()| {
        close_editions();
        let left = pages.write().pop();
        returned.set(left.map(|page| page.opened_by));
    });
    // It has the focus once the page below is drawn, and no row takes it later.
    use_effect(move || {
        pages.read();
        if returned.peek().is_some() {
            returned.set(None);
        }
    });

    let open_editions_picker = use_callback(move |album: CatalogAlbum| {
        if player.offline_only() {
            studio.show_toast(t.search_offline_editions_err());
            return;
        }
        let cache_key = album.mbid.clone().unwrap_or_else(|| {
            format!(
                "{}::{}",
                canonical_artist_key(&album.artist),
                shared::search_norm::canonical_album_key(&album.title)
            )
        });
        let request = editions_requests.begin();
        let cached = editions_cache.peek().get(&cache_key).cloned();
        let known = cached.is_some();
        editions_modal.set(Some(EditionsModalState {
            album: album.clone(),
            loading: !known,
            editions: cached.unwrap_or_default(),
            error: None,
        }));
        if known {
            return;
        }
        spawn(async move {
            let named = |name: String| Some(name).filter(|name| !name.trim().is_empty());
            let query = api::AlbumEditionsQuery {
                id: album.mbid.clone(),
                artist: named(album.artist.clone()),
                title: named(album.title.clone()),
            };
            let answer = auth.call(api::find_album_editions(query)).await;
            let Some(answer) = editions_requests.accept(request, answer) else {
                return;
            };
            let (editions, error) = match answer {
                Ok(editions) => {
                    editions_cache.write().insert(cache_key, editions.clone());
                    (editions, None)
                }
                Err(error) => (Vec::new(), Some(friendly_error(&error))),
            };
            editions_modal.set(Some(EditionsModalState {
                album,
                loading: false,
                editions,
                error,
            }));
        });
    });

    let on_its_way = use_memo(move || OnItsWay::of(studio.downloads.read().values()));
    let album_state = move |album: &CatalogAlbum| albums.state(album, &on_its_way.read());
    let download_album = use_callback(move |album: CatalogAlbum| {
        // It may be on its way without having been asked for here.
        let running = matches!(album_state(&album).slot, CatalogSlot::Getting { .. });
        if !running && folder.peek() == FolderCheck::Ready {
            albums.get(album);
        }
    });

    let open_source_picker = use_callback(move |query: DownloadQuery| {
        sources.open(query, enabled_backend_ids(&enabled_backends.peek()));
    });

    let mut run_direct_search = move |raw_query: String| {
        cancel_remote_debounce();
        let trimmed = raw_query.trim().to_string();
        direct_error.set(String::new());
        close_detail();

        if trimmed.is_empty() {
            direct_sources.close();
            return;
        }

        let all_direct: Vec<BackendMeta> = enabled_backends
            .peek()
            .iter()
            .copied()
            .filter(BackendMeta::supports_direct_search)
            .collect();
        let chosen_backends: Vec<BackendMeta> = if !*direct_backends_initialized.peek() {
            // They have not loaded yet, so the page asks for them itself.
            Vec::new()
        } else if all_direct.is_empty() {
            direct_error.set(t.search_no_direct_source().to_string());
            return;
        } else {
            let selected = direct_selected_backends.peek();
            let filtered: Vec<BackendMeta> = all_direct
                .into_iter()
                .filter(|b| selected.contains(b.id))
                .collect();
            if filtered.is_empty() {
                direct_error.set(t.search_select_one_source().to_string());
                return;
            }
            filtered
        };

        let scope = *direct_scope.peek();
        direct_results_scope.set(scope);
        let query = DownloadQuery::direct(trimmed, scope);
        direct_sources.open(query, enabled_backend_ids(&chosen_backends));
    };

    let play_local_album = use_callback(move |album_id: String| {
        if player.offline_only() {
            studio.show_toast(t.library_offline_album_stream());
            return;
        }
        let Some(info) = studio.navidrome_info() else {
            return;
        };
        let choice = player.music_choice();
        spawn(async move {
            if let Ok(mut tracks) = fetch_album_tracks(&info, &album_id).await {
                for t in &mut tracks {
                    studio.apply_curation_overrides(t);
                }
                if !tracks.is_empty() && player.music_choice() == choice {
                    player.play_queue(tracks, 0);
                    player.set_album_source(Some(album_id));
                }
            }
        });
    });
    // An album that has just come is in the library, but the catalog does not know its place there.
    let play_catalog_album = use_callback(move |album: CatalogAlbum| {
        let Some(info) = studio.navidrome_info() else {
            return;
        };
        let choice = player.music_choice();
        spawn(async move {
            let look = |text: String| {
                let info = info.clone();
                async move { find_albums(&info, &text).await.ok() }
            };
            let names = |owned: &SubsonicAlbumSummary| album_dedup_key(&owned.artist, &owned.name);
            let found = search_for_album(&album.artist, &album.title, look, names).await;
            // The one with the most songs, when there are more editions of it.
            let owned = (found.into_iter().flatten()).max_by_key(|owned| owned.song_count);
            match owned {
                Some(owned) if player.music_choice() == choice => play_local_album.call(owned.id),
                Some(_) => {}
                None => studio.show_toast(t.downloads_problem_not_listed()),
            }
        });
    });

    let song_key = |track: &CatalogTrack| {
        let mbid = track.mbid.as_deref();
        acquire_key(mbid, Some(&track.id), &track.artist, &track.title)
    };
    let song_state = move |track: &CatalogTrack| {
        let (states, key) = (studio.acquire_states.read(), song_key(track));
        let asked = states.get(&key).map(|state| (&state.badge, state.job_id.as_deref()));
        let has_come = studio.acquired_songs.read().contains_key(&key);
        let mut state = ui::song_state(&on_its_way.read(), asked, has_come, track);
        // Transfers shows the requests of this page as well.
        state.listed |= asked.is_some();
        state
    };
    let get_song = use_callback(move |(track, play): (CatalogTrack, bool)| {
        let request = build_acquire_request(&track, play);
        studio.trigger_acquire(auth, player, request, Some(track.id), play);
    });
    let actions = CatalogActions {
        song_state: use_callback(move |track| song_state(&track)),
        album_state: use_callback(move |album| album_state(&album)),
        press_song: use_callback(move |track: CatalogTrack| {
            let key = song_key(&track);
            match song_state(&track).slot {
                CatalogSlot::Choose => studio.open_acquire_picker(&key),
                CatalogSlot::Failed => studio.retry_acquire(auth, player, &key),
                CatalogSlot::Ready => {
                    let song = studio.acquired_songs.peek().get(&key).cloned();
                    if let Some(song) = song {
                        player.play_track(song);
                    }
                }
                _ => get_song.call((track, true)),
            }
        }),
        press_album: use_callback(move |album: CatalogAlbum| {
            match (album_state(&album).slot, albums.found(&album.id)) {
                (CatalogSlot::Ready, _) => play_catalog_album.call(album),
                (CatalogSlot::Choose, Some((search_id, found))) => {
                    let query = DownloadQuery::new(vec![]).album(album.to_album());
                    sources.open_found(&search_id, found, query);
                }
                _ => download_album.call(album),
            }
        }),
        get_song,
        get_album: download_album,
        open_song: open_catalog_song,
        open_album: open_catalog_album,
        open_artist: open_catalog_artist,
        editions: Some(open_editions_picker),
        sources: open_source_picker,
        look_up: use_callback(move |(artist, title)| albums.look_up(artist, title)),
        view_transfers: use_callback(move |()| studio.open_downloads_drawer()),
        open_settings: use_callback(move |()| {
            nav.push(Route::settings("library", None));
        }),
        pressed,
        returned,
    };
    use_context_provider(|| actions);

    let search_musicbrainz = use_callback(move |()| {
        let text = search.peek().trim().to_string();
        cancel_remote_debounce();
        close_detail();
        direct_mode.set(false);
        has_searched.set(!text.is_empty());
        run_remote_search(text, Some(CatalogProvider::Musicbrainz));
    });
    let toggle_direct = use_callback(move |()| {
        let next = !*direct_mode.peek();
        cancel_remote_debounce();
        close_detail();
        direct_error.set(String::new());
        direct_mode.set(next);
        let text = search.peek().trim().to_string();
        let known = remote_results.peek().as_ref().is_some_and(|known| known.query == text);
        if !next && !text.is_empty() && !known {
            trigger_immediate_search(text);
        }
    });
    let clear_search = use_callback(move |()| {
        if direct_mode() && !player.offline_only() {
            search.set(String::new());
            direct_sources.close();
            direct_error.set(String::new());
        } else {
            clear_all_state();
        }
    });
    let submit_search = use_callback(move |()| {
        let text = search.peek().clone();
        if direct_mode() && !player.offline_only() {
            run_direct_search(text);
        } else {
            trigger_immediate_search(text);
        }
    });
    let select_tab = use_callback(move |tab: SearchFilter| {
        filter_tab.set(tab);
        let text = search.peek().trim().to_string();
        nav.replace(Route::SearchPage {
            query: SearchRouteQuery {
                q: (!text.is_empty()).then_some(text),
                tab: (tab != SearchFilter::All).then(|| tab.as_slug().to_string()),
                mode: None,
                scope: None,
            },
        });
        close_detail();
    });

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
    let matching_hits =
        (library_lookup.read().as_ref()).and_then(|lookup| lookup.matching_hits(found.read().as_ref()));
    let local_loading = has_searched()
        && !offline_only
        && (!(studio.bootstrap_loaded)()
            || (library_lookup.read().is_some() && matching_hits.is_none()));
    let library_gave_up = library_late.read().as_ref() == Some(&*library_lookup.read());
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
    let (deduped_remote_tracks, deduped_remote_albums) = match &remote_snapshot {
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
            (tracks, albums)
        }
        None => (Vec::new(), Vec::new()),
    };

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
        direct_sources.is_searching()
    } else {
        local_loading || remote_loading()
    };

    let page = pages.read().last().cloned();
    let from = pages.read().iter().rev().nth(1).map(|page| page.shows.name().to_string());
    let back = match from {
        Some(name) => t.search_back_to_name(&name),
        None => t.search_back_to_results().to_string(),
    };

    use_search_commands(SearchCommandSet {
        direct: Some(toggle_direct),
        musicbrainz: (!trimmed_query.is_empty()).then_some(search_musicbrainz),
    });

    // The bar of the page is as low as the view goes.
    let has_bar = sources.is_open() || (in_direct_mode && direct_sources.is_open());

    rsx! {
        div {
            class: "[--page-end:1.5rem] [--page-side:1rem] sm:[--page-side:1.5rem] lg:[--page-side:2rem]",
            // A gap, because a message or a window over the page must not lift the bar.
            class: if has_bar { "min-h-[calc(100%+4rem)] -mb-16 flex flex-col gap-6" } else if in_direct_mode { "space-y-6" },

            if sources.is_open() {
                DownloadOptions {
                    pick: sources,
                    held: (picks.held)(),
                    on_view_transfers: move |_| studio.open_downloads_drawer(),
                }
            } else {
                // On a phone the field lies in the header and the tabs follow it at once.
                div { class: "max-sm:-mt-6",
                    SearchHead { offline_only, direct: in_direct_mode, on_direct: toggle_direct,
                        SearchField {
                            text: search,
                            busy: any_loading,
                            label: if in_direct_mode { t.search_direct_input_aria() } else { t.search_bar_aria() },
                            placeholder: if offline_only {
                                t.search_placeholder_offline()
                            } else if in_direct_mode {
                                t.search_placeholder_direct()
                            } else {
                                t.search_bar_aria()
                            },
                            on_input: move |text: String| {
                                if direct_mode() && !offline_only {
                                    search.set(text);
                                    direct_error.set(String::new());
                                } else {
                                    schedule_live_search(text);
                                }
                            },
                            on_submit: submit_search,
                            on_clear: clear_search,
                        }
                    }
                    if in_direct_mode {
                        div { class: "sm:mt-[12px]",
                            SearchBack {
                                label: t.search_direct_search(),
                                // The head has a Direct search too, which is not the way back.
                                name: t.search_back_to_search(),
                                on_back: toggle_direct,
                            }
                        }
                    } else {
                        SearchTabs { selected: active_filter, on_select: select_tab }
                    }
                }

                if in_direct_mode {
                    // Compact Direct Search Controls Strip (Scope segmented control + source query checkboxes)
                    div { class: "rounded-[12px] bg-beet-surface-low border border-beet-border-subtle px-3 py-2 flex flex-wrap items-center justify-between gap-3",
                        div { class: "flex flex-wrap items-center gap-3",
                            // Scope segmented control: Folders / Albums vs Files / Tracks
                            div {
                                class: "inline-flex items-center p-0.5 rounded-[8px] bg-beet-sunken border border-beet-border-subtle",
                                role: "group",
                                aria_label: t.search_direct_scope_aria(),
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
                                    span { "{t.search_scope_folders()}" }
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
                                    span { "{t.search_scope_files()}" }
                                }
                            }

                            // Toggleable source query checkboxes
                            if !direct_backends.is_empty() {
                                div {
                                    class: "flex flex-wrap items-center gap-1.5",
                                    role: "group",
                                    aria_label: t.search_direct_sources_aria(),
                                    span { class: "text-[11px] tabular-nums-mono font-semibold uppercase tracking-wider text-beet-text-tertiary mr-1",
                                        "{t.search_query_label()}"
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
                                "{t.search_dc_rate_note()}"
                            }
                        }
                    }
                    if folder.get() == FolderCheck::Missing {
                        div { class: "flex flex-wrap items-center justify-between gap-2 rounded-[8px] bg-beet-surface-low border border-beet-border-subtle px-3.5 py-2 text-[12px] text-beet-text-secondary",
                            span { "{t.search_configure_folder_direct()}" }
                            Link {
                                to: Route::settings("library", None),
                                class: "font-semibold text-beet-leaf-text hover:underline shrink-0",
                                "{t.search_open_settings()}"
                            }
                        }
                    }
                    if !direct_error().is_empty() {
                        p { class: "rounded-[8px] bg-beet-crimson-surface border border-beet-crimson-text/30 px-4 py-2.5 text-[13px] text-beet-crimson-text",
                            "{direct_error}"
                        }
                    }
                    if direct_sources.is_open() {
                        DownloadOptions {
                            pick: direct_sources,
                            embedded: true,
                            footer_note: match direct_results_scope() {
                                DirectSearchScope::Folders => t.search_direct_folder_hint(),
                                DirectSearchScope::Files => t.search_direct_file_hint(),
                            },
                            held: (picks.held)(),
                            on_view_transfers: move |_| studio.open_downloads_drawer(),
                        }
                    } else {
                        div { class: "rounded-[16px] bg-beet-surface-low border border-beet-border-subtle p-6 text-center space-y-3",
                            p { class: "text-[14px] font-medium text-beet-text-primary",
                                "{t.search_direct_empty_title()}"
                            }
                            p { class: "text-[13px] text-beet-text-secondary max-w-xl mx-auto",
                                "{t.search_direct_empty_body()}"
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
                                        span { "{t.search_search_sources_for(&trimmed_query)}" }
                                    }
                                }
                            }
                        }
                    }
                } else {
                    div {
                        id: "search-{active_filter.as_slug()}-panel",
                        role: "tabpanel",
                        aria_labelledby: "search-{active_filter.as_slug()}-tab",
                        class: "pt-[20px] sm:pt-[24px] space-y-[24px] sm:space-y-[32px]",
                        match page {
                            Some(Page { request, releases, error, shows, .. }) => rsx! {
                                match shows {
                                    PageOf::Artist { name, catalog, .. } => rsx! {
                                        CatalogArtistPage {
                                            key: "{request}",
                                            name: if name.is_empty() { t.care_field_artist().to_string() } else { name },
                                            catalog,
                                            error,
                                            back,
                                            on_back: go_back,
                                            on_retry: move |()| ask_page.call(request),
                                            releases,
                                            on_releases: move |kind| {
                                                if let Some(page) = pages.write().last_mut() {
                                                    page.releases = kind;
                                                }
                                            },
                                        }
                                    },
                                    PageOf::Album { album, tracks } => rsx! {
                                        CatalogAlbumPage {
                                            key: "{request}",
                                            album,
                                            tracks,
                                            error,
                                            back,
                                            on_back: go_back,
                                            on_retry: move |()| ask_page.call(request),
                                        }
                                    },
                                    PageOf::Song(track) => rsx! {
                                        CatalogSongPage { key: "{request}", track, back, on_back: go_back }
                                    },
                                }
                            },
                            None if !has_searched() => rsx! { SearchIdle {} },
                            None => rsx! {
                                LibraryResults {
                                    filter: active_filter,
                                    offline_only,
                                    pending: matching_triage,
                                    songs: Rc::from(local_snapshot.songs),
                                    albums: local_snapshot.albums,
                                    artists: local_snapshot.artists,
                                    on_play_album: play_local_album,
                                }
                                if !offline_only {
                                    CatalogResults {
                                        filter: active_filter,
                                        found: remote_snapshot.filter(|_| !local_loading || library_gave_up),
                                        searching: remote_loading() || local_loading && !library_gave_up,
                                        error: search_error(),
                                        songs: deduped_remote_tracks,
                                        albums: deduped_remote_albums,
                                        text: trimmed_query.clone(),
                                        on_musicbrainz: search_musicbrainz,
                                    }
                                }
                            },
                        }
                        SystemStatus {
                            health: system_health.get(),
                            navidrome_status: auth.navidrome_status(),
                            loaded: system_health.is_loaded(),
                        }
                    }
                }
            }

            if let Some(modal) = editions_modal.read().clone() {
                AlbumEditionsPickerModal {
                    album_title: modal.album.title.clone(),
                    album_artist: modal.album.artist.clone(),
                    active_edition_id: Some(modal.album.id.clone()),
                    editions: modal.editions,
                    loading: modal.loading,
                    error: modal.error,
                    on_select: move |edition: AlbumEdition| {
                        close_editions();
                        pressed.set(Some(modal.album.id.clone()));
                        let album = bare_album(
                            edition.id,
                            edition.title,
                            modal.album.artist.clone(),
                            CatalogProvider::Musicbrainz,
                        );
                        open_catalog_album.call(album);
                    },
                    on_close: move |_| close_editions(),
                }
            }
        }
    }
}

fn enabled_backend_ids(backends: &[BackendMeta]) -> Vec<String> {
    backends.iter().map(|meta| meta.id.to_string()).collect()
}

fn build_acquire_request(track: &CatalogTrack, play: bool) -> AcquireAndPlayRequest {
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
        // A song that is wanted at once comes from the fastest source.
        prefer_fast: play,
        play_now: Some(play),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ui::AlbumEditionsPickerPanel;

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
                LibraryLookup::current(&query.read(), true, false, session())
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
    fn connecting_cannot_start_a_cleared_or_direct_lookup() {
        for (query, searched, direct) in
            [("   ", true, false), ("Song", false, false), ("Song", true, true)]
        {
            let request =
                LibraryLookup::current(query, searched, direct, Some(library_session()));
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
        let mut remote = CatalogAlbum {
            id: "deezer:album:123".into(),
            title: "Agents of Fortune (Deluxe Edition)".into(),
            artist: "Blue Öyster Cult".into(),
            artist_id: None,
            release_date: Some("1976-05-21".into()),
            first_release_date: None,
            cover_url: None,
            mbid: None,
            release_types: Some(vec!["Album".into()]),
            track_count: Some(10),
            provider: CatalogProvider::Deezer,
        };
        assert!(is_remote_album_owned(&remote, &keys));
        remote.track_count = None;
        assert!(is_remote_album_owned(&remote, &keys));
        // Four songs of it are not in the library.
        remote.track_count = Some(14);
        assert!(!is_remote_album_owned(&remote, &keys));
    }

    #[test]
    fn combines_prefill_query() {
        assert_eq!(combine_prefill_query("Daft Punk", "One More Time"), "Daft Punk One More Time");
        assert_eq!(combine_prefill_query("  Daft Punk ", ""), "Daft Punk");
        assert_eq!(combine_prefill_query("", "Discovery"), "Discovery");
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
