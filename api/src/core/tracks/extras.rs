//! Fetching missing album cover art (`cover.jpg` / `cover.png`) from Cover Art Archive (via
//! MusicBrainz) and synced/plain lyrics (`{stem}.lrc`) from LRCLIB, writing files atomically
//! inside the caller's owned library folders and triggering a Navidrome scan.

use std::collections::{HashMap, HashSet};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, Weak};
use std::time::{Duration, SystemTime};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use shared::client::{TrackLyricLine, TrackLyrics};
use shared::failure::{cut_json, Failure, FailureCode, RetryAdvice, Stage, TEXT_MAX_CHARS};
use shared::recommendation::normalize_for_matching;
use soulbeet::navidrome::models::NativeSong;
use tracing::info;

use super::{
    find_sidecars, is_inside_discovery, trigger_and_wait_scan, word_lyrics, ScanWaitOutcome, TrackSelection,
    ALBUM_MAX_TRACKS, SCAN_WAIT_MAX, SONGS_PER_CALL,
};
use crate::auth::UserCtx;
use crate::core::database_failure;
use crate::core::delete_guard::unlink::{remove_leftovers, NEW_FILE};
use crate::core::delete_guard::{paths, rules, Guard};
use crate::core::index::NavidromeOf;
use crate::core::library::{album_not_found, SongFacts};
use crate::folder_policy::PolicyRows;
use crate::import_queue::ImportQueue;
use crate::models::discovery_playlist::DiscoveryTrackRow;

/// User-Agent sent to Cover Art Archive, MusicBrainz, and LRCLIB.
const USER_AGENT: &str = concat!(
    "Soulbeet/",
    env!("CARGO_PKG_VERSION"),
    " (https://github.com/terry90/soulbeet)"
);
/// HTTP timeout per upstream metadata/art/lyrics request.
const FETCH_TIMEOUT: Duration = Duration::from_secs(15);
/// As [`FETCH_TIMEOUT`] for a cover in full size.
const FULL_ART_TIMEOUT: Duration = Duration::from_secs(60);
/// Hard cap on downloaded cover art image size (10 MiB).
const MAX_ART_BYTES: usize = 10 * 1024 * 1024;
/// Hard cap on LRCLIB JSON response body size (512 KiB).
const MAX_LYRICS_BYTES: usize = 512 * 1024;
/// Hard cap on MusicBrainz JSON response body size (1 MiB).
const MAX_MUSICBRAINZ_BYTES: usize = 1024 * 1024;
/// Minimum spacing between consecutive MusicBrainz API requests (1.1s obeys their 1 req/sec policy).
pub(crate) const MUSICBRAINZ_MIN_SPACING: Duration = Duration::from_millis(1100);
/// Maximum redirect hops followed when downloading cover art from Cover Art Archive.
const MAX_CAA_REDIRECTS: usize = 5;

/// Returns true when a Cover Art Archive redirect destination uses HTTP(S) and points to
/// `coverartarchive.org`, `archive.org`, or a subdomain of `archive.org`.
fn is_allowed_caa_redirect_url(url: &reqwest::Url) -> bool {
    if !matches!(url.scheme(), "http" | "https") {
        return false;
    }
    let Some(host) = url.host_str() else {
        return false;
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    host == "coverartarchive.org" || host == "archive.org" || host.ends_with(".archive.org")
}

/// Redirect policy for Cover Art Archive downloads: allows only up to `MAX_CAA_REDIRECTS` hops
/// within the Cover Art Archive / Internet Archive domains to prevent SSRF via open redirects.
fn caa_redirect_policy() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() >= MAX_CAA_REDIRECTS {
            attempt.error("too many Cover Art Archive redirects")
        } else if is_allowed_caa_redirect_url(attempt.url()) {
            attempt.follow()
        } else {
            let host = attempt.url().host_str().unwrap_or("<none>").to_string();
            attempt.error(format!(
                "blocked Cover Art Archive redirect to disallowed host: {host}"
            ))
        }
    })
}

