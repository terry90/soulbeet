//! Unified Single-Box Studio Search: live local library & discovery matches
//! alongside the music catalog of the server, normalized local-vs-remote
//! deduplication, pages for artists, albums and songs of the catalog, `Download & play`,
//! auto-download across all enabled backends, and a parallel multi-backend manual
//! source picker (`Download options`).

mod library;

use std::collections::{HashMap, HashSet};
use std::fmt::{self, Display, Formatter};
use std::rc::Rc;

use dioxus::prelude::*;
use shared::backends::BackendMeta;
use shared::catalog_search::{
    in_stages, ArtistPage, CatalogAnswer, CatalogAsk, CatalogTrouble,
};
use shared::client::NavidromeSessionInfo;
use shared::download::{AcquireAndPlayRequest, DirectSearchScope, DownloadQuery};
use shared::metadata::{
    AlbumEdition, ArtistCatalog, CatalogAlbum, CatalogAlbumDetail, CatalogProvider, CatalogTrack,
};
use shared::search_norm::{
    album_dedup_key, base_song_title_key, canonical_artist_key, classify_track_variant,
    fold_search_text, track_dedup_key, TrackVariantKind,
};
use shared::standing::{has_whole_album, OnItsWay};
use soulbeet_i18n::use_i18n;
use ui::{
    catalog_page, edition_album, focus_sources_button, friendly_error, hold_rows,
    search_for_album, use_album_asks, use_catalog_search,
    use_focus_after_press, use_folder_answer, use_player, use_search_commands, use_search_places,
    AlbumEditionsPickerModal, AskedSong, CatalogActions, CatalogAlbumPage, CatalogArtistPage,
    CatalogResults, CatalogSlot, CatalogSongPage, CatalogState, DownloadOptions, FolderCheck, MissedLine,
    PageMiss, Pending, PlayerTrack, ReleaseKind, SearchCommandSet, SearchFilter,
    SearchHead, SearchIn, SearchPrefill, SearchReset, SearchTabs, SourcesPart, SEARCH_PARTS_ID,
};

use crate::auth::use_auth;
use crate::catalog::catalog_miss;
use crate::navidrome_web::{
    fetch_album_tracks, find_albums, search_navidrome, NavidromeSearchHits, SubsonicAlbumSummary,
};
use crate::source_picks::SourcePicks;
use crate::web_player::{acquire_key, use_studio};
use crate::Route;

use library::{LibraryResults, SearchIdle, LIBRARY_HEADING_ID};

const LOCAL_DEBOUNCE_MS: u32 = 120;
const REMOTE_DEBOUNCE_MS: u32 = 250;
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
    miss: Option<PageMiss>,
    /// The tab chosen on the page of an artist.
    releases: Option<ReleaseKind>,
    shows: PageOf,
}