async fn read_capped_json<T: serde::de::DeserializeOwned>(
    mut resp: reqwest::Response,
    max_bytes: usize,
    label: &str,
) -> Result<T, String> {
    if let Some(len) = resp.content_length() {
        if len as usize > max_bytes {
            return Err(format!(
                "{label} response exceeds {max_bytes} byte limit ({len} bytes)"
            ));
        }
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| format!("Failed reading {label} response body: {e}"))?
    {
        if bytes.len().saturating_add(chunk.len()) > max_bytes {
            return Err(format!("{label} response exceeds {max_bytes} byte limit"));
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes).map_err(|e| format!("Failed to parse {label} response: {e}"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchedArt {
    pub bytes: Vec<u8>,
    /// `"jpg"` or `"png"`.
    pub ext: &'static str,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchedLyrics {
    pub(crate) lyricsfile: Option<String>,
    pub content: String,
    pub synced: bool,
    pub source: String,
}

#[async_trait]
pub(crate) trait ExtrasFetcher: Send + Sync {
    async fn fetch_cover_art(
        &self,
        release_mbid: Option<&str>,
        recording_mbid: Option<&str>,
        artist: &str,
        album: &str,
    ) -> Result<Option<FetchedArt>, String>;

    /// As [`Self::fetch_cover_art`], in the largest size there is.
    async fn fetch_full_cover(
        &self,
        release_mbid: Option<&str>,
        recording_mbid: Option<&str>,
        artist: &str,
        album: &str,
    ) -> Result<Option<FetchedArt>, String> {
        self.fetch_cover_art(release_mbid, recording_mbid, artist, album)
            .await
    }

    async fn fetch_lyrics(
        &self,
        artist: &str,
        title: &str,
        album: Option<&str>,
        duration_s: Option<u32>,
    ) -> Result<Option<FetchedLyrics>, String>;
}

/// Process-wide timestamp of the last live MusicBrainz API request so concurrent backfills and
/// previews across users share the 1 req/sec rate limit cleanly.
static GLOBAL_MB_LAST_REQUEST: LazyLock<tokio::sync::Mutex<Option<tokio::time::Instant>>> =
    LazyLock::new(|| tokio::sync::Mutex::new(None));

type LyricsQuery = (String, String, Option<String>, Option<u32>);
type PendingLyrics = tokio::sync::OnceCell<Result<Option<FetchedLyrics>, String>>;

/// Live HTTP fetcher backed by Cover Art Archive, MusicBrainz, and LRCLIB.
pub(crate) struct LiveExtrasFetcher {
    /// No-redirect client used for MusicBrainz and LRCLIB API calls.
    client: reqwest::Client,
    /// Redirect-following client used exclusively for Cover Art Archive, which
    /// responds with 307 redirects to archive.org image storage.
    caa_client: reqwest::Client,
    caa_base: String,
    mb_base: String,
    lrclib_base: String,
    pending_lyrics: Mutex<HashMap<LyricsQuery, Weak<PendingLyrics>>>,
    /// Minimum spacing enforced between MusicBrainz API requests.
    mb_min_spacing: Duration,
    /// Optional per-instance pacing lock (used in unit tests); `None` shares `GLOBAL_MB_LAST_REQUEST`.
    mb_last_request: Option<tokio::sync::Mutex<Option<tokio::time::Instant>>>,
}

impl Default for LiveExtrasFetcher {
    fn default() -> Self {
        Self::new()
    }
}

impl LiveExtrasFetcher {
    pub(crate) fn new() -> Self {
        let mut fetcher = Self::build_client(
            "https://coverartarchive.org".into(),
            "https://musicbrainz.org".into(),
            "https://lrclib.net".into(),
            MUSICBRAINZ_MIN_SPACING,
            true,
        );
        fetcher.mb_last_request = None;
        fetcher
    }

    #[cfg(test)]
    pub(crate) fn with_bases(caa_base: String, mb_base: String, lrclib_base: String) -> Self {
        Self::build_client(caa_base, mb_base, lrclib_base, Duration::ZERO, false)
    }

    #[cfg(test)]
    pub(crate) fn with_bases_and_pace(
        caa_base: String,
        mb_base: String,
        lrclib_base: String,
        mb_min_spacing: Duration,
    ) -> Self {
        Self::build_client(caa_base, mb_base, lrclib_base, mb_min_spacing, true)
    }

    fn build_client(
        caa_base: String,
        mb_base: String,
        lrclib_base: String,
        mb_min_spacing: Duration,
        enforce_caa_ssrf: bool,
    ) -> Self {
        let client = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(5))
            .timeout(FETCH_TIMEOUT)
            .build()
            .expect("failed to build track extras HTTP client");
        let mut caa_builder = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .connect_timeout(Duration::from_secs(5))
            .timeout(FETCH_TIMEOUT);
        if enforce_caa_ssrf {
            caa_builder = caa_builder
                .dns_resolver(Arc::new(crate::ssrf::GlobalOnly))
                .redirect(caa_redirect_policy());
        }
        let caa_client = caa_builder
            .build()
            .expect("failed to build cover art archive HTTP client");
        Self {
            client,
            caa_client,
            caa_base,
            mb_base,
            lrclib_base,
            pending_lyrics: Mutex::default(),
            mb_min_spacing,
            mb_last_request: Some(tokio::sync::Mutex::new(None)),
        }
    }

    async fn pace_musicbrainz(&self) {
        if self.mb_min_spacing.is_zero() {
            return;
        }
        let lock = self
            .mb_last_request
            .as_ref()
            .unwrap_or(&GLOBAL_MB_LAST_REQUEST);
        let mut last = lock.lock().await;
        if let Some(prev) = *last {
            let elapsed = prev.elapsed();
            if let Some(remaining) = self.mb_min_spacing.checked_sub(elapsed) {
                tokio::time::sleep(remaining).await;
            }
        }
        *last = Some(tokio::time::Instant::now());
    }

    async fn lookup_lyrics(
        &self,
        artist: &str,
        title: &str,
        album: Option<&str>,
        duration_s: Option<u32>,
    ) -> Result<Option<FetchedLyrics>, String> {
        let mut params = vec![("artist_name", artist.trim()), ("track_name", title.trim())];
        if let Some(al) = album.map(str::trim).filter(|s| !s.is_empty()) {
            params.push(("album_name", al));
        }
        let duration = duration_s.filter(|d| *d > 0).map(|d| d.to_string());
        if let Some(dur) = &duration {
            params.push(("duration", dur));
        }
        let Some(body) = self.ask_lrclib::<LrcLibSearchItem>("get", &params).await? else {
            return self.search_lyrics(artist, title, album, duration_s).await;
        };
        if body.instrumental {
            return Ok(None);
        }
        if let Some(synced) = body.synced_lyrics.filter(|s| !s.trim().is_empty()) {
            return Ok(Some(FetchedLyrics {
                content: synced,
                lyricsfile: body.lyricsfile,
                synced: true,
                source: "lrclib".into(),
            }));
        }
        if let Some(plain) = body.plain_lyrics.filter(|s| !s.trim().is_empty()) {
            return Ok(Some(FetchedLyrics {
                content: plain,
                lyricsfile: None,
                synced: false,
                source: "lrclib".into(),
            }));
        }
        self.search_lyrics(artist, title, album, duration_s).await
    }

    async fn search_lyrics(
        &self,
        artist: &str,
        title: &str,
        album: Option<&str>,
        duration_s: Option<u32>,
    ) -> Result<Option<FetchedLyrics>, String> {
        let items: Vec<LrcLibSearchItem> = self
            .ask_lrclib(
                "search",
                &[("artist_name", artist.trim()), ("track_name", title.trim())],
            )
            .await?
            .unwrap_or_default();
        Ok(pick_best_lrclib_result(
            &items, artist, title, album, duration_s,
        ))
    }

    /// The lines of this recording with word times that people published on LRCLIB; empty when
    /// there are none.
    pub(super) async fn fetch_published_words(
        &self,
        artist: &str,
        title: &str,
        duration_s: u32,
    ) -> Result<Vec<TrackLyricLine>, String> {
        let lines = self
            .ask_lrclib::<LrcLibSearchItem>(
                "get",
                &[
                    ("artist_name", artist),
                    ("track_name", title),
                    ("duration", &duration_s.to_string()),
                ],
            )
            .await?
            .and_then(|item| item.lyricsfile)
            .map(|yaml| word_lyrics::parse_lyricsfile(&yaml))
            .unwrap_or_default();
        if !lines.is_empty() {
            return Ok(lines);
        }
        self.search_published_words(artist, title, duration_s).await
    }

    pub(super) async fn search_published_words(
        &self,
        artist: &str,
        title: &str,
        duration_s: u32,
    ) -> Result<Vec<TrackLyricLine>, String> {
        // Another release of the same recording may have them.
        let query = format!("{artist} {title}");
        let found: Vec<LrcLibListed> = self
            .ask_lrclib("v2/search", &[("q", query.as_str())])
            .await?
            .unwrap_or_default();
        let gap =
            |item: &LrcLibListed| (item.duration.unwrap_or(f64::MAX) - f64::from(duration_s)).abs();
        let Some(best) = found
            .iter()
            .filter(|item| {
                item.has_word_sync
                    && word_lyrics::same_name(&item.track_name, title)
                    && word_lyrics::same_name(&item.artist_name, artist)
                    && gap(item) <= word_lyrics::SAME_RECORDING_SECS
            })
            .min_by(|a, b| gap(a).total_cmp(&gap(b)))
        else {
            return Ok(Vec::new());
        };
        let found: Option<LrcLibSearchItem> =
            self.ask_lrclib(&format!("get/{}", best.id), &[]).await?;
        Ok(found
            .and_then(|item| item.lyricsfile)
            .map(|yaml| word_lyrics::parse_lyricsfile(&yaml))
            .unwrap_or_default())
    }

    async fn ask_lrclib<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<Option<T>, String> {
        let resp = self
            .client
            .get(format!("{}/api/{path}", self.lrclib_base))
            .query(query)
            .send()
            .await
            .map_err(|e| format!("LRCLIB request failed: {}", e.without_url()))?;
        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !resp.status().is_success() {
            return Err(format!("LRCLIB returned HTTP {}", resp.status().as_u16()));
        }
        read_capped_json(resp, MAX_LYRICS_BYTES, "LRCLIB")
            .await
            .map(Some)
    }

    /// The front cover of a release: a small one for a gap, else the largest that can be had.
    async fn fetch_caa(
        &self,
        release_mbid: &str,
        full_size: bool,
    ) -> Result<Option<FetchedArt>, String> {
        let mbid = release_mbid.trim();
        if mbid.is_empty() || mbid.contains(['/', '\\', '?', '#']) {
            return Ok(None);
        }
        if !full_size {
            return match self.fetch_front(mbid, "front-500", FETCH_TIMEOUT).await? {
                None => self.fetch_front(mbid, "front", FETCH_TIMEOUT).await,
                found => Ok(found),
            };
        }
        let mut found = self.fetch_front(mbid, "front", FULL_ART_TIMEOUT).await;
        for smaller in ["front-1200", "front-500"] {
            if found.is_err() {
                found = self.fetch_front(mbid, smaller, FETCH_TIMEOUT).await;
            }
        }
        found
    }

    async fn fetch_front(
        &self,
        mbid: &str,
        suffix: &str,
        timeout: Duration,
    ) -> Result<Option<FetchedArt>, String> {
        let url = format!("{}/release/{mbid}/{suffix}", self.caa_base);
        let mut resp = self
            .caa_client
            .get(&url)
            .timeout(timeout)
            .send()
            .await
            .map_err(|e| format!("Cover Art Archive request failed: {e}"))?;
        let status = resp.status();
        if status == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !status.is_success() {
            return Err(format!(
                "Cover Art Archive returned HTTP {}",
                status.as_u16()
            ));
        }
        if let Some(len) = resp.content_length() {
            if len as usize > MAX_ART_BYTES {
                return Err(format!(
                    "Cover art exceeds {} byte size limit ({len} bytes)",
                    MAX_ART_BYTES
                ));
            }
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = resp
            .chunk()
            .await
            .map_err(|e| format!("Failed reading cover art body: {e}"))?
        {
            if bytes.len().saturating_add(chunk.len()) > MAX_ART_BYTES {
                return Err(format!(
                    "Cover art exceeds {} byte size limit",
                    MAX_ART_BYTES
                ));
            }
            bytes.extend_from_slice(&chunk);
        }
        let Some(ext) = detect_image_ext(&bytes) else {
            return Err(
                "Cover Art Archive returned an unsupported image format (expected JPEG or PNG)"
                    .into(),
            );
        };
        Ok(Some(FetchedArt {
            bytes,
            ext,
            source: format!("coverartarchive:{mbid}"),
        }))
    }

    async fn find_cover(
        &self,
        release_mbid: Option<&str>,
        recording_mbid: Option<&str>,
        (artist, album): (&str, &str),
        full_size: bool,
    ) -> Result<Option<FetchedArt>, String> {
        if let Some(rid) = release_mbid.map(str::trim).filter(|s| !s.is_empty()) {
            return self.fetch_caa(rid, full_size).await;
        }
        if let Some(rec) = recording_mbid.map(str::trim).filter(|s| !s.is_empty()) {
            if let Some(rid) = self.release_mbid_for_recording(rec).await? {
                return self.fetch_caa(&rid, full_size).await;
            }
            return Ok(None);
        }
        let candidates = self.search_release_mbids(artist, album).await?;
        for rid in candidates {
            if let Some(art) = self.fetch_caa(&rid, full_size).await? {
                return Ok(Some(art));
            }
        }
        Ok(None)
    }

    async fn release_mbid_for_recording(
        &self,
        recording_mbid: &str,
    ) -> Result<Option<String>, String> {
        let mbid = recording_mbid.trim();
        if mbid.is_empty() || mbid.contains(['/', '\\', '?', '#']) {
            return Ok(None);
        }
        self.pace_musicbrainz().await;
        let url = format!("{}/ws/2/recording/{mbid}?inc=releases&fmt=json", self.mb_base);
        let resp = self
            .client
            .get(&url)
            .send()
            .await
            .map_err(|e| format!("MusicBrainz recording lookup failed: {e}"))?;
        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !resp.status().is_success() {
            return Err(format!(
                "MusicBrainz recording lookup returned HTTP {}",
                resp.status().as_u16()
            ));
        }
        let body: MbRecordingReleases =
            read_capped_json(resp, MAX_MUSICBRAINZ_BYTES, "MusicBrainz recording").await?;
        Ok(pick_best_release(&body.releases))
    }

    async fn search_release_mbids(
        &self,
        artist: &str,
        album: &str,
    ) -> Result<Vec<String>, String> {
        if artist.trim().is_empty() || album.trim().is_empty() {
            return Ok(vec![]);
        }
        self.pace_musicbrainz().await;
        let query = format!(
            "artist:\"{}\" AND release:\"{}\"",
            escape_lucene(artist.trim()),
            escape_lucene(album.trim())
        );
        let url = format!("{}/ws/2/release/", self.mb_base);
        let resp = self
            .client
            .get(&url)
            .query(&[("query", query.as_str()), ("fmt", "json"), ("limit", "3")])
            .send()
            .await
            .map_err(|e| format!("MusicBrainz release search failed: {e}"))?;
        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(vec![]);
        }
        if !resp.status().is_success() {
            return Err(format!(
                "MusicBrainz release search returned HTTP {}",
                resp.status().as_u16()
            ));
        }
        let body: MbReleaseSearch =
            read_capped_json(resp, MAX_MUSICBRAINZ_BYTES, "MusicBrainz release search").await?;
        Ok(body
            .releases
            .into_iter()
            .filter(|r| !r.id.is_empty())
            .map(|r| r.id)
            .collect())
    }
}

#[async_trait]
impl ExtrasFetcher for LiveExtrasFetcher {
    async fn fetch_cover_art(
        &self,
        release_mbid: Option<&str>,
        recording_mbid: Option<&str>,
        artist: &str,
        album: &str,
    ) -> Result<Option<FetchedArt>, String> {
        self.find_cover(release_mbid, recording_mbid, (artist, album), false)
            .await
    }

    async fn fetch_full_cover(
        &self,
        release_mbid: Option<&str>,
        recording_mbid: Option<&str>,
        artist: &str,
        album: &str,
    ) -> Result<Option<FetchedArt>, String> {
        self.find_cover(release_mbid, recording_mbid, (artist, album), true)
            .await
    }

    async fn fetch_lyrics(
        &self,
        artist: &str,
        title: &str,
        album: Option<&str>,
        duration_s: Option<u32>,
    ) -> Result<Option<FetchedLyrics>, String> {
        if artist.trim().is_empty() || title.trim().is_empty() {
            return Ok(None);
        }
        // A missing song can be opened on several players before its sidecar is indexed.
        // Share the active request only. Once the last waiter leaves, the result is dropped.
        let key = (
            artist.to_owned(),
            title.to_owned(),
            album.map(str::to_owned),
            duration_s,
        );
        let pending = {
            let mut active = self
                .pending_lyrics
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            active.retain(|_, entry| entry.strong_count() > 0);
            let entry = active.entry(key).or_default();
            entry.upgrade().unwrap_or_else(|| {
                let pending = Arc::new(PendingLyrics::new());
                *entry = Arc::downgrade(&pending);
                pending
            })
        };
        pending
            .get_or_init(|| self.lookup_lyrics(artist, title, album, duration_s))
            .await
            .clone()
    }
}

#[derive(Deserialize)]
struct MbRecordingReleases {
    #[serde(default)]
    releases: Vec<MbRelease>,
}

#[derive(Deserialize)]
struct MbReleaseSearch {
    #[serde(default)]
    releases: Vec<MbRelease>,
}

#[derive(Deserialize)]
struct MbRelease {
    #[serde(default)]
    id: String,
    #[serde(default)]
    status: Option<String>,
    #[serde(default, rename = "release-group")]
    release_group: Option<MbReleaseGroup>,
}

#[derive(Deserialize)]
struct MbReleaseGroup {
    #[serde(default, rename = "primary-type")]
    primary_type: Option<String>,
}

fn optional_lyricsfile<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(match serde_json::Value::deserialize(d)? {
        serde_json::Value::String(yaml) => Some(yaml),
        _ => None,
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LrcLibSearchItem {
    #[serde(default, deserialize_with = "optional_lyricsfile")]
    lyricsfile: Option<String>,
    #[serde(default)]
    track_name: String,
    #[serde(default)]
    artist_name: String,
    #[serde(default)]
    album_name: Option<String>,
    #[serde(default)]
    duration: Option<f64>,
    #[serde(default)]
    instrumental: bool,
    #[serde(default)]
    synced_lyrics: Option<String>,
    #[serde(default)]
    plain_lyrics: Option<String>,
}

/// A search result of LRCLIB that says whether there are word times, without the lyrics.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LrcLibListed {
    id: i64,
    #[serde(default)]
    track_name: String,
    #[serde(default)]
    artist_name: String,
    #[serde(default)]
    duration: Option<f64>,
    #[serde(default)]
    has_word_sync: bool,
}

/// Computes token-overlap similarity in `[0.0, 1.0]` between two normalized music strings.
fn text_similarity(a: &str, b: &str) -> f64 {
    let na = normalize_for_matching(a);
    let nb = normalize_for_matching(b);
    if na.is_empty() || nb.is_empty() {
        return 0.0;
    }
    if na == nb {
        return 1.0;
    }
    let words_a: std::collections::HashSet<&str> = na.split_whitespace().collect();
    let words_b: std::collections::HashSet<&str> = nb.split_whitespace().collect();
    let inter = words_a.intersection(&words_b).count();
    let union = words_a.union(&words_b).count();
    if union == 0 {
        0.0
    } else {
        inter as f64 / union as f64
    }
}

/// Picks the best LRCLIB search candidate matching `artist` and `title`, preferring synced lyrics
/// and closest duration when known.
fn pick_best_lrclib_result(
    items: &[LrcLibSearchItem],
    artist: &str,
    title: &str,
    album: Option<&str>,
    duration_s: Option<u32>,
) -> Option<FetchedLyrics> {
    let norm_artist = normalize_for_matching(artist);
    let norm_title = normalize_for_matching(title);
    let norm_album = album
        .map(normalize_for_matching)
        .filter(|s| !s.is_empty());

    let mut best: Option<(f64, FetchedLyrics)> = None;
    for item in items {
        if item.instrumental {
            continue;
        }
        let synced = item
            .synced_lyrics
            .as_deref()
            .filter(|s| !s.trim().is_empty());
        let plain = item
            .plain_lyrics
            .as_deref()
            .filter(|s| !s.trim().is_empty());
        let (content, is_synced) = match (synced, plain) {
            (Some(s), _) => (s, true),
            (None, Some(p)) => (p, false),
            (None, None) => continue,
        };

        let artist_sim = text_similarity(artist, &item.artist_name);
        let title_sim = text_similarity(title, &item.track_name);
        if artist_sim < 0.5 || title_sim < 0.5 {
            continue;
        }

        let mut score = artist_sim * 40.0 + title_sim * 40.0;
        if normalize_for_matching(&item.artist_name) == norm_artist {
            score += 15.0;
        }
        // Exact normalized title match must outweigh the synced bonus so a wrong-title synced
        // track (e.g. "Part 2") never beats an exact-title plain track ("Part 1").
        if normalize_for_matching(&item.track_name) == norm_title {
            score += 30.0;
        }
        if is_synced {
            score += 20.0;
        }
        if let (Some(want_dur), Some(cand_dur)) = (duration_s.filter(|d| *d > 0), item.duration) {
            let diff = (cand_dur - f64::from(want_dur)).abs();
            if diff > 30.0 {
                continue;
            }
            score += 20.0 * (1.0 - (diff / 30.0).min(1.0));
        }
        if let (Some(want_al), Some(cand_al)) = (&norm_album, item.album_name.as_deref()) {
            if normalize_for_matching(cand_al) == *want_al {
                score += 5.0;
            }
        }

        if best.as_ref().is_none_or(|(best_score, _)| score > *best_score) {
            best = Some((
                score,
                FetchedLyrics {
                    content: content.to_string(),
                    // A fuzzy match is sufficient for text, but not for recording-specific timing.
                    lyricsfile: item
                        .lyricsfile
                        .as_ref()
                        .filter(|_| {
                            word_lyrics::same_name(&item.artist_name, artist)
                                && word_lyrics::same_name(&item.track_name, title)
                                && duration_s
                                    .zip(item.duration)
                                    .is_some_and(|(wanted, found)| {
                                        (f64::from(wanted) - found).abs()
                                            <= word_lyrics::SAME_RECORDING_SECS
                                    })
                        })
                        .cloned(),
                    synced: is_synced,
                    source: "lrclib".into(),
                },
            ));
        }
    }
    best.map(|(_, lyrics)| lyrics)
}

/// Parses an LRC timestamp tag body like `01:23.45`, `01:23.456`, `01:23:45`, or `01:23` into
/// milliseconds.
fn parse_lrc_timestamp_ms(tag: &str) -> Option<i64> {
    let (min_str, rest) = tag.split_once(':')?;
    if min_str.is_empty() || !min_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let minutes: i64 = min_str.parse().ok()?;
    let (sec_str, frac_str) = match rest.split_once('.').or_else(|| rest.split_once(':')) {
        Some((s, f)) => (s, Some(f)),
        None => (rest, None),
    };
    if sec_str.is_empty() || sec_str.len() > 2 || !sec_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let seconds: i64 = sec_str.parse().ok()?;
    if seconds >= 60 {
        return None;
    }
    let millis: i64 = match frac_str {
        None => 0,
        Some(f) if f.is_empty() || !f.bytes().all(|b| b.is_ascii_digit()) => return None,
        Some(f) => match f.len() {
            1 => f.parse::<i64>().ok()? * 100,
            2 => f.parse::<i64>().ok()? * 10,
            3 => f.parse::<i64>().ok()?,
            _ => f[..3].parse::<i64>().ok()?,
        },
    };
    minutes
        .checked_mul(60_000)?
        .checked_add(seconds.checked_mul(1_000)?)?
        .checked_add(millis)
}

/// True if `tag` (the text inside `[...]`) is a known LRC metadata header tag like `ar:...`,
/// `ti:...`, `al:...`, `offset:...`, etc.
fn is_lrc_metadata_tag(tag: &str) -> bool {
    let Some((key, _)) = tag.split_once(':') else {
        return false;
    };
    matches!(
        key.trim().to_ascii_lowercase().as_str(),
        "ar" | "ti" | "al" | "au" | "by" | "length" | "offset" | "re" | "ve" | "tool" | "la" | "#"
    )
}

/// Parses synced LRC or plain lyrics text into `TrackLyrics`.
/// Supports multiple timestamps per line (compressed LRC), centiseconds and milliseconds,
/// `[offset:...]` tags, strips metadata header tags (`[ar:]`, `[ti:]`, etc.), and falls back to
/// plain lines when no valid timestamps are found.
pub(crate) fn parse_lrc(
    raw: &str,
    synced: bool,
    display_artist: Option<String>,
    display_title: Option<String>,
) -> TrackLyrics {
    let raw = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let mut offset_ms: Option<i64> = None;
    let mut timed_lines: Vec<(i64, usize, String)> = Vec::new();
    let mut plain_lines: Vec<TrackLyricLine> = Vec::new();

    for (line_idx, raw_line) in raw.lines().enumerate() {
        let trimmed = raw_line.trim();
        // Check for pure metadata header tag like `[ar:Artist]` or `[offset:500]`
        if let Some(inner) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            if !inner.contains(']') && is_lrc_metadata_tag(inner) {
                if let Some((key, val)) = inner.split_once(':') {
                    if key.trim().eq_ignore_ascii_case("offset") {
                        if let Ok(parsed) = val.trim().parse::<i64>() {
                            offset_ms = Some(parsed);
                        }
                    }
                }
                continue;
            }
        }

        if synced {
            let mut rest = trimmed;
            let mut timestamps: Vec<i64> = Vec::new();
            while let Some(after_open) = rest.strip_prefix('[') {
                let Some(close_idx) = after_open.find(']') else {
                    break;
                };
                let tag = &after_open[..close_idx];
                if let Some(ms) = parse_lrc_timestamp_ms(tag) {
                    timestamps.push(ms);
                    rest = after_open[close_idx + 1..].trim_start();
                } else if is_lrc_metadata_tag(tag) {
                    rest = after_open[close_idx + 1..].trim_start();
                } else {
                    break;
                }
            }
            if !timestamps.is_empty() {
                let text = rest.trim().to_string();
                for ms in timestamps {
                    timed_lines.push((ms, line_idx, text.clone()));
                }
                continue;
            }
        }

        plain_lines.push(TrackLyricLine {
            start_ms: None,
            text: raw_line.trim_end().to_string(),
            words: Vec::new(),
        });
    }

    if synced && !timed_lines.is_empty() {
        timed_lines.sort_by_key(|(ms, idx, _)| (*ms, *idx));
        return TrackLyrics {
            display_artist,
            display_title,
            lang: "und".to_string(),
            synced: true,
            offset_ms,
            lines: timed_lines
                .into_iter()
                .map(|(ms, _, text)| TrackLyricLine {
                    start_ms: Some(ms),
                    text,
                    words: Vec::new(),
                })
                .collect(),
        };
    }

    // Trim leading/trailing empty lines for plain lyrics fallback.
    while plain_lines
        .first()
        .is_some_and(|l| l.text.trim().is_empty())
    {
        plain_lines.remove(0);
    }
    while plain_lines
        .last()
        .is_some_and(|l| l.text.trim().is_empty())
    {
        plain_lines.pop();
    }

    TrackLyrics {
        display_artist,
        display_title,
        lang: "und".to_string(),
        synced: false,
        offset_ms,
        lines: plain_lines,
    }
}

fn pick_best_release(releases: &[MbRelease]) -> Option<String> {
    let valid = |r: &&MbRelease| !r.id.is_empty();
    let is_official = |r: &&MbRelease| {
        r.status
            .as_deref()
            .is_some_and(|s| s.eq_ignore_ascii_case("Official"))
    };
    let is_album = |r: &&MbRelease| {
        r.release_group
            .as_ref()
            .and_then(|rg| rg.primary_type.as_deref())
            .is_some_and(|t| t.eq_ignore_ascii_case("Album"))
    };
    releases
        .iter()
        .find(|r| valid(r) && is_official(r) && is_album(r))
        .or_else(|| releases.iter().find(|r| valid(r) && is_official(r)))
        .or_else(|| releases.iter().find(valid))
        .map(|r| r.id.clone())
}

fn detect_image_ext(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("jpg")
    } else if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        Some("png")
    } else {
        None
    }
}

fn escape_lucene(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for c in input.chars() {
        if matches!(
            c,
            '+' | '-'
                | '&'
                | '|'
                | '!'
                | '('
                | ')'
                | '{'
                | '}'
                | '['
                | ']'
                | '^'
                | '"'
                | '~'
                | '*'
                | '?'
                | ':'
                | '\\'
                | '/'
        ) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

#[derive(Debug, Clone)]
pub struct ExtrasRequest {
    pub selection: TrackSelection,
    pub artwork: bool,
    pub lyrics: bool,
    pub dry_run: bool,
    pub overwrite: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ArtworkOutcome {
    /// `"already_present"`, `"would_write"`, `"written"`, `"not_found"`, `"skipped"`, or `"error"`.
    pub status: String,
    pub file: Option<String>,
    pub source: Option<String>,
    pub bytes: Option<usize>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LyricsOutcome {
    /// `"already_present"`, `"would_write"`, `"written"`, `"not_found"`, `"skipped"`, or `"error"`.
    pub status: String,
    pub file: Option<String>,
    pub synced: Option<bool>,
    pub source: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExtrasItemSuccess {
    pub song_id: String,
    pub song: SongFacts,
    pub file: String,
    pub artwork: Option<ArtworkOutcome>,
    pub lyrics: Option<LyricsOutcome>,
}

#[derive(Debug)]
pub struct ExtrasEntry {
    pub song_id: String,
    pub outcome: Result<ExtrasItemSuccess, Failure>,
}

#[derive(Debug)]
pub struct ExtrasReport {
    pub dry_run: bool,
    pub album_id: Option<String>,
    pub artwork_files_written: usize,
    pub lyrics_files_written: usize,
    pub scan_status: Option<String>,
    pub entries: Vec<ExtrasEntry>,
}

/// Looks online for the cover of the album `song` is on.
pub(super) async fn look_up_cover(
    queue: &ImportQueue,
    fetcher: &dyn ExtrasFetcher,
    folder_root: &Path,
    file: &Path,
    song: &NativeSong,
    full_size: bool,
) -> Result<Option<FetchedArt>, String> {
    let named = |id: Option<&str>| id.filter(|s| !s.trim().is_empty()).map(ToString::to_string);
    let beets = queue.inspect_file(folder_root, file).await.ok().flatten();
    let release_mbid = named(beets.as_ref().and_then(|b| b.release_mbid.as_deref()));
    let recording_mbid = named(song.mbz_recording_id.as_deref())
        .or_else(|| named(beets.as_ref().and_then(|b| b.recording_mbid.as_deref())));
    let artist = if song.album_artist.trim().is_empty() {
        &song.artist
    } else {
        &song.album_artist
    };
    let (release, recording) = (release_mbid.as_deref(), recording_mbid.as_deref());
    match full_size {
        true => fetcher.fetch_full_cover(release, recording, artist, &song.album),
        false => fetcher.fetch_cover_art(release, recording, artist, &song.album),
    }
    .await
}

/// Looks online for the lyrics of `song`.
pub(super) async fn look_up_lyrics(
    fetcher: &dyn ExtrasFetcher,
    song: &NativeSong,
) -> Result<Option<FetchedLyrics>, String> {
    let album = (!song.album.trim().is_empty()).then_some(song.album.as_str());
    let duration_s = (song.duration > 0.0).then(|| song.duration.round() as u32);
    fetcher
        .fetch_lyrics(&song.artist, &song.title, album, duration_s)
        .await
}

struct CheckedTrack {
    idx: usize,
    song: NativeSong,
    folder_root: PathBuf,
    file: PathBuf,
    dir: PathBuf,
}

/// Only a confirmed review replaces files (tracks::replacement), whoever asks.
pub(crate) fn review_required() -> Failure {
    Failure::new(
        FailureCode::InvalidInput,
        Stage::Input,
        RetryAdvice::NotRetryable,
        "Existing covers and lyrics are replaced only from a review of the exact files",
    )
}

/// Fetches and (when `!req.dry_run`) writes missing album cover art and/or lyrics sidecars for the
/// selected songs inside the caller's owned library folders. Never replaces a file.
pub(crate) async fn fetch_artwork_and_lyrics(
    guard: &Guard<'_>,
    navidrome: &dyn NavidromeOf,
    queue: &ImportQueue,
    ctx: &UserCtx,
    fetcher: &dyn ExtrasFetcher,
    req: ExtrasRequest,
) -> Result<ExtrasReport, Failure> {
    fetch_artwork_and_lyrics_with_options(guard, navidrome, queue, ctx, fetcher, req, false, None)
        .await
}

/// Like `fetch_artwork_and_lyrics`, with an optional `skip_scan` flag (used by batch background
/// runners so only one Navidrome scan runs at the end of a multi-track job) and an optional
/// shared per-directory artwork cache across chunks.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn fetch_artwork_and_lyrics_with_options(
    guard: &Guard<'_>,
    navidrome: &dyn NavidromeOf,
    queue: &ImportQueue,
    ctx: &UserCtx,
    fetcher: &dyn ExtrasFetcher,
    req: ExtrasRequest,
    skip_scan: bool,
    mut shared_art_by_dir: Option<&mut HashMap<PathBuf, ArtworkOutcome>>,
) -> Result<ExtrasReport, Failure> {
    if !req.artwork && !req.lyrics {
        return Err(Failure::new(
            FailureCode::InvalidInput,
            Stage::Input,
            RetryAdvice::NotRetryable,
            "At least one of artwork or lyrics must be true",
        ));
    }
    if req.overwrite && !req.dry_run {
        return Err(review_required());
    }

    let user = ctx.id();

    let (song_ids, album_id) = match &req.selection {
        TrackSelection::Songs(ids) => {
            if ids.is_empty() || ids.len() > SONGS_PER_CALL {
                return Err(Failure::new(
                    FailureCode::InvalidInput,
                    Stage::Input,
                    RetryAdvice::NotRetryable,
                    format!("Provide between 1 and {SONGS_PER_CALL} distinct song ids"),
                ));
            }
            (ids.clone(), None)
        }
        TrackSelection::Album(aid) => {
            let album = guard
                .listeners
                .album(&user, aid)
                .await
                .map_err(|e| e.failure(Stage::Retag, e.to_string()))?
                .ok_or_else(|| album_not_found(aid))?;
            if album.song.is_empty() {
                return Err(Failure::new(
                    FailureCode::InvalidInput,
                    Stage::Retag,
                    RetryAdvice::NotRetryable,
                    "This album has no songs",
                ));
            }
            if album.song.len() > ALBUM_MAX_TRACKS {
                return Err(Failure::new(
                    FailureCode::InvalidInput,
                    Stage::Input,
                    RetryAdvice::NotRetryable,
                    format!(
                        "This album has {} tracks, over the {ALBUM_MAX_TRACKS}-track limit",
                        album.song.len()
                    ),
                ));
            }
            (album.song.into_iter().map(|s| s.id).collect(), Some(aid.clone()))
        }
    };

    let rows = PolicyRows::load_in(guard.db)
        .await
        .map_err(|e| database_failure(Stage::Retag, e))?;
    let (policy_folders, _) = rows.inputs();
    let pending_discovery = DiscoveryTrackRow::pending_for_user_in(guard.db, &ctx.user_id)
        .await
        .map_err(|e| database_failure(Stage::Retag, e))?;
    let mut pending_canonical_paths = HashSet::with_capacity(pending_discovery.len());
    for pending in &pending_discovery {
        if let Ok(staged) = tokio::fs::canonicalize(&pending.path).await {
            pending_canonical_paths.insert(staged);
        }
    }

    let mut entries: Vec<Option<ExtrasEntry>> = (0..song_ids.len()).map(|_| None).collect();
    let mut checked: Vec<CheckedTrack> = Vec::new();

    for (idx, song_id) in song_ids.into_iter().enumerate() {
        let song = match guard.read_song(&user, &song_id).await {
            Ok(Some(s)) => s,
            Ok(None) => {
                entries[idx] = Some(ExtrasEntry {
                    song_id,
                    outcome: Err(Failure::new(
                        FailureCode::UnknownHandle,
                        Stage::Retag,
                        RetryAdvice::NotRetryable,
                        "Navidrome has no song with this id that this account can see",
                    )),
                });
                continue;
            }
            Err(f) => {
                entries[idx] = Some(ExtrasEntry {
                    song_id,
                    outcome: Err(Failure {
                        stage: Stage::Retag,
                        ..f
                    }),
                });
                continue;
            }
        };

        if pending_discovery
            .iter()
            .any(|t| t.song_id.as_deref() == Some(song.id.as_str()))
        {
            entries[idx] = Some(ExtrasEntry {
                song_id,
                outcome: Err(Failure::new(
                    FailureCode::InvalidInput,
                    Stage::Retag,
                    RetryAdvice::NotRetryable,
                    "Cannot fetch artwork or lyrics for a pending discovery track; promote it into your library first",
                )),
            });
            continue;
        }

        let (file, _) = match paths::local_file_learning(guard.db, &song, guard.music_path, &user)
            .await
        {
            Ok(found) => found,
            Err(f) => {
                entries[idx] = Some(ExtrasEntry {
                    song_id,
                    outcome: Err(Failure {
                        stage: Stage::Retag,
                        ..f
                    }),
                });
                continue;
            }
        };

        if pending_canonical_paths.contains(&file)
            || is_inside_discovery(&file, &policy_folders)
        {
            entries[idx] = Some(ExtrasEntry {
                song_id,
                outcome: Err(Failure::new(
                    FailureCode::InvalidInput,
                    Stage::Retag,
                    RetryAdvice::NotRetryable,
                    "Cannot fetch artwork or lyrics for a discovery track; promote it into your library first",
                )),
            });
            continue;
        }

        let folder_root = match rules::owning_folders(&file, &policy_folders, &user) {
            Ok(root) => root.to_path_buf(),
            Err(f) => {
                entries[idx] = Some(ExtrasEntry {
                    song_id,
                    outcome: Err(Failure {
                        stage: Stage::Retag,
                        ..f
                    }),
                });
                continue;
            }
        };

        if let Err(f) = rules::audio_file(&file) {
            entries[idx] = Some(ExtrasEntry {
                song_id,
                outcome: Err(Failure {
                    stage: Stage::Retag,
                    ..f
                }),
            });
            continue;
        }

        let Some(dir) = file.parent().map(Path::to_path_buf) else {
            entries[idx] = Some(ExtrasEntry {
                song_id,
                outcome: Err(Failure::new(
                    FailureCode::DeletePathUnresolved,
                    Stage::Retag,
                    RetryAdvice::NotRetryable,
                    "Track file has no parent directory",
                )),
            });
            continue;
        };

        checked.push(CheckedTrack {
            idx,
            song,
            folder_root,
            file,
            dir,
        });
    }

    let mut local_art_by_dir: HashMap<PathBuf, ArtworkOutcome> = HashMap::new();
    let mut artwork_files_written = 0usize;
    let mut lyrics_files_written = 0usize;

    for track in checked {
        let sidecar_path = track.file.clone();
        let written_to = (!req.dry_run).then(|| (track.folder_root.clone(), track.dir.clone()));
        let sidecars = tokio::task::spawn_blocking(move || {
            if let Some((folder, dir)) = written_to {
                remove_leftovers(&folder, &dir, SystemTime::now());
            }
            find_sidecars(&sidecar_path)
        })
        .await
        .unwrap_or_default();

        let cached_art = shared_art_by_dir
            .as_deref()
            .and_then(|m| m.get(&track.dir))
            .or_else(|| local_art_by_dir.get(&track.dir))
            .cloned();

        let artwork = if req.artwork {
            if track.dir == track.folder_root {
                // Loose track sitting directly inside the library root: writing a directory-level
                // `cover.{ext}` here would apply one track's artwork to the entire root folder.
                Some(ArtworkOutcome {
                    status: "skipped".into(),
                    file: None,
                    source: None,
                    bytes: None,
                    error: None,
                })
            } else if let Some(mut cached) = cached_art {
                if matches!(cached.status.as_str(), "written" | "would_write") {
                    cached.status = "already_present".into();
                }
                Some(cached)
            } else {
                let outcome = if !sidecars.album_art.is_empty() && !req.overwrite {
                    ArtworkOutcome {
                        status: "already_present".into(),
                        file: sidecars
                            .album_art
                            .first()
                            .map(|p| p.to_string_lossy().into_owned()),
                        source: None,
                        bytes: None,
                        error: None,
                    }
                } else {
                    match look_up_cover(
                        queue,
                        fetcher,
                        &track.folder_root,
                        &track.file,
                        &track.song,
                        false,
                    )
                    .await
                    {
                        Ok(None) => ArtworkOutcome {
                            status: "not_found".into(),
                            file: None,
                            source: None,
                            bytes: None,
                            error: None,
                        },
                        Err(e) => ArtworkOutcome {
                            status: "error".into(),
                            file: None,
                            source: None,
                            bytes: None,
                            error: Some(cut_json(e, TEXT_MAX_CHARS)),
                        },
                        Ok(Some(art)) => {
                            let target = track.dir.join(format!("cover.{}", art.ext));
                            let target_str = target.to_string_lossy().into_owned();
                            let byte_len = art.bytes.len();
                            if req.dry_run {
                                ArtworkOutcome {
                                    status: "would_write".into(),
                                    file: Some(target_str),
                                    source: Some(art.source),
                                    bytes: Some(byte_len),
                                    error: None,
                                }
                            } else {
                                let write_target = target.clone();
                                let write_bytes = art.bytes;
                                match tokio::task::spawn_blocking(move || {
                                    write_new_file(&write_target, &write_bytes)
                                })
                                .await
                                {
                                    Ok(Err(e)) if e.kind() == ErrorKind::AlreadyExists => {
                                        ArtworkOutcome {
                                            status: "already_present".into(),
                                            file: Some(target_str),
                                            source: None,
                                            bytes: None,
                                            error: None,
                                        }
                                    }
                                    Ok(Ok(())) => {
                                        artwork_files_written += 1;
                                        info!("Wrote cover art {}", target.display());
                                        ArtworkOutcome {
                                            status: "written".into(),
                                            file: Some(target_str),
                                            source: Some(art.source),
                                            bytes: Some(byte_len),
                                            error: None,
                                        }
                                    }
                                    Ok(Err(e)) => ArtworkOutcome {
                                        status: "error".into(),
                                        file: Some(target_str),
                                        source: Some(art.source),
                                        bytes: Some(byte_len),
                                        error: Some(cut_json(
                                            format!("Could not write cover art: {e}"),
                                            TEXT_MAX_CHARS,
                                        )),
                                    },
                                    Err(e) => ArtworkOutcome {
                                        status: "error".into(),
                                        file: Some(target_str),
                                        source: Some(art.source),
                                        bytes: Some(byte_len),
                                        error: Some(cut_json(
                                            format!("Cover art write task failed: {e}"),
                                            TEXT_MAX_CHARS,
                                        )),
                                    },
                                }
                            }
                        }
                    }
                };
                if let Some(shared) = shared_art_by_dir.as_deref_mut() {
                    shared.insert(track.dir.clone(), outcome.clone());
                } else {
                    local_art_by_dir.insert(track.dir.clone(), outcome.clone());
                }
                Some(outcome)
            }
        } else {
            None
        };

        let lyrics = if req.lyrics {
            let existing_lrc = sidecars.track_files.iter().find(|p| {
                p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("lrc"))
            });
            let outcome = if let Some(existing) = existing_lrc.filter(|_| !req.overwrite) {
                LyricsOutcome {
                    status: "already_present".into(),
                    file: Some(existing.to_string_lossy().into_owned()),
                    synced: None,
                    source: None,
                    error: None,
                }
            } else {
                match look_up_lyrics(fetcher, &track.song).await {
                    Ok(None) => LyricsOutcome {
                        status: "not_found".into(),
                        file: None,
                        synced: None,
                        source: None,
                        error: None,
                    },
                    Err(e) => LyricsOutcome {
                        status: "error".into(),
                        file: None,
                        synced: None,
                        source: None,
                        error: Some(cut_json(e, TEXT_MAX_CHARS)),
                    },
                    Ok(Some(fetched)) => {
                        let target = track.file.with_extension("lrc");
                        let target_str = target.to_string_lossy().into_owned();
                        if req.dry_run {
                            LyricsOutcome {
                                status: "would_write".into(),
                                file: Some(target_str),
                                synced: Some(fetched.synced),
                                source: Some(fetched.source),
                                error: None,
                            }
                        } else {
                            let write_target = target.clone();
                            let write_bytes = fetched.content.into_bytes();
                            match tokio::task::spawn_blocking(move || {
                                write_new_file(&write_target, &write_bytes)
                            })
                            .await
                            {
                                Ok(Err(e)) if e.kind() == ErrorKind::AlreadyExists => {
                                    LyricsOutcome {
                                        status: "already_present".into(),
                                        file: Some(target_str),
                                        synced: None,
                                        source: None,
                                        error: None,
                                    }
                                }
                                Ok(Ok(())) => {
                                    lyrics_files_written += 1;
                                    info!("Wrote lyrics {}", target.display());
                                    LyricsOutcome {
                                        status: "written".into(),
                                        file: Some(target_str),
                                        synced: Some(fetched.synced),
                                        source: Some(fetched.source),
                                        error: None,
                                    }
                                }
                                Ok(Err(e)) => LyricsOutcome {
                                    status: "error".into(),
                                    file: Some(target_str),
                                    synced: Some(fetched.synced),
                                    source: Some(fetched.source),
                                    error: Some(cut_json(
                                        format!("Could not write lyrics: {e}"),
                                        TEXT_MAX_CHARS,
                                    )),
                                },
                                Err(e) => LyricsOutcome {
                                    status: "error".into(),
                                    file: Some(target_str),
                                    synced: Some(fetched.synced),
                                    source: Some(fetched.source),
                                    error: Some(cut_json(
                                        format!("Lyrics write task failed: {e}"),
                                        TEXT_MAX_CHARS,
                                    )),
                                },
                            }
                        }
                    }
                }
            };
            Some(outcome)
        } else {
            None
        };

        entries[track.idx] = Some(ExtrasEntry {
            song_id: track.song.id.clone(),
            outcome: Ok(ExtrasItemSuccess {
                song_id: track.song.id.clone(),
                song: SongFacts::from(&track.song),
                file: track.file.to_string_lossy().into_owned(),
                artwork,
                lyrics,
            }),
        });
    }

    let scan_status =
        if !skip_scan && !req.dry_run && (artwork_files_written > 0 || lyrics_files_written > 0) {
        match navidrome.navidrome_of(&user).await {
            Ok(own_navi) => {
                let outcome = trigger_and_wait_scan(
                    guard.db,
                    navidrome,
                    &user,
                    &own_navi,
                    Stage::Index,
                    SCAN_WAIT_MAX,
                )
                .await;
                Some(
                    match outcome {
                        ScanWaitOutcome::Completed => "completed",
                        ScanWaitOutcome::NoScanAccount => "no_scan_account",
                        ScanWaitOutcome::TimedOut => "timed_out",
                        ScanWaitOutcome::Failed(_) => "failed",
                    }
                    .to_string(),
                )
            }
            Err(_) => Some("no_scan_account".to_string()),
        }
    } else {
        None
    };

    Ok(ExtrasReport {
        dry_run: req.dry_run,
        album_id,
        artwork_files_written,
        lyrics_files_written,
        scan_status,
        entries: entries.into_iter().flatten().collect(),
    })
}

/// The text of a file by its byte order mark, as Navidrome reads lyrics. None: it is not text, or
/// not text that can be read here.
pub(super) fn text_of(bytes: &[u8]) -> Option<String> {
    let utf16 = |bytes: &[u8], unit: fn([u8; 2]) -> u16| {
        let pairs = bytes.chunks_exact(2);
        let whole = pairs.remainder().is_empty();
        let units: Vec<u16> = pairs.map(|pair| unit([pair[0], pair[1]])).collect();
        String::from_utf16(&units).ok().filter(|_| whole)
    };
    let text = match bytes {
        [0xFF, 0xFE, rest @ ..] => utf16(rest, u16::from_le_bytes),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, u16::from_be_bytes),
        [0xEF, 0xBB, 0xBF, rest @ ..] | rest => std::str::from_utf8(rest).ok().map(str::to_string),
    };
    text.filter(|text| !text.contains('\0'))
}

/// How many time stamps lyrics have for lines and for words. Navidrome reads more forms than
/// `parse_lrc`, such as `[hh:mm:ss.xx]` and `[mm:ss,xx]`, and all of them count.
pub(super) fn timed(text: &str) -> [usize; 2] {
    let is_time = |tag: &str| {
        tag.starts_with(|c: char| c.is_ascii_digit())
            && tag.contains(':')
            && !tag.contains(char::is_alphabetic)
    };
    [('[', ']'), ('<', '>')].map(|(open, close)| {
        (text.split(open).skip(1))
            .filter(|rest| rest.split_once(close).is_some_and(|(tag, _)| is_time(tag)))
            .count()
    })
}

/// Writes `bytes` to `target` only while nothing has that name, else ErrorKind::AlreadyExists.
/// The content is written to a hidden `.tmp` sibling and linked into place, so Navidrome's watcher
/// never sees half a file. Storage without hard links gets a plain exclusive create.
pub(crate) fn write_new_file(target: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write_new_file_with(target, bytes, |from, to| std::fs::hard_link(from, to))
}

fn write_new_file_with(
    target: &Path,
    bytes: &[u8],
    link: impl FnOnce(&Path, &Path) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let Some(parent) = target.parent() else {
        return Err(std::io::Error::new(
            ErrorKind::InvalidInput,
            "Target path has no parent directory",
        ));
    };
    let tmp = parent.join(format!("{NEW_FILE}{}.tmp", uuid::Uuid::new_v4()));
    let linked = create_exclusive(&tmp, bytes).and_then(|()| link(&tmp, target));
    let _ = std::fs::remove_file(&tmp);
    match linked {
        Err(e) if e.kind() != ErrorKind::AlreadyExists => create_exclusive(target, bytes),
        done => done,
    }
}

fn create_exclusive(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    if written.is_err() {
        let _ = std::fs::remove_file(path);
    }
    written
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::core::delete_guard::test_support::Library;
    use crate::core::jobs::runner::Acquire;
    use crate::core::test_ctx;
    use crate::services::NavidromeLookupError;
    use crate::test_navidrome::NavidromeFor;

    struct FakeFetcher {
        art: Option<FetchedArt>,
        lyrics: Option<FetchedLyrics>,
        art_calls: AtomicUsize,
        lyrics_calls: AtomicUsize,
    }

    impl FakeFetcher {
        fn with_both() -> Self {
            Self {
                art: Some(FetchedArt {
                    bytes: vec![0xFF, 0xD8, 0xFF, 0xE0, 1, 2, 3],
                    ext: "jpg",
                    source: "coverartarchive:test-release".into(),
                }),
                lyrics: Some(FetchedLyrics {
                    lyricsfile: None,
                    content: "[00:01.00] O Holy Night".into(),
                    synced: true,
                    source: "lrclib".into(),
                }),
                art_calls: AtomicUsize::new(0),
                lyrics_calls: AtomicUsize::new(0),
            }
        }
    }

    #[async_trait]
    impl ExtrasFetcher for FakeFetcher {
        async fn fetch_cover_art(
            &self,
            _release_mbid: Option<&str>,
            _recording_mbid: Option<&str>,
            _artist: &str,
            _album: &str,
        ) -> Result<Option<FetchedArt>, String> {
            self.art_calls.fetch_add(1, Ordering::SeqCst);
            Ok(self.art.clone())
        }

        async fn fetch_lyrics(
            &self,
            _artist: &str,
            _title: &str,
            _album: Option<&str>,
            _duration_s: Option<u32>,
        ) -> Result<Option<FetchedLyrics>, String> {
            self.lyrics_calls.fetch_add(1, Ordering::SeqCst);
            Ok(self.lyrics.clone())
        }
    }

    #[tokio::test]
    async fn writes_cover_once_per_album_dir_and_lyrics_per_track() {
        let lib = Library::new().await;
        lib.song("s2", "alice/A/y.flac", b"audio");
        let (acq, _) = Acquire::for_test(lib.db.clone());
        let navidrome = NavidromeFor(Err(|| NavidromeLookupError::NotLinked));
        let fetcher = FakeFetcher::with_both();

        let report = fetch_artwork_and_lyrics(
            &lib.guard(),
            &navidrome,
            &acq.queue,
            &test_ctx("alice"),
            &fetcher,
            ExtrasRequest {
                selection: TrackSelection::Songs(vec!["s1".into(), "s2".into()]),
                artwork: true,
                lyrics: true,
                dry_run: false,
                overwrite: false,
            },
        )
        .await
        .unwrap();

        assert_eq!(fetcher.art_calls.load(Ordering::SeqCst), 1);
        assert_eq!(fetcher.lyrics_calls.load(Ordering::SeqCst), 2);
        assert_eq!(report.artwork_files_written, 1);
        assert_eq!(report.lyrics_files_written, 2);

        let dir = lib.root.join("music/alice/A");
        assert_eq!(
            std::fs::read(dir.join("cover.jpg")).unwrap(),
            vec![0xFF, 0xD8, 0xFF, 0xE0, 1, 2, 3]
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("x.lrc")).unwrap(),
            "[00:01.00] O Holy Night"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("y.lrc")).unwrap(),
            "[00:01.00] O Holy Night"
        );

        for (idx, entry) in report.entries.iter().enumerate() {
            let ok = entry.outcome.as_ref().unwrap();
            let expected_art = if idx == 0 {
                "written"
            } else {
                "already_present"
            };
            assert_eq!(ok.artwork.as_ref().unwrap().status, expected_art);
            assert_eq!(ok.lyrics.as_ref().unwrap().status, "written");
            assert_eq!(ok.lyrics.as_ref().unwrap().synced, Some(true));
        }
    }

    #[tokio::test]
    async fn existing_files_stay_with_and_without_overwrite() {
        let lib = Library::new().await;
        let dir = lib.root.join("music/alice/A");
        std::fs::write(dir.join("cover.jpg"), b"old-art").unwrap();
        std::fs::write(dir.join("x.lrc"), b"old-lyrics").unwrap();

        let (acq, _) = Acquire::for_test(lib.db.clone());
        let navidrome = NavidromeFor(Err(|| NavidromeLookupError::NotLinked));
        let fetcher = FakeFetcher::with_both();

        // overwrite: false -> already_present, zero fetcher calls, files untouched.
        let skipped = fetch_artwork_and_lyrics(
            &lib.guard(),
            &navidrome,
            &acq.queue,
            &test_ctx("alice"),
            &fetcher,
            ExtrasRequest {
                selection: TrackSelection::Songs(vec!["s1".into()]),
                artwork: true,
                lyrics: true,
                dry_run: false,
                overwrite: false,
            },
        )
        .await
        .unwrap();

        assert_eq!(fetcher.art_calls.load(Ordering::SeqCst), 0);
        assert_eq!(fetcher.lyrics_calls.load(Ordering::SeqCst), 0);
        assert_eq!(skipped.artwork_files_written, 0);
        assert_eq!(skipped.lyrics_files_written, 0);
        let ok = skipped.entries[0].outcome.as_ref().unwrap();
        assert_eq!(ok.artwork.as_ref().unwrap().status, "already_present");
        assert_eq!(ok.lyrics.as_ref().unwrap().status, "already_present");
        assert_eq!(std::fs::read(dir.join("cover.jpg")).unwrap(), b"old-art");
        assert_eq!(std::fs::read(dir.join("x.lrc")).unwrap(), b"old-lyrics");

        // overwrite: true never writes from here, only a review replaces files.
        let refused = fetch_artwork_and_lyrics(
            &lib.guard(),
            &navidrome,
            &acq.queue,
            &test_ctx("alice"),
            &fetcher,
            ExtrasRequest {
                selection: TrackSelection::Songs(vec!["s1".into()]),
                artwork: true,
                lyrics: true,
                dry_run: false,
                overwrite: true,
            },
        )
        .await
        .unwrap_err();

        assert_eq!(refused.code, FailureCode::InvalidInput);
        assert_eq!(fetcher.art_calls.load(Ordering::SeqCst), 0);
        assert_eq!(std::fs::read(dir.join("cover.jpg")).unwrap(), b"old-art");
        assert_eq!(std::fs::read(dir.join("x.lrc")).unwrap(), b"old-lyrics");
    }

    #[tokio::test]
    async fn dry_run_reports_would_write_and_touches_nothing() {
        let lib = Library::new().await;
        let dir = lib.root.join("music/alice/A");
        let (acq, _) = Acquire::for_test(lib.db.clone());
        let navidrome = NavidromeFor(Err(|| NavidromeLookupError::NotLinked));
        let fetcher = FakeFetcher::with_both();

        let report = fetch_artwork_and_lyrics(
            &lib.guard(),
            &navidrome,
            &acq.queue,
            &test_ctx("alice"),
            &fetcher,
            ExtrasRequest {
                selection: TrackSelection::Songs(vec!["s1".into()]),
                artwork: true,
                lyrics: true,
                dry_run: true,
                overwrite: false,
            },
        )
        .await
        .unwrap();

        assert!(report.dry_run);
        assert_eq!(report.artwork_files_written, 0);
        assert_eq!(report.lyrics_files_written, 0);
        assert!(report.scan_status.is_none());
        let ok = report.entries[0].outcome.as_ref().unwrap();
        assert_eq!(ok.artwork.as_ref().unwrap().status, "would_write");
        assert_eq!(ok.artwork.as_ref().unwrap().bytes, Some(7));
        assert_eq!(ok.lyrics.as_ref().unwrap().status, "would_write");
        assert_eq!(ok.lyrics.as_ref().unwrap().synced, Some(true));
        assert!(!dir.join("cover.jpg").exists());
        assert!(!dir.join("x.lrc").exists());
    }

    #[tokio::test]
    async fn refuses_files_outside_callers_owned_folders() {
        let lib = Library::new().await;
        lib.song("s-bob", "bob/B/y.flac", b"audio");
        let (acq, _) = Acquire::for_test(lib.db.clone());
        let navidrome = NavidromeFor(Err(|| NavidromeLookupError::NotLinked));
        let fetcher = FakeFetcher::with_both();

        let report = fetch_artwork_and_lyrics(
            &lib.guard(),
            &navidrome,
            &acq.queue,
            &test_ctx("alice"),
            &fetcher,
            ExtrasRequest {
                selection: TrackSelection::Songs(vec!["s-bob".into()]),
                artwork: true,
                lyrics: true,
                dry_run: false,
                overwrite: false,
            },
        )
        .await
        .unwrap();

        assert_eq!(fetcher.art_calls.load(Ordering::SeqCst), 0);
        assert_eq!(fetcher.lyrics_calls.load(Ordering::SeqCst), 0);
        let err = report.entries[0].outcome.as_ref().unwrap_err();
        assert_eq!(err.code, FailureCode::DeleteOutsideLibrary);
        assert!(!lib.root.join("music/bob/B/cover.jpg").exists());
        assert!(!lib.root.join("music/bob/B/y.lrc").exists());
    }

    #[tokio::test]
    async fn refuses_request_with_both_artwork_and_lyrics_disabled() {
        let lib = Library::new().await;
        let (acq, _) = Acquire::for_test(lib.db.clone());
        let navidrome = NavidromeFor(Err(|| NavidromeLookupError::NotLinked));
        let fetcher = FakeFetcher::with_both();

        let err = fetch_artwork_and_lyrics(
            &lib.guard(),
            &navidrome,
            &acq.queue,
            &test_ctx("alice"),
            &fetcher,
            ExtrasRequest {
                selection: TrackSelection::Songs(vec!["s1".into()]),
                artwork: false,
                lyrics: false,
                dry_run: true,
                overwrite: false,
            },
        )
        .await
        .unwrap_err();

        assert_eq!(err.code, FailureCode::InvalidInput);
    }

    #[test]
    fn a_new_file_needs_no_hard_links_and_never_takes_a_taken_name() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("cover.jpg");
        let no_links = |_: &Path, _: &Path| Err(ErrorKind::Unsupported.into());
        write_new_file_with(&target, b"found", no_links).unwrap();
        for refused in [
            write_new_file_with(&target, b"again", no_links),
            write_new_file(&target, b"again"),
        ] {
            assert_eq!(refused.unwrap_err().kind(), ErrorKind::AlreadyExists);
        }
        assert_eq!(std::fs::read(&target).unwrap(), b"found");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn the_times_of_lines_and_words_are_counted() {
        for (text, counts) in [
            ("Hello world", [0, 0]),
            (
                "[ar: Someone]\n[offset:500]\n[Chorus: 2x]\nHello <3 world",
                [0, 0],
            ),
            ("[00:01.00]\nHello\n[00:02]world", [2, 0]),
            (
                "[01:00:01.00] Hello\n[00:02,00] world\n[00:03 00] again",
                [3, 0],
            ),
            ("[00:01.00][00:09.00] Hello\n[00:02.00] world", [3, 0]),
            ("[00:01.00] <00:01.00> Hello <00:01.50> world", [1, 2]),
        ] {
            assert_eq!(timed(text), counts, "{text}");
        }
    }

    #[test]
    fn text_is_read_by_its_byte_order_mark() {
        let (little, big) = (
            |text: &str| text.encode_utf16().flat_map(u16::to_le_bytes).collect(),
            |text: &str| text.encode_utf16().flat_map(u16::to_be_bytes).collect(),
        );
        let join = |mark: &[u8], text: Vec<u8>| [mark, &text].concat();
        for (bytes, text) in [
            (b"Gr\xc3\xbc\xc3\x9fe".to_vec(), Some("Grüße")),
            (b"\xef\xbb\xbfWords".to_vec(), Some("Words")),
            (join(b"\xff\xfe", little("Grüße 🎵")), Some("Grüße 🎵")),
            (join(b"\xfe\xff", big("Grüße 🎵")), Some("Grüße 🎵")),
            (Vec::new(), Some("")),
            (b"Gr\xfc\xdfe".to_vec(), None),
            (b"\xff\xfeW\0o".to_vec(), None),
            (b"\xff\xfe\x00\xd8".to_vec(), None),
            (little("Words"), None),
        ] {
            assert_eq!(text_of(&bytes).as_deref(), text, "{bytes:?}");
        }
    }

    #[tokio::test]
    async fn a_gap_gets_a_small_cover_and_a_replacement_the_largest_there_is() {
        use axum::extract::Path as At;
        use axum::http::StatusCode;

        let cover = |last: u8| Ok::<_, StatusCode>(vec![0xFF, 0xD8, 0xFF, last]);
        let app = axum::Router::new().route(
            "/release/{release}/{size}",
            axum::routing::get(
                move |At((release, size)): At<(String, String)>| async move {
                    match (release.as_str(), size.as_str()) {
                        ("huge", "front") => Ok(vec![0xFF; MAX_ART_BYTES + 1]),
                        ("busy", "front" | "front-1200") => Err(StatusCode::SERVICE_UNAVAILABLE),
                        ("full", "front") => cover(1),
                        ("full" | "huge", "front-1200") => cover(2),
                        ("full" | "huge" | "busy", "front-500") => cover(3),
                        _ => Err(StatusCode::NOT_FOUND),
                    }
                },
            ),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let fetcher = LiveExtrasFetcher::with_bases(base.clone(), base.clone(), base);
        for (release, gap, replacement) in [
            ("full", Some(3), Some(1)),
            ("huge", Some(3), Some(2)),
            ("busy", Some(3), Some(3)),
            ("none", None, None),
        ] {
            let id = Some(release);
            let small = fetcher.fetch_cover_art(id, None, "", "").await.unwrap();
            let large = fetcher.fetch_full_cover(id, None, "", "").await.unwrap();
            let last = |art: Option<FetchedArt>| art.map(|art| art.bytes[3]);
            assert_eq!((last(small), last(large)), (gap, replacement), "{release}");
        }
    }

    #[test]
    fn detects_jpeg_and_png_magic_bytes() {
        assert_eq!(detect_image_ext(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("jpg"));
        assert_eq!(detect_image_ext(&[0x89, b'P', b'N', b'G', 0x0D]), Some("png"));
        assert_eq!(detect_image_ext(b"GIF89a"), None);
    }

    #[test]
    fn parse_lrc_handles_multi_timestamps_centiseconds_milliseconds_and_metadata_tags() {
        let raw = "\u{feff}[ar:Marrow Choir]\n\
                   [ti:O Holy Night]\n\
                   [al:Winter Songs]\n\
                   [offset:-250]\n\
                   [00:12.34]First verse line\n\
                   [00:25.123]Millisecond precision\n\
                   [00:40.50][01:20.00]Repeated chorus\n\
                   [01:05:20]Colon fractional line\n";
        let parsed = parse_lrc(raw, true, Some("Marrow Choir".into()), Some("O Holy Night".into()));
        assert!(parsed.synced);
        assert_eq!(parsed.offset_ms, Some(-250));
        assert_eq!(parsed.display_artist.as_deref(), Some("Marrow Choir"));
        assert_eq!(parsed.display_title.as_deref(), Some("O Holy Night"));
        assert_eq!(
            parsed.lines,
            vec![
                TrackLyricLine { start_ms: Some(12_340), text: "First verse line".into(), words: Vec::new() },
                TrackLyricLine { start_ms: Some(25_123), text: "Millisecond precision".into(), words: Vec::new() },
                TrackLyricLine { start_ms: Some(40_500), text: "Repeated chorus".into(), words: Vec::new() },
                TrackLyricLine { start_ms: Some(65_200), text: "Colon fractional line".into(), words: Vec::new() },
                TrackLyricLine { start_ms: Some(80_000), text: "Repeated chorus".into(), words: Vec::new() },
            ]
        );
    }

    #[test]
    fn parse_lrc_falls_back_to_plain_lines_when_unsynced_or_untagged() {
        let raw = "[ar:Air]\n[ti:Playground Love]\n\nI'm a high school lover\nAnd you're my favorite flavor\n\n";
        let parsed = parse_lrc(raw, true, Some("Air".into()), Some("Playground Love".into()));
        assert!(!parsed.synced);
        assert_eq!(
            parsed.lines,
            vec![
                TrackLyricLine { start_ms: None, text: "I'm a high school lover".into(), words: Vec::new() },
                TrackLyricLine { start_ms: None, text: "And you're my favorite flavor".into(), words: Vec::new() },
            ]
        );

        let plain = parse_lrc("Line one\nLine two", false, None, None);
        assert!(!plain.synced);
        assert_eq!(plain.lines.len(), 2);
        assert_eq!(plain.lines[0].start_ms, None);
    }

    #[tokio::test]
    async fn lrclib_keeps_synced_lyrics_when_lyricsfile_is_not_text() {
        use axum::{routing::get, Json, Router};
        use serde_json::json;

        const LINE: &str = "[00:01.00]Test line";
        let app = Router::new()
            .route(
                "/api/get",
                get(|| async { Json(json!({"lyricsfile": {}, "syncedLyrics": LINE})) }),
            )
            .route(
                "/api/search",
                get(|| async {
                    Json(json!([{
                        "artistName": "Example", "trackName": "Test",
                        "lyricsfile": [], "syncedLyrics": LINE
                    }]))
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });
        let fetcher = LiveExtrasFetcher::with_bases(base.clone(), base.clone(), base);

        for result in [
            fetcher.fetch_lyrics("Example", "Test", None, None).await,
            fetcher.search_lyrics("Example", "Test", None, None).await,
        ] {
            let lyrics = result.unwrap().unwrap();
            assert!(lyrics.synced);
            assert_eq!(lyrics.content, LINE);
            assert!(lyrics.lyricsfile.is_none());
        }
    }

    #[tokio::test]
    async fn lrclib_falls_back_to_search_on_404_and_prefers_synced_closest_duration() {
        use axum::{routing::get, Json, Router};

        let app = Router::new()
            .route(
                "/api/get",
                get(|| async { axum::http::StatusCode::NOT_FOUND }),
            )
            .route(
                "/api/search",
                get(|| async {
                    Json(serde_json::json!([
                        {
                            "artistName": "Totally Different Band",
                            "trackName": "Unrelated Track",
                            "duration": 210.0,
                            "instrumental": false,
                            "syncedLyrics": "[00:01.00] Wrong song"
                        },
                        {
                            "artistName": "Air",
                            "trackName": "Playground Love",
                            "albumName": "The Virgin Suicides",
                            "duration": 213.0,
                            "instrumental": false,
                            "plainLyrics": "Plain version only"
                        },
                        {
                            "artistName": "Air",
                            "trackName": "Playground Love",
                            "albumName": "The Virgin Suicides (Live Extended)",
                            "duration": 280.0,
                            "instrumental": false,
                            "syncedLyrics": "[00:01.00] Too far duration"
                        },
                        {
                            "artistName": "Air",
                            "trackName": "Playground Love",
                            "albumName": "The Virgin Suicides",
                            "duration": 212.0,
                            "instrumental": false,
                            "syncedLyrics": "[00:10.00] I'm a high school lover"
                        }
                    ]))
                }),
            );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let base = format!("http://{addr}");
        let fetcher = LiveExtrasFetcher::with_bases(base.clone(), base.clone(), base);
        let found = fetcher
            .fetch_lyrics("Air", "Playground Love", Some("The Virgin Suicides"), Some(213))
            .await
            .unwrap()
            .expect("search fallback should find synced lyrics");
        assert!(found.synced);
        assert_eq!(found.content, "[00:10.00] I'm a high school lover");
    }

    #[tokio::test]
    async fn published_words_come_from_the_exact_song_or_the_same_recording_elsewhere() {
        use axum::extract::{Path as UrlPath, Query};
        const WORDS: &str = "lines:\n- text: Hold on\n  start_ms: 1000\n  words:\n  - text: 'Hold '\n    start_ms: 1000\n  - text: 'on'\n    start_ms: 1400\n";
        let listed = |id: i64, title: &str, duration: f64, words: bool| {
            serde_json::json!({"id": id, "trackName": title, "artistName": "Air", "duration": duration, "hasWordSync": words})
        };
        let list = serde_json::json!([
            listed(1, "Playground Love", 213.0, false),
            listed(2, "Playground Hate", 213.0, true),
            listed(3, "Playground Love", 240.0, true),
            listed(4, "Playground Love (Remastered)", 212.0, true),
        ]);
        let app = axum::Router::new()
            .route(
                "/api/get",
                axum::routing::get(|Query(q): Query<HashMap<String, String>>| async move {
                    match q["track_name"].as_str() {
                        "Exact" => Ok(axum::Json(serde_json::json!({"lyricsfile": WORDS}))),
                        "Playground Love" => Ok(axum::Json(serde_json::json!({"lyricsfile": "lines: []"}))),
                        "Busy" => Err(axum::http::StatusCode::TOO_MANY_REQUESTS),
                        _ => Err(axum::http::StatusCode::NOT_FOUND),
                    }
                }),
            )
            .route("/api/v2/search", axum::routing::get(|| async move { axum::Json(list) }))
            .route(
                "/api/get/{id}",
                axum::routing::get(|UrlPath(id): UrlPath<i64>| async move {
                    assert_eq!(id, 4, "the same song, as long, with word times");
                    axum::Json(serde_json::json!({"lyricsfile": WORDS}))
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });
        let fetcher = LiveExtrasFetcher::with_bases(base.clone(), base.clone(), base);

        for title in ["Exact", "Playground Love"] {
            let lines = fetcher.fetch_published_words("Air", title, 213).await.unwrap();
            assert_eq!(lines[0].words.len(), 2, "{title}");
        }
        assert!(fetcher.fetch_published_words("Air", "Unknown", 213).await.unwrap().is_empty());
        assert!(fetcher.fetch_published_words("Air", "Busy", 213).await.is_err());
    }

    #[test]
    fn parse_lrc_handles_spaces_between_timestamps_and_rejects_overflow() {
        assert_eq!(parse_lrc_timestamp_ms("99999999999999999999:00.00"), None);
        assert_eq!(parse_lrc_timestamp_ms("999999999999999:00.00"), None);
        let parsed = parse_lrc(
            "[00:10.00] [00:20.00]Hello world",
            true,
            None,
            None,
        );
        assert!(parsed.synced);
        assert_eq!(
            parsed.lines,
            vec![
                TrackLyricLine { start_ms: Some(10_000), text: "Hello world".into(), words: Vec::new() },
                TrackLyricLine { start_ms: Some(20_000), text: "Hello world".into(), words: Vec::new() },
            ]
        );
    }

    #[test]
    fn lrclib_fuzzy_search_does_not_cache_other_recordings_word_times() {
        let item = LrcLibSearchItem {
            artist_name: "Test artist".into(),
            track_name: "Test song".into(),
            album_name: None,
            duration: Some(225.0),
            instrumental: false,
            synced_lyrics: Some("[00:01.00]Test case".into()),
            plain_lyrics: None,
            lyricsfile: Some("timing".into()),
        };
        let found = |duration| {
            pick_best_lrclib_result(
                std::slice::from_ref(&item),
                "Test artist",
                "Test song",
                None,
                Some(duration),
            )
            .unwrap()
            .lyricsfile
        };
        assert_eq!(found(225).as_deref(), Some("timing"));
        assert!(found(205).is_none());
    }

    #[test]
    fn lrclib_exact_title_plain_beats_wrong_title_synced() {
        let items = vec![
            LrcLibSearchItem {
                lyricsfile: None,
                track_name: "Shine On Part 2".into(),
                artist_name: "Pink Floyd".into(),
                album_name: None,
                duration: Some(200.0),
                instrumental: false,
                synced_lyrics: Some("[00:01.00] Wrong part".into()),
                plain_lyrics: None,
            },
            LrcLibSearchItem {
                lyricsfile: None,
                track_name: "Shine On Part 1".into(),
                artist_name: "Pink Floyd".into(),
                album_name: None,
                duration: Some(200.0),
                instrumental: false,
                synced_lyrics: None,
                plain_lyrics: Some("Exact part 1 lyrics".into()),
            },
        ];
        let picked = pick_best_lrclib_result(&items, "Pink Floyd", "Shine On Part 1", None, Some(200))
            .expect("should pick exact title");
        assert!(!picked.synced);
        assert_eq!(picked.content, "Exact part 1 lyrics");
    }

    #[tokio::test]
    async fn refuses_non_pending_file_inside_discovery_folder() {
        let lib = Library::new().await;
        lib.song("s-disc", "alice/discovery/Balanced/d.flac", b"disc-audio");
        let (acq, _) = Acquire::for_test(lib.db.clone());
        let navidrome = NavidromeFor(Err(|| NavidromeLookupError::NotLinked));
        let fetcher = FakeFetcher::with_both();

        let report = fetch_artwork_and_lyrics(
            &lib.guard(),
            &navidrome,
            &acq.queue,
            &test_ctx("alice"),
            &fetcher,
            ExtrasRequest {
                selection: TrackSelection::Songs(vec!["s-disc".into()]),
                artwork: true,
                lyrics: true,
                dry_run: false,
                overwrite: false,
            },
        )
        .await
        .unwrap();

        assert_eq!(fetcher.art_calls.load(Ordering::SeqCst), 0);
        assert_eq!(fetcher.lyrics_calls.load(Ordering::SeqCst), 0);
        let err = report.entries[0]
            .outcome
            .as_ref()
            .expect_err("non-pending discovery file must be refused");
        assert_eq!(err.code, FailureCode::InvalidInput);
    }

    #[tokio::test]
    async fn musicbrainz_and_lrclib_refuse_redirects_and_oversized_json_while_caa_follows_redirects()
    {
        use axum::http::{header::LOCATION, StatusCode};
        use axum::routing::get;
        use axum::Router;

        let app = Router::new()
            .route(
                "/ws/2/recording/mbid-oversized",
                get(|| async {
                    let pad = "x".repeat(MAX_MUSICBRAINZ_BYTES + 1024);
                    format!(r#"{{"releases":[],"pad":"{pad}"}}"#)
                }),
            )
            .route(
                "/ws/2/recording/mbid-redirect",
                get(|| async { (StatusCode::FOUND, [(LOCATION, "/ws/2/recording/other")]) }),
            )
            .route(
                "/api/get",
                get(|| async { (StatusCode::FOUND, [(LOCATION, "/other")]) }),
            )
            .route(
                "/release/rel-1/front-500",
                get(|| async { (StatusCode::TEMPORARY_REDIRECT, [(LOCATION, "/cdn/front.jpg")]) }),
            )
            .route(
                "/cdn/front.jpg",
                get(|| async { vec![0xFFu8, 0xD8, 0xFF, 0xE0, 0x00, 0x10] }),
            );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let base = format!("http://{addr}");
        let fetcher = LiveExtrasFetcher::with_bases(base.clone(), base.clone(), base);

        let oversized = fetcher.release_mbid_for_recording("mbid-oversized").await;
        assert!(
            oversized.as_ref().is_err_and(|e| e.contains("byte limit")),
            "expected size cap error, got {oversized:?}"
        );

        let mb_redir = fetcher.release_mbid_for_recording("mbid-redirect").await;
        assert!(
            mb_redir.as_ref().is_err_and(|e| e.contains("HTTP 302")),
            "expected MusicBrainz redirect to not be followed, got {mb_redir:?}"
        );

        let lrc_redir = fetcher.fetch_lyrics("Artist", "Title", None, None).await;
        assert!(
            lrc_redir.as_ref().is_err_and(|e| e.contains("HTTP 302")),
            "expected LRCLIB redirect to not be followed, got {lrc_redir:?}"
        );

        let caa_art = fetcher
            .fetch_cover_art(Some("rel-1"), None, "Artist", "Album")
            .await
            .unwrap()
            .expect("CAA redirect should still be followed");
        assert_eq!(caa_art.ext, "jpg");
    }

    #[tokio::test(start_paused = true)]
    async fn live_fetcher_enforces_musicbrainz_1100ms_spacing() {
        let fetcher = LiveExtrasFetcher::with_bases_and_pace(
            "http://127.0.0.1:9".into(),
            "http://127.0.0.1:9".into(),
            "http://127.0.0.1:9".into(),
            MUSICBRAINZ_MIN_SPACING,
        );

        let t0 = tokio::time::Instant::now();
        fetcher.pace_musicbrainz().await;
        let t1 = tokio::time::Instant::now();
        assert_eq!(t1.duration_since(t0), Duration::ZERO);

        fetcher.pace_musicbrainz().await;
        let t2 = tokio::time::Instant::now();
        assert!(
            t2.duration_since(t1) >= MUSICBRAINZ_MIN_SPACING,
            "second MusicBrainz request must wait at least {:?}, waited {:?}",
            MUSICBRAINZ_MIN_SPACING,
            t2.duration_since(t1)
        );
    }

    #[tokio::test]
    async fn skips_cover_art_for_loose_track_in_library_root_while_writing_lyrics() {
        let lib = Library::new().await;
        lib.song("s-loose", "alice/loose.flac", b"audio");
        let (acq, _) = Acquire::for_test(lib.db.clone());
        let navidrome = NavidromeFor(Err(|| NavidromeLookupError::NotLinked));
        let fetcher = FakeFetcher::with_both();

        let report = fetch_artwork_and_lyrics(
            &lib.guard(),
            &navidrome,
            &acq.queue,
            &test_ctx("alice"),
            &fetcher,
            ExtrasRequest {
                selection: TrackSelection::Songs(vec!["s-loose".into()]),
                artwork: true,
                lyrics: true,
                dry_run: false,
                overwrite: false,
            },
        )
        .await
        .unwrap();

        assert_eq!(fetcher.art_calls.load(Ordering::SeqCst), 0);
        assert_eq!(fetcher.lyrics_calls.load(Ordering::SeqCst), 1);
        assert_eq!(report.artwork_files_written, 0);
        assert_eq!(report.lyrics_files_written, 1);

        let root_dir = lib.root.join("music/alice");
        assert!(!root_dir.join("cover.jpg").exists());
        assert!(!root_dir.join("cover.png").exists());
        assert_eq!(
            std::fs::read_to_string(root_dir.join("loose.lrc")).unwrap(),
            "[00:01.00] O Holy Night"
        );

        let ok = report.entries[0].outcome.as_ref().unwrap();
        let art = ok.artwork.as_ref().unwrap();
        assert_eq!(art.status, "skipped");
        assert!(art.file.is_none());
        assert!(art.error.is_none());
        assert_eq!(ok.lyrics.as_ref().unwrap().status, "written");
    }

    #[test]
    fn caa_redirect_allowlist_permits_only_caa_and_archive_org_over_http_https() {
        let allowed = [
            "https://coverartarchive.org/release/abc/front-500",
            "http://coverartarchive.org/release/abc/front",
            "https://archive.org/download/mbid-abc/front.jpg",
            "https://ia801500.us.archive.org/27/items/mbid-abc/front-500.jpg",
            "http://ia601500.us.archive.org/27/items/mbid-abc/front-500.jpg",
            "https://COVERARTARCHIVE.ORG./release/abc/front",
        ];
        for raw in allowed {
            let url = reqwest::Url::parse(raw).unwrap();
            assert!(
                is_allowed_caa_redirect_url(&url),
                "expected allowed CAA redirect URL: {raw}"
            );
        }

        let blocked = [
            "http://127.0.0.1/secret.jpg",
            "http://169.254.169.254/latest/meta-data/",
            "https://localhost/front.jpg",
            "https://evil-archive.org/front.jpg",
            "https://archive.org.evil.com/front.jpg",
            "https://evil.example/front.jpg",
            "https://archive.org@evil.example/front.jpg",
            "ftp://archive.org/download/front.jpg",
            "file:///etc/passwd",
        ];
        for raw in blocked {
            let url = reqwest::Url::parse(raw).unwrap();
            assert!(
                !is_allowed_caa_redirect_url(&url),
                "expected blocked CAA redirect URL: {raw}"
            );
        }
    }
}