#[derive(Debug, Clone, PartialEq)]
enum PageOf {
    Artist {
        id: String,
        name: String,
        page: ArtistPage,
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

    /// What Sources would look for from this page.
    fn scope(&self) -> Option<DirectSearchScope> {
        match self {
            Self::Artist { .. } => None,
            Self::Album { .. } => Some(DirectSearchScope::Folders),
            Self::Song(_) => Some(DirectSearchScope::Files),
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
        session: Option<NavidromeSessionInfo>,
    ) -> Option<Self> {
        let query = query.trim();
        if !has_searched || query.is_empty() {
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
    let nav = use_navigator();
    let search_reset = try_use_context::<SearchReset>();
    let search_prefill = try_use_context::<SearchPrefill>();
    let picks = use_context::<SourcePicks>();
    let (sources, direct) = (picks.album, picks.direct);
    let left_open = use_hook(|| picks.left_open(&query));
    let shown = left_open.as_ref().unwrap_or(&query);

    let initial_q = shown.q.clone().unwrap_or_default();
    let initial_tab = shown
        .tab
        .as_deref()
        .and_then(SearchFilter::from_slug)
        .unwrap_or(SearchFilter::All);
    let initial_direct = shown.mode.as_deref() == Some("direct");

    let mut search = use_signal(move || initial_q);
    let mut filter_tab = use_signal(move || initial_tab);
    let mut has_searched = use_signal(|| false);

    let detail_requests = DetailRequests(use_signal(|| 0u64));
    let catalog = use_catalog_search::<CatalogAnswer>(use_callback(move |(ask, seen): (CatalogAsk, u32)| {
        let query = api::UnifiedSearchQuery {
            query: ask.query,
            provider: ask.provider,
            limit: None,
            seen: Some(seen),
        };
        let answer = auth.call(api::search_unified(query));
        Box::pin(async move {
            let answer = answer.await.map_err(|error| catalog_miss(&error))?;
            Ok(answer.into())
        }) as Pending<_>
    }));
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

    // Search looks in Sources. Music stays as it is meanwhile, only hidden.
    let mut in_sources = use_signal(move || initial_direct);
    // The step before it in the history is the search it was entered from.
    let mut stepped = use_hook(|| CopyValue::new(false));

    use_effect(move || {
        let asked = search().trim().to_string();
        let is_direct = in_sources();
        picks.remember_search(SearchRouteQuery {
            q: (!asked.is_empty()).then_some(asked),
            tab: Some(filter_tab().as_slug().to_string()),
            mode: is_direct.then(|| "direct".to_string()),
            scope: None,
        });
    });

    // Asked on every visit, because the way back from Settings leads here.
    use_hook(|| folder.check());

    // Fetch enabled download backends dynamically
    use_future(move || async move {
        if let Ok(backends) = auth.call(api::get_enabled_download_backends()).await {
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

    let mut clear_music = move || {
        catalog.clear();
        sources.close();

        search.set(String::new());
        filter_tab.set(SearchFilter::All);
        has_searched.set(false);
        close_detail();
        album_cache.write().clear();
    };

    // Honor SearchReset context
    use_effect(move || {
        if let Some(reset) = search_reset {
            if reset.0() > 0 {
                clear_music();
                direct.start_over();
                in_sources.set(false);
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
            studio.navidrome_info(),
        )
    });
    // What was found stays while only what is on this device counts.
    let mut found = use_signal(|| None::<(LibraryLookup, NavidromeSearchHits)>);
    // The search the library gave no answer to. It is asked again when `library_asks` changes.
    let mut library_missed = use_signal(|| None::<LibraryLookup>);
    let mut library_asks = use_signal(|| 0u32);
    let mut asks_library_again = use_signal(|| false);
    use_resource(move || async move {
        let offline = player.offline_only();
        let is_again = library_asks() > 0 && *asks_library_again.peek();
        let Some(lookup) = library_lookup().filter(|_| !offline) else {
            return;
        };
        let is_known = (found.peek().as_ref()).is_some_and(|(known, _)| *known == lookup);
        if is_known && !is_again {
            return;
        }
        let delay = *local_delay_ms.peek();
        if delay > 0 {
            sleep_ms(delay).await;
        }
        let hits = search_navidrome(&lookup.session, &lookup.query).await;
        // A listener who asked again looks at the line that answers, not at the first row.
        if !*asks_library_again.peek() {
            hold_rows().await;
        }
        library_missed.set(hits.is_err().then(|| lookup.clone()));
        asks_library_again.set(false);
        found.set(Some((lookup, hits.unwrap_or_default())));
    });
    // The catalog waits a moment for the library, which stands above it.
    let library_late = use_resource(move || async move {
        let lookup = library_lookup();
        sleep_ms(LIBRARY_WAIT_MS).await;
        lookup
    });

    // React cleanly when Offline Only mode is toggled on or off
    let mut prev_offline_only = use_signal(|| player.offline_only());
    use_effect(move || {
        let now_offline = player.offline_only();
        if now_offline == *prev_offline_only.peek() {
            return;
        }
        prev_offline_only.set(now_offline);

        if now_offline {
            catalog.clear();
            direct.close();
            close_detail();
        } else if *has_searched.peek() {
            local_delay_ms.set(0);
            catalog.search(&search.peek(), None, 0);
        }
    });

    let search_catalog = move |words: &str, wait_ms: u32| match player.offline_only() {
        true => catalog.clear(),
        false => catalog.search(words, None, wait_ms),
    };

    let address_of = move |words: &str, is_direct: bool| {
        let tab = *filter_tab.peek();
        Route::SearchPage {
            query: SearchRouteQuery {
                q: (!words.is_empty()).then(|| words.to_string()),
                tab: (tab != SearchFilter::All).then(|| tab.as_slug().to_string()),
                mode: is_direct.then(|| "direct".to_string()),
                scope: None,
            },
        }
    };

    let mut trigger_immediate_search = move |raw_query: String| {
        let trimmed = raw_query.trim().to_string();
        in_sources.set(false);
        sources.close();
        close_detail();

        if trimmed.is_empty() {
            catalog.clear();
            has_searched.set(false);
            return;
        }

        has_searched.set(true);
        nav.replace(address_of(&trimmed, false));
        local_delay_ms.set(0);
        search_catalog(&trimmed, 0);
    };

    let mut schedule_live_search = move |raw_query: String| {
        search.set(raw_query.clone());
        close_detail();

        let trimmed = raw_query.trim().to_string();
        if trimmed.is_empty() {
            catalog.clear();
            has_searched.set(false);
            return;
        }

        has_searched.set(true);
        local_delay_ms.set(LOCAL_DEBOUNCE_MS);
        search_catalog(&trimmed, REMOTE_DEBOUNCE_MS);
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
                direct.start_over();
            }
        }
        let is_new = applied.is_none() && left_open.is_none();
        // What was chosen on the page stays, unless the address names something else.
        match incoming_q.scope.as_deref() {
            Some("files") => direct.set_scope(DirectSearchScope::Files),
            Some("folders") => direct.set_scope(DirectSearchScope::Folders),
            _ => {}
        }
        let incoming_q = left_open.unwrap_or(incoming_q);
        let next_tab = incoming_q
            .tab
            .as_deref()
            .and_then(SearchFilter::from_slug)
            .unwrap_or(SearchFilter::All);
        // The way to Sources and back names the same search, and its pages stay.
        let words = incoming_q.q.as_deref().unwrap_or_default().trim().to_string();
        let is_other = words != search.peek().trim();
        if is_other || next_tab != *filter_tab.peek() {
            close_detail();
        }
        if *filter_tab.peek() != next_tab {
            filter_tab.set(next_tab);
        }

        let next_direct = incoming_q.mode.as_deref() == Some("direct");
        if *in_sources.peek() != next_direct {
            in_sources.set(next_direct);
        }
        if next_direct {
            // Music asks for them when the listener turns there.
            if is_new || is_other {
                direct.bring(&words);
                has_searched.set(false);
                catalog.clear();
                search.set(words);
            }
            return;
        }
        if words.is_empty() {
            catalog.clear();
            search.set(String::new());
            has_searched.set(false);
        } else if is_other || !*has_searched.peek() {
            search.set(words.clone());
            has_searched.set(true);
            local_delay_ms.set(0);
            search_catalog(&words, 0);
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

    let mut answer_page = move |request: u64, answer: Result<PageOf, CatalogTrouble>| {
        // A page that was left in the meantime is not there any more.
        if let Some(page) = pages
            .write()
            .iter_mut()
            .find(|page| page.request == request)
        {
            page.miss = answer
                .as_ref()
                .err()
                .map(|trouble| PageMiss::from(*trouble));
            if let Ok(shows) = answer {
                page.shows = shows;
            }
        }
    };
    let ask_page = use_callback(move |request: u64| {
        let shows = {
            let mut pages = pages.write();
            let Some(page) = pages.iter_mut().find(|page| page.request == request) else {
                return;
            };
            if let Some(miss) = &mut page.miss {
                miss.asking = true;
            }
            page.shows.clone()
        };
        spawn(async move {
            match shows {
                PageOf::Song(_) => {}
                PageOf::Album { album, .. } => {
                    let query = api::AlbumQuery {
                        id: album.id.clone(),
                        artist: Some(album.artist.clone()),
                        title: Some(album.title.clone()),
                    };
                    let answer = auth.call(api::find_catalog_album(query));
                    let answer =
                        catalog_page(async { answer.await.map_err(|error| catalog_miss(&error)) });
                    let answer = answer.await;
                    if let Ok(detail) = &answer {
                        album_cache.write().insert(album.id, detail.clone());
                    }
                    let shown = answer.map(|detail| PageOf::Album {
                        album: detail.album,
                        tracks: Some(detail.tracks),
                    });
                    answer_page(request, shown);
                }
                PageOf::Artist { id, name, .. } => {
                    let ask = |seen| {
                        let query = api::ArtistCatalogQuery {
                            id: id.clone(),
                            name: Some(name.clone()).filter(|name| !name.trim().is_empty()),
                            seen: Some(seen),
                        };
                        let answer = auth.call(api::find_catalog_artist(query));
                        async move {
                            let answer = async { answer.await.map_err(|error| catalog_miss(&error)) };
                            catalog_page(answer).await?.ok_or(CatalogTrouble::NotThere)
                        }
                    };
                    let show = |stage: ArtistCatalog| {
                        let mut pages = pages;
                        let mut pages = pages.write();
                        let page = pages.iter_mut().find(|page| page.request == request);
                        if let Some(Page { miss, shows: PageOf::Artist { name, page, .. }, .. }) = page {
                            *miss = None;
                            name.clone_from(&stage.artist.name);
                            page.take(stage);
                        }
                    };
                    match in_stages(ask, |stage| show(stage.clone())).await {
                        Ok(whole) => show(whole),
                        Err(trouble) => answer_page(request, Err(trouble)),
                    }
                }
            }
        });
    });
    let change_artist = move |change: fn(&mut ArtistPage)| {
        let mut pages = pages;
        if let Some(Page { shows: PageOf::Artist { page, .. }, .. }) = pages.write().last_mut() {
            change(page);
        };
    };
    let mut open_page = move |shows: PageOf, row: String, known: bool| {
        let request = detail_requests.begin();
        pages.write().push(Page {
            request,
            opened_by: pressed.take().unwrap_or(row),
            miss: None,
            releases: None,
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
            page: ArtistPage::default(),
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
    // What the library calls the albums of the catalog that were played here.
    let mut played_albums = use_signal(HashMap::<String, String>::new);
    let album_state = move |album: &CatalogAlbum| {
        let known = album_cache.read();
        let songs = known.get(&album.id).map(|detail| detail.tracks.as_slice());
        let owned = played_albums.read().get(&album.id).cloned();
        CatalogState {
            now: owned.map(|id| player.album_in_player(&id)).unwrap_or_default(),
            ..albums.state(album, songs.unwrap_or_default(), &on_its_way.read())
        }
    };
    let download_album = use_callback(move |album: CatalogAlbum| {
        match album_state(&album).slot {
            // It may be on its way without having been asked for here.
            CatalogSlot::Getting { .. } => {}
            CatalogSlot::InTransfers { .. } => studio.open_downloads_drawer(),
            _ if studio.holds_request(player) || folder.peek() != FolderCheck::Ready => {}
            _ => albums.get(album),
        }
    });

    let open_source_picker = use_callback(move |query: DownloadQuery| {
        sources.open(query, enabled_backend_ids(&enabled_backends.peek()));
    });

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
                Some(owned) if player.music_choice() == choice => {
                    played_albums.write().insert(album.id, owned.id.clone());
                    play_local_album.call(owned.id);
                }
                Some(_) => {}
                None => studio.show_toast(t.downloads_still_not_listed()),
            }
        });
    });

    let song_key = |track: &CatalogTrack| {
        let mbid = track.mbid.as_deref();
        acquire_key(mbid, Some(&track.id), &track.artist, &track.title)
    };
    let song_state = move |track: &CatalogTrack| {
        let (states, key) = (studio.acquire_states.read(), song_key(track));
        let asked = states.get(&key).map(|state| AskedSong {
            badge: &state.badge,
            job: state.job_id.as_deref(),
            is_unconfirmed: state.is_unconfirmed,
        });
        let acquired = studio.acquired_songs.read();
        let song = acquired.get(&key);
        let mut state = ui::song_state(&on_its_way.read(), asked, song.is_some(), track);
        state.now = song.map(|song| player.song_in_player(&song.id)).unwrap_or_default();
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
                CatalogSlot::InTransfers { .. } => studio.open_downloads_drawer(),
                CatalogSlot::Choose => studio.open_acquire_picker(auth, player, &key),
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
        close_detail();
        has_searched.set(!text.is_empty());
        catalog.search(&text, Some(CatalogProvider::Musicbrainz), 0);
    });
    // Sources gets the words and asks nobody. Its results stay for the same words.
    let enter_sources = use_callback(move |()| {
        close_editions();
        let words = search.peek().trim().to_string();
        let shown = pages.peek().last().map(|page| page.shows.scope());
        direct.enter(&words, shown.unwrap_or(filter_tab.peek().scope()));
        in_sources.set(true);
        // Back leads to the search as it is now, also when it was typed and never sent.
        nav.replace(address_of(&words, false));
        nav.push(address_of(&words, true));
        stepped.set(true);
    });
    let try_sources = use_callback(move |()| {
        direct.bring(&search.peek());
        enter_sources.call(());
        focus_sources_button();
    });
    // Music is as it was left. After a link to Sources its new address asks for the words.
    let leave_sources = use_callback(move |()| {
        in_sources.set(false);
        if stepped.replace(false) {
            return nav.go_back();
        }
        nav.replace(address_of(search.peek().trim(), false));
    });
    let submit_search = use_callback(move |()| trigger_immediate_search(search.peek().clone()));
    let select_tab = use_callback(move |tab: SearchFilter| {
        filter_tab.set(tab);
        nav.replace(address_of(search.peek().trim(), false));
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
    let is_library_missed = !offline_only
        && library_missed.read().is_some()
        && *library_missed.read() == *library_lookup.read();
    let after_library_press =
        use_focus_after_press(trimmed_query.clone(), is_library_missed, LIBRARY_HEADING_ID);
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
    let library_has_more = active_filter.hides(
        !matching_triage.is_empty() || !local_snapshot.songs.is_empty(),
        !local_snapshot.albums.is_empty(),
        !local_snapshot.artists.is_empty(),
    );

    // Deduplicated remote results
    let remote_snapshot = catalog
        .state()
        .read()
        .answer()
        .map(|answer| answer.found.clone());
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

    let looks_in = if in_sources() { SearchIn::Sources } else { SearchIn::Music };
    let any_loading = local_loading || catalog.state().read().is_running();

    let page = pages.read().last().cloned();
    let shown_page = page.as_ref().map_or(0, |page| page.request);
    let from = pages.read().iter().rev().nth(1).map(|page| page.shows.name().to_string());
    let back = match from {
        Some(name) => t.search_back_to_name(&name),
        None => t.search_back_to_results().to_string(),
    };

    let picks_source = sources.is_open();
    let shows_music = !in_sources() && !picks_source;
    ui::use_search_clips(shows_music, pages.read().iter().map(|page| page.request).collect());
    use_search_places();
    use_search_commands(shows_music.then(|| SearchCommandSet {
        musicbrainz: (!trimmed_query.is_empty()).then_some(search_musicbrainz),
    }));

    // The bar of the page is as low as the view goes.
    let has_bar = picks_source || (in_sources() && direct.pick().is_open());
    let open_settings = use_callback(move |()| {
        nav.push(Route::settings("account", None));
    });
    let open_connections = use_callback(move |()| {
        nav.push(Route::settings("connections", None));
    });

    rsx! {
        div {
            id: SEARCH_PARTS_ID,
            class: "[--page-end:1.5rem] [--page-side:1rem] sm:[--page-side:1.5rem] lg:[--page-side:2rem]",
            // A window over the page must not lift the bar.
            class: if has_bar { "min-h-[calc(100%+4rem)] -mb-16 flex flex-col" },

            if picks_source {
                div { "data-part": "options", class: "grow flex flex-col",
                    DownloadOptions {
                        pick: sources,
                        held: (picks.held)(),
                        on_view_transfers: move |_| studio.open_downloads_drawer(),
                    }
                }
            }
            // On a phone the field lies in the header and the rest follows it at once.
            div { hidden: picks_source, class: "max-sm:-mt-6",
                SearchHead {
                    looks_in,
                    on_look_in: move |looks_in| match looks_in {
                        SearchIn::Music => leave_sources.call(()),
                        SearchIn::Sources => enter_sources.call(()),
                    },
                    direct,
                    offline_only,
                    text: search,
                    busy: any_loading,
                    on_input: move |text: String| schedule_live_search(text),
                    on_submit: submit_search,
                    on_clear: move |()| clear_music(),
                }
            }
            if in_sources() && !picks_source {
                div { "data-part": "sources", class: "grow flex flex-col gap-[16px] pt-[12px]",
                    SourcesPart {
                        direct,
                        on_settings: auth.is_admin().then_some(open_connections),
                        on_view_transfers: move |_| studio.open_downloads_drawer(),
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
                    }
                }
            }
            div {
                "data-part": "music",
                "data-page": "{shown_page}",
                "data-back": returned.peek().is_some().then_some(""),
                hidden: !shows_music,
                SearchTabs { selected: active_filter, on_select: select_tab }
                div {
                    id: "search-{active_filter.as_slug()}-panel",
                    role: "tabpanel",
                    aria_labelledby: "search-{active_filter.as_slug()}-tab",
                    class: "pt-[20px] sm:pt-[24px] space-y-[24px] sm:space-y-[32px]",
                    match page {
                        Some(Page { request, miss, releases, shows, .. }) => rsx! {
                            match shows {
                                PageOf::Artist { name, page, .. } => rsx! {
                                    CatalogArtistPage {
                                        key: "{request}",
                                        name: if name.is_empty() { t.care_field_artist().to_string() } else { name },
                                        page,
                                        miss,
                                        back,
                                        on_back: go_back,
                                        on_retry: move |()| ask_page.call(request),
                                        on_settings: open_settings,
                                        releases,
                                        on_releases: move |kind| {
                                            if let Some(page) = pages.write().last_mut() {
                                                page.releases = kind;
                                            }
                                        },
                                        on_albums_seen: move |()| change_artist(ArtistPage::see_albums),
                                        on_late: move |()| change_artist(ArtistPage::show_late),
                                    }
                                },
                                PageOf::Album { album, tracks } => rsx! {
                                    CatalogAlbumPage {
                                        key: "{request}",
                                        album,
                                        tracks,
                                        miss,
                                        back,
                                        on_back: go_back,
                                        on_retry: move |()| ask_page.call(request),
                                        on_settings: open_settings,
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
                                on_show_all: move |()| select_tab.call(SearchFilter::All),
                            }
                            if is_library_missed {
                                MissedLine {
                                    id: "library-missed",
                                    words: t.search_library_failed(),
                                    working: asks_library_again(),
                                    on_try_again: move |()| {
                                        after_library_press.call(());
                                        local_delay_ms.set(0);
                                        asks_library_again.set(true);
                                        library_asks += 1;
                                    },
                                }
                            }
                            if !offline_only {
                                CatalogResults {
                                    filter: active_filter,
                                    search: catalog,
                                    waiting: local_loading && !library_gave_up,
                                    library_missed: is_library_missed,
                                    library_has_more,
                                    songs: deduped_remote_tracks,
                                    albums: deduped_remote_albums,
                                    on_try_sources: try_sources,
                                    on_settings: open_settings,
                                    on_tab: select_tab,
                                }
                            }
                        },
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
                        open_catalog_album.call(edition_album(edition, modal.album.artist.clone()));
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
        key: track.key.clone(),
        disc: track.disc,
        position: track.position,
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
            key: None,
            disc: None,
            position: None,
            release_group_mbid: None,
        }
    }

    #[test]
    fn a_song_is_asked_for_with_its_place_in_the_catalog() {
        let row = CatalogTrack {
            key: Some("mb:track:r:t".into()),
            disc: Some(2),
            position: Some(7),
            ..sample_catalog_track("Nora Vance", "Salt Choir", None, None)
        };
        let asked = build_acquire_request(&row, true);
        assert_eq!((asked.key, asked.disc, asked.position), (row.key, row.disc, row.position));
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
                LibraryLookup::current(&query.read(), true, session())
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
    fn connecting_cannot_start_a_cleared_lookup() {
        for (query, searched) in [("   ", true), ("Song", false)] {
            let request = LibraryLookup::current(query, searched, Some(library_session()));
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
            release_group_mbid: None,
            country: None,
            format: None,
            edition: None,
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
                    date: None,
                    barcode: None,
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
                    date: None,
                    barcode: None,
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
                    date: None,
                    barcode: None,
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
