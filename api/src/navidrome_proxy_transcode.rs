//! Bounded, single-flight, temp-file-backed HTTP `206 Partial Content` cache for non-seekable
//! Navidrome transcode streams.
//!
//! When Navidrome has a transcode cache miss (or `TranscodingCacheSize = "0MB"`), it ignores
//! inbound `Range` headers and returns a chunked `200 OK` + `Accept-Ranges: none` response
//! without `Content-Length`. Browsers such as iOS Safari / CoreMedia probe audio with
//! `Range: bytes=0-1` and stall or cannot seek on chunked `200 OK` + `Accept-Ranges: none`.
//!
//! This module caches ONLY non-seekable `audio/*` transcode responses from `/rest/stream` so
//! the proxy can answer `Range` probes and seeks with exact RFC 9110 `206 Partial Content`
//! responses while keeping `format=raw`, `download`, `getCoverArt`, `timeOffset > 0`, and
//! seekable Navidrome `200`/`206` responses (raw files and Navidrome fscache hits) on the
//! zero-buffer passthrough path.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::SeekFrom;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::{
    body::{Body, Bytes},
    http::{
        header::{
            ACCEPT_RANGES, CACHE_CONTROL, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_SECURITY_POLICY,
            CONTENT_TYPE, ETAG, IF_RANGE, RANGE, VARY,
        },
        HeaderMap, HeaderName, HeaderValue, Method, StatusCode,
    },
    response::{IntoResponse, Response},
};
use futures::{stream, StreamExt};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio::sync::watch;
use uuid::Uuid;

pub(crate) const MAX_CACHE_BYTES: u64 = 256 * 1024 * 1024;
pub(crate) const MAX_ENTRY_BYTES: u64 = 128 * 1024 * 1024;
pub(crate) const MAX_ENTRIES: usize = 32;
pub(crate) const ENTRY_TTL: Duration = Duration::from_secs(1800);
pub(crate) const MAX_INFLIGHT_FILLS: usize = 8;
pub(crate) const NEGATIVE_CACHE_TTL: Duration = Duration::from_secs(600);
pub(crate) const MAX_NEGATIVE_ENTRIES: usize = 64;
pub(crate) const AUTH_CACHE_TTL: Duration = Duration::from_secs(45);
pub(crate) const MAX_AUTH_CACHE_ENTRIES: usize = 128;

const FILL_TIMEOUT: Duration = Duration::from_secs(120);
const STREAM_CHUNK_SIZE: usize = 64 * 1024;
const CACHE_DIR_PREFIX: &str = "soulbeet-transcode-v1-";
const MAX_FORMAT_LEN: usize = 16;
/// Canonical `TranscodeKey.format` sentinel when the `format` query param is omitted or empty
/// (Navidrome player-level transcoding). Starts with `_` so it can never collide with explicit
/// ASCII-alphanumeric `format` values such as `format=default`.
pub(crate) const DEFAULT_FORMAT_KEY: &str = "_default";

const X_ACCEL_BUFFERING: HeaderName = HeaderName::from_static("x-accel-buffering");
const X_CONTENT_TYPE_OPTIONS: HeaderName = HeaderName::from_static("x-content-type-options");
const PROXY_CSP: HeaderValue = HeaderValue::from_static("default-src 'none'; sandbox");
const VARY_AUTH: HeaderValue = HeaderValue::from_static("Cookie, Authorization");
const CACHE_CONTROL_PRIVATE: HeaderValue = HeaderValue::from_static("private, no-cache");
const CACHE_CONTROL_NO_STORE: HeaderValue = HeaderValue::from_static("no-store");

/// Normalized cache key for a Navidrome transcoded audio stream.
///
/// Scoped by `navidrome_user` (preventing cross-user library ACL leaks) and `client_name`
/// (preventing cross-player transcoding profile leaks).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct TranscodeKey {
    pub(crate) upstream_base: String,
    pub(crate) navidrome_user: String,
    pub(crate) client_name: String,
    pub(crate) song_id: String,
    pub(crate) format: String,
    pub(crate) max_bit_rate: u32,
}

/// Extracts a [`TranscodeKey`] if and only if the request is eligible for transcode caching:
/// - `canonical == "stream"` (`stream` or `stream.view`)
/// - unambiguous non-empty `navidrome_user` (from `authenticated_user` in proxy-header auth mode,
///   or a single unambiguous non-empty `u` query param in Subsonic query-auth mode)
/// - unambiguous optional `c` client name (empty string if absent; bypassed if duplicated)
/// - single unambiguous non-empty `id`
/// - single unambiguous optional `format`: absent or empty maps to [`DEFAULT_FORMAT_KEY`]
///   (allowing Navidrome player-level transcodes to be cached if upstream responds non-seekably);
///   explicit values must be length `1..=16` ASCII alphanumeric, lowercased, not `raw`
/// - single optional `maxBitRate` strictly parsed as `u32` (absent, `""`, or `"0"` -> `0u32`;
///   non-numeric, negative, overflowing, or duplicated -> bypassed)
/// - `timeOffset` is absent, empty, or `"0"`
pub(crate) fn extract_transcode_key(
    canonical: &str,
    upstream_base: &str,
    query_pairs: &[(String, String)],
    authenticated_user: Option<&str>,
) -> Option<TranscodeKey> {
    if canonical != "stream" {
        return None;
    }

    // Never cache requests seeking via `timeOffset` (e.g. `timeOffset=30`).
    for (k, v) in query_pairs {
        if k == "timeOffset" {
            let trimmed = v.trim();
            if !trimmed.is_empty() && trimmed != "0" {
                return None;
            }
        }
    }

    let navidrome_user = match authenticated_user {
        Some(user) => {
            let trimmed = user.trim();
            if trimmed.is_empty() {
                return None;
            }
            trimmed.to_string()
        }
        None => match single_param(query_pairs, "u") {
            SingleParam::Single(v) if !v.is_empty() => v.to_string(),
            SingleParam::Missing | SingleParam::Single(_) | SingleParam::Duplicated => return None,
        },
    };

    let client_name = match single_param(query_pairs, "c") {
        SingleParam::Missing => String::new(),
        SingleParam::Single(v) => v.to_string(),
        SingleParam::Duplicated => return None,
    };

    let song_id = match single_param(query_pairs, "id") {
        SingleParam::Single(v) if !v.is_empty() => v.to_string(),
        SingleParam::Missing | SingleParam::Single(_) | SingleParam::Duplicated => return None,
    };

    let format = match single_param(query_pairs, "format") {
        SingleParam::Missing | SingleParam::Single("") => DEFAULT_FORMAT_KEY.to_string(),
        SingleParam::Duplicated => return None,
        SingleParam::Single(format_raw) => {
            if format_raw.len() > MAX_FORMAT_LEN
                || !format_raw.bytes().all(|b| b.is_ascii_alphanumeric())
                || format_raw.eq_ignore_ascii_case("raw")
            {
                return None;
            }
            format_raw.to_ascii_lowercase()
        }
    };

    let max_bit_rate = match single_param(query_pairs, "maxBitRate") {
        SingleParam::Missing => 0u32,
        SingleParam::Duplicated => return None,
        SingleParam::Single("") => 0u32,
        SingleParam::Single(v) => {
            if !v.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            v.parse::<u32>().ok()?
        }
    };

    let upstream_base = normalize_upstream_base(upstream_base);

    Some(TranscodeKey {
        upstream_base,
        navidrome_user,
        client_name,
        song_id,
        format,
        max_bit_rate,
    })
}

enum SingleParam<'a> {
    Missing,
    Single(&'a str),
    Duplicated,
}

fn single_param<'a>(query_pairs: &'a [(String, String)], name: &str) -> SingleParam<'a> {
    let mut found: Option<&'a str> = None;
    for (k, v) in query_pairs {
        if k == name {
            if found.is_some() {
                return SingleParam::Duplicated;
            }
            found = Some(v.trim());
        }
    }
    match found {
        None => SingleParam::Missing,
        Some(v) => SingleParam::Single(v),
    }
}

fn normalize_upstream_base(raw: &str) -> String {
    let trimmed = raw.trim();
    match url::Url::parse(trimmed) {
        Ok(u) => u.as_str().trim_end_matches('/').to_string(),
        Err(_) => trimmed.trim_end_matches('/').to_string(),
    }
}

fn single_param_raw<'a>(query_pairs: &'a [(String, String)], name: &str) -> SingleParam<'a> {
    let mut found: Option<&'a str> = None;
    for (k, v) in query_pairs {
        if k == name {
            if found.is_some() {
                return SingleParam::Duplicated;
            }
            found = Some(v.as_str());
        }
    }
    match found {
        None => SingleParam::Missing,
        Some(v) => SingleParam::Single(v),
    }
}

fn hash_opt_field(hasher: &mut Sha256, value: Option<&str>) {
    match value {
        None => hasher.update([0u8]),
        Some(v) => {
            hasher.update([1u8]);
            hasher.update((v.len() as u64).to_be_bytes());
            hasher.update(v.as_bytes());
        }
    }
}

/// Computes a SHA-256 digest keying a verified Subsonic query-auth credential tuple for
/// `(upstream_base, u, t, s, p)` so zero raw credentials are stored in memory.
///
/// Enforces a single non-empty `u`, at most one each of `t`, `s`, `p`, and at least one
/// complete credential form (`t` & `s`, or `p`). Returns `None` if any auth param is
/// duplicated or incomplete.
pub(crate) fn extract_auth_cache_key(
    upstream_base: &str,
    query_pairs: &[(String, String)],
) -> Option<[u8; 32]> {
    let u = match single_param_raw(query_pairs, "u") {
        SingleParam::Single(v) if !v.trim().is_empty() => v,
        SingleParam::Missing | SingleParam::Single(_) | SingleParam::Duplicated => return None,
    };
    let t = match single_param_raw(query_pairs, "t") {
        SingleParam::Missing => None,
        SingleParam::Single(v) => Some(v),
        SingleParam::Duplicated => return None,
    };
    let s = match single_param_raw(query_pairs, "s") {
        SingleParam::Missing => None,
        SingleParam::Single(v) => Some(v),
        SingleParam::Duplicated => return None,
    };
    let p = match single_param_raw(query_pairs, "p") {
        SingleParam::Missing => None,
        SingleParam::Single(v) => Some(v),
        SingleParam::Duplicated => return None,
    };

    let has_token =
        t.is_some_and(|v| !v.trim().is_empty()) && s.is_some_and(|v| !v.trim().is_empty());
    let has_password = p.is_some_and(|v| !v.trim().is_empty());
    if !has_token && !has_password {
        return None;
    }

    let base = normalize_upstream_base(upstream_base);
    let mut hasher = Sha256::new();
    hash_opt_field(&mut hasher, Some(&base));
    hash_opt_field(&mut hasher, Some(u));
    hash_opt_field(&mut hasher, t);
    hash_opt_field(&mut hasher, s);
    hash_opt_field(&mut hasher, p);
    Some(hasher.finalize().into())
}

/// Returns the `Content-Type` header value if and only if its media type starts with `audio/`
/// (case-insensitive) and has a non-empty subtype.
pub(crate) fn audio_content_type(headers: &HeaderMap) -> Option<HeaderValue> {
    let val = headers.get(CONTENT_TYPE)?;
    let s = val.to_str().ok()?.trim();
    let media_type = s.split(';').next().unwrap_or("").trim();
    if media_type.len() <= 6 || !media_type[..6].eq_ignore_ascii_case("audio/") {
        return None;
    }
    let subtype = media_type[6..].trim();
    if subtype.is_empty() {
        return None;
    }
    Some(val.clone())
}

/// Returns `true` when a `200 OK` audio response from Navidrome is non-seekable and should be
/// buffered into the transcode cache to enable `206 Partial Content` range serving.
pub(crate) fn is_non_seekable_response(
    upstream_headers: &HeaderMap,
    client_req_headers: &HeaderMap,
) -> bool {
    let accept_ranges = upstream_headers
        .get(ACCEPT_RANGES)
        .and_then(|v| v.to_str().ok())
        .map(str::trim);
    let accept_ranges_is_none = accept_ranges.is_some_and(|v| v.eq_ignore_ascii_case("none"));
    let accept_ranges_is_bytes = accept_ranges.is_some_and(|v| v.eq_ignore_ascii_case("bytes"));
    let has_content_length = upstream_headers.contains_key(CONTENT_LENGTH);
    let client_sent_range = client_req_headers.contains_key(RANGE);

    (!accept_ranges_is_bytes || !has_content_length) && (client_sent_range || accept_ranges_is_none)
}

/// Outcome of parsing an RFC 9110 single byte range against a known representation length.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ByteRangeResult {
    /// Ignore the `Range` header and return the full `200 OK` representation (invalid syntax,
    /// unsupported unit, or multi-range).
    Ignore,
    /// Valid inclusive byte range `start..=end` -> return `206 Partial Content`.
    Satisfiable { start: u64, end: u64 },
    /// Syntactically valid range that does not overlap the representation -> return `416`.
    Unsatisfiable,
}

fn is_ascii_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// Parses an HTTP `Range` header value according to RFC 9110 Section 14.1.2 for single ranges.
///
/// Multi-range headers and syntactically invalid range headers return [`ByteRangeResult::Ignore`]
/// so the caller falls back to serving the full `200 OK` representation.
pub(crate) fn parse_byte_range(range_header: &str, total_size: u64) -> ByteRangeResult {
    let trimmed = range_header.trim();
    let Some((unit, rest)) = trimmed.split_once('=') else {
        return ByteRangeResult::Ignore;
    };
    if !unit.trim().eq_ignore_ascii_case("bytes") {
        return ByteRangeResult::Ignore;
    }
    let range_set = rest.trim();
    if range_set.is_empty() || range_set.contains(',') {
        return ByteRangeResult::Ignore;
    }
    let Some((start_raw, end_raw)) = range_set.split_once('-') else {
        return ByteRangeResult::Ignore;
    };
    let start_s = start_raw.trim();
    let end_s = end_raw.trim();

    if start_s.is_empty() && end_s.is_empty() {
        return ByteRangeResult::Ignore;
    }

    // Suffix range: `bytes=-N`
    if start_s.is_empty() {
        if !is_ascii_digits(end_s) {
            return ByteRangeResult::Ignore;
        }
        let suffix = end_s.parse::<u64>().unwrap_or(u64::MAX);
        if suffix == 0 || total_size == 0 {
            return ByteRangeResult::Unsatisfiable;
        }
        let len = suffix.min(total_size);
        let start = total_size - len;
        let end = total_size - 1;
        return ByteRangeResult::Satisfiable { start, end };
    }

    // Open-ended range: `bytes=start-`
    if end_s.is_empty() {
        if !is_ascii_digits(start_s) {
            return ByteRangeResult::Ignore;
        }
        let Ok(start) = start_s.parse::<u64>() else {
            return ByteRangeResult::Unsatisfiable;
        };
        if total_size == 0 || start >= total_size {
            return ByteRangeResult::Unsatisfiable;
        }
        return ByteRangeResult::Satisfiable {
            start,
            end: total_size - 1,
        };
    }

    // Bounded range: `bytes=start-end`
    if !is_ascii_digits(start_s) || !is_ascii_digits(end_s) {
        return ByteRangeResult::Ignore;
    }
    let start_u128 = start_s.parse::<u128>();
    let end_u128 = end_s.parse::<u128>();
    match (start_u128, end_u128) {
        (Ok(s), Ok(e)) if s > e => return ByteRangeResult::Ignore,
        (Err(_), Ok(_)) => return ByteRangeResult::Ignore,
        _ => {}
    }

    let Ok(start) = start_s.parse::<u64>() else {
        return ByteRangeResult::Unsatisfiable;
    };
    let end = end_s.parse::<u64>().unwrap_or(u64::MAX);
    if start > end {
        return ByteRangeResult::Ignore;
    }
    if total_size == 0 || start >= total_size {
        return ByteRangeResult::Unsatisfiable;
    }
    let clamped_end = end.min(total_size - 1);
    ByteRangeResult::Satisfiable {
        start,
        end: clamped_end,
    }
}

/// Formats a SHA-256 content digest as an RFC 9110 strong ETag (`"<64-hex>"`).
fn format_content_etag(digest: impl AsRef<[u8]>) -> HeaderValue {
    let bytes = digest.as_ref();
    let mut etag = String::with_capacity(bytes.len() * 2 + 2);
    etag.push('"');
    for b in bytes {
        let _ = write!(&mut etag, "{b:02x}");
    }
    etag.push('"');
    HeaderValue::from_str(&etag).expect("hex strong ETag is valid ASCII")
}

/// Scans `std::env::temp_dir()` for stale `soulbeet-transcode-v1-<pid>-*` directories left behind
/// by prior crashed/killed Soulbeet processes and removes them best-effort.
///
/// Must ONLY be invoked when initializing the production singleton cache (never inside
/// `TranscodeCache::new()` used by parallel unit tests).
pub(crate) fn sweep_stale_temp_dirs() {
    sweep_stale_temp_dirs_in(&std::env::temp_dir(), std::process::id(), ENTRY_TTL);
}

pub(crate) fn sweep_stale_temp_dirs_in(root: &Path, current_pid: u32, max_age: Duration) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else {
            continue;
        };
        let Some(rest) = name.strip_prefix(CACHE_DIR_PREFIX) else {
            continue;
        };
        let Some((pid_str, _)) = rest.split_once('-') else {
            continue;
        };
        let Ok(pid) = pid_str.parse::<u32>() else {
            continue;
        };
        if pid == current_pid {
            continue;
        }
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_dir() || meta.file_type().is_symlink() {
            continue;
        }
        if is_pid_dir_stale(pid, &meta, max_age) {
            let _ = std::fs::remove_dir_all(&path);
        }
    }
}

fn is_pid_dir_stale(pid: u32, meta: &std::fs::Metadata, max_age: Duration) -> bool {
    #[cfg(target_os = "linux")]
    {
        if Path::new("/proc").is_dir() {
            return !Path::new(&format!("/proc/{pid}")).exists();
        }
    }
    let _ = pid;
    meta.modified()
        .ok()
        .and_then(|mtime| mtime.elapsed().ok())
        .is_some_and(|age| age > max_age)
}

/// Owned per-cache temp directory; removed recursively when the last reference drops.
struct TempCacheDir {
    path: PathBuf,
}

impl Drop for TempCacheDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// Owned cached temp file; unlinked when evicted AND no active readers remain.
struct TempEntryFile {
    path: PathBuf,
    _dir: Arc<TempCacheDir>,
}

impl Drop for TempEntryFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Removes a partial temp file if the fill fails, panics, or is cancelled by a timeout.
struct PartialFileGuard {
    path: Option<PathBuf>,
}

impl PartialFileGuard {
    fn new(path: PathBuf) -> Self {
        Self { path: Some(path) }
    }

    fn disarm(&mut self) -> PathBuf {
        self.path.take().expect("partial file already disarmed")
    }
}

impl Drop for PartialFileGuard {
    fn drop(&mut self) {
        if let Some(path) = self.path.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Immutable metadata + owned file handle for a completed cached transcode.
pub(crate) struct CachedEntry {
    file: TempEntryFile,
    pub(crate) size: u64,
    pub(crate) content_type: HeaderValue,
    pub(crate) etag: HeaderValue,
    pub(crate) created_at: Instant,
}

impl CachedEntry {
    pub(crate) fn path(&self) -> &Path {
        &self.file.path
    }
}

struct CacheSlot {
    entry: Arc<CachedEntry>,
    last_accessed: Instant,
    access_seq: u64,
}

#[derive(Clone)]
pub(crate) enum InflightState {
    Pending,
    Ready(Arc<CachedEntry>),
    /// Upstream did not produce a cacheable non-seekable audio stream (e.g. Navidrome returned
    /// `206 Partial Content`, seekable `200`, or an auth/Subsonic error); waiters should fall
    /// through to upstream normally.
    PassThrough,
    /// Upstream stream failed, timed out, was empty, or exceeded `max_entry_bytes`.
    Failed,
}

struct InflightSlot {
    slot_id: u64,
    rx: watch::Receiver<InflightState>,
}

struct CacheInner {
    entries: HashMap<TranscodeKey, CacheSlot>,
    total_bytes: u64,
    access_seq: u64,
    next_slot_id: u64,
    inflight: HashMap<TranscodeKey, InflightSlot>,
    negative_cache: HashMap<TranscodeKey, Instant>,
}

/// Result of attempting to claim a single-flight slot ONLY when the key is neither cached nor
/// inflight (used for query-auth requests so auth is verified via `/rest/ping` before reading or
/// joining an existing entry).
pub(crate) enum ClaimMissResult {
    Claimed(InflightGuard),
    ExistsOrInflight,
    /// Bypass the cache and stream directly from upstream (in-flight saturation or negative cache).
    Bypass,
}

/// Result of inspecting or claiming a slot in [`TranscodeCache`] before hitting upstream.
pub(crate) enum CacheLookup {
    Hit(Arc<CachedEntry>),
    Inflight(watch::Receiver<InflightState>),
    Claimed(InflightGuard),
    Miss,
    /// Bypass the cache and stream directly from upstream (in-flight saturation or negative cache).
    Bypass,
}

/// Error returned by [`serve_cached_entry`] when the cached temp file could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ServeError {
    /// Cached temp file vanished on disk (`ErrorKind::NotFound`); entry was evicted so the caller
    /// can transparently fall through to upstream Navidrome.
    EvictedMissing,
    /// Non-recoverable I/O error opening or seeking the cached temp file.
    IoError,
}

/// RAII guard for an active single-flight leader slot.
///
/// If dropped without calling [`InflightGuard::complete_ready`] or
/// [`InflightGuard::complete_failed`], releases the slot and wakes waiters with
/// [`InflightState::PassThrough`].
pub(crate) struct InflightGuard {
    cache: Arc<TranscodeCache>,
    key: TranscodeKey,
    slot_id: u64,
    tx: Option<watch::Sender<InflightState>>,
    rx: watch::Receiver<InflightState>,
}

impl InflightGuard {
    pub(crate) fn subscribe(&self) -> watch::Receiver<InflightState> {
        self.rx.clone()
    }

    pub(crate) fn complete_ready(mut self, entry: Arc<CachedEntry>) {
        if let Some(tx) = self.tx.take() {
            self.cache
                .finish_fill_ready(&self.key, self.slot_id, Arc::clone(&entry));
            let _ = tx.send(InflightState::Ready(entry));
        }
    }

    pub(crate) fn complete_failed(mut self) {
        if let Some(tx) = self.tx.take() {
            self.cache.release_inflight(&self.key, self.slot_id);
            let _ = tx.send(InflightState::Failed);
        }
    }
}

impl Drop for InflightGuard {
    fn drop(&mut self) {
        if let Some(tx) = self.tx.take() {
            self.cache.release_inflight(&self.key, self.slot_id);
            let _ = tx.send(InflightState::PassThrough);
        }
    }
}

/// Bounded LRU temp-file cache with single-flight coalescing for Navidrome transcode streams.
pub(crate) struct TranscodeCache {
    dir: Arc<TempCacheDir>,
    max_cache_bytes: u64,
    max_entry_bytes: u64,
    max_entries: usize,
    ttl: Duration,
    max_inflight_fills: usize,
    negative_ttl: Duration,
    max_negative_entries: usize,
    auth_cache_ttl: Duration,
    max_auth_cache_entries: usize,
    inner: Mutex<CacheInner>,
    auth_cache: Mutex<HashMap<[u8; 32], Instant>>,
}

impl TranscodeCache {
    pub(crate) fn new() -> Self {
        Self::with_limits(
            MAX_CACHE_BYTES,
            MAX_ENTRY_BYTES,
            MAX_ENTRIES,
            ENTRY_TTL,
            MAX_INFLIGHT_FILLS,
        )
    }

    pub(crate) fn with_limits(
        max_cache_bytes: u64,
        max_entry_bytes: u64,
        max_entries: usize,
        ttl: Duration,
        max_inflight_fills: usize,
    ) -> Self {
        let dir_path = std::env::temp_dir().join(format!(
            "{CACHE_DIR_PREFIX}{}-{}",
            std::process::id(),
            Uuid::new_v4()
        ));
        Self {
            dir: Arc::new(TempCacheDir { path: dir_path }),
            max_cache_bytes,
            max_entry_bytes,
            max_entries,
            ttl,
            max_inflight_fills,
            negative_ttl: NEGATIVE_CACHE_TTL,
            max_negative_entries: MAX_NEGATIVE_ENTRIES,
            auth_cache_ttl: AUTH_CACHE_TTL,
            max_auth_cache_entries: MAX_AUTH_CACHE_ENTRIES,
            inner: Mutex::new(CacheInner {
                entries: HashMap::new(),
                total_bytes: 0,
                access_seq: 0,
                next_slot_id: 0,
                inflight: HashMap::new(),
                negative_cache: HashMap::new(),
            }),
            auth_cache: Mutex::new(HashMap::new()),
        }
    }

    /// Returns `true` if `auth_key` has a non-expired positive verification entry.
    /// Prunes an expired entry if encountered.
    pub(crate) fn is_auth_verified(&self, auth_key: &[u8; 32]) -> bool {
        let now = Instant::now();
        let mut cache = self.auth_cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(&expires_at) = cache.get(auth_key) {
            if now < expires_at {
                return true;
            }
            cache.remove(auth_key);
        }
        false
    }

    /// Records a positive Subsonic credential verification for `auth_key` bounded by
    /// `auth_cache_ttl` and `max_auth_cache_entries`. Never call for failed/rejected auth.
    pub(crate) fn record_auth_verified(&self, auth_key: [u8; 32]) {
        if self.max_auth_cache_entries == 0 || self.auth_cache_ttl.is_zero() {
            return;
        }
        let now = Instant::now();
        let expires_at = now + self.auth_cache_ttl;
        let mut cache = self.auth_cache.lock().unwrap_or_else(|e| e.into_inner());
        cache.retain(|_, exp| now < *exp);
        if !cache.contains_key(&auth_key) && cache.len() >= self.max_auth_cache_entries {
            if let Some(oldest_key) = cache
                .iter()
                .min_by_key(|(_, exp)| **exp)
                .map(|(k, _)| *k)
            {
                cache.remove(&oldest_key);
            }
        }
        cache.insert(auth_key, expires_at);
    }

    fn effective_max_entry_bytes(&self) -> u64 {
        self.max_entry_bytes.min(self.max_cache_bytes)
    }

    fn is_negative_cached_locked(
        &self,
        inner: &mut CacheInner,
        key: &TranscodeKey,
        now: Instant,
    ) -> bool {
        if let Some(&recorded_at) = inner.negative_cache.get(key) {
            if now.duration_since(recorded_at) < self.negative_ttl {
                return true;
            }
            inner.negative_cache.remove(key);
        }
        false
    }

    fn record_oversized(&self, key: &TranscodeKey) {
        if self.max_negative_entries == 0 {
            return;
        }
        let now = Instant::now();
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner
            .negative_cache
            .retain(|_, recorded_at| now.duration_since(*recorded_at) < self.negative_ttl);
        if !inner.negative_cache.contains_key(key)
            && inner.negative_cache.len() >= self.max_negative_entries
        {
            if let Some(oldest_key) = inner
                .negative_cache
                .iter()
                .min_by_key(|(_, recorded_at)| **recorded_at)
                .map(|(k, _)| k.clone())
            {
                inner.negative_cache.remove(&oldest_key);
            }
        }
        inner.negative_cache.insert(key.clone(), now);
    }

    /// Evicts every cached entry and negative-cache entry whose `song_id` matches `song_id`,
    /// across all users, clients, formats, and bitrates. Also detaches any matching in-flight
    /// fill so it cannot re-insert stale audio after deletion/replacement.
    pub(crate) fn invalidate_song(&self, song_id: &str) {
        let trimmed = song_id.trim();
        if trimmed.is_empty() {
            return;
        }
        let mut evicted = Vec::new();
        {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let matching_keys: Vec<TranscodeKey> = inner
                .entries
                .keys()
                .filter(|k| k.song_id == trimmed)
                .cloned()
                .collect();
            for k in matching_keys {
                if let Some(old) = inner.entries.remove(&k) {
                    inner.total_bytes = inner.total_bytes.saturating_sub(old.entry.size);
                    evicted.push(old.entry);
                }
            }
            inner.negative_cache.retain(|k, _| k.song_id != trimmed);
            inner.inflight.retain(|k, _| k.song_id != trimmed);
        }
        drop(evicted);
    }

    /// Evicts `key` only if it still points to the exact same [`CachedEntry`] instance.
    pub(crate) fn evict_if_same(&self, key: &TranscodeKey, entry: &Arc<CachedEntry>) {
        let mut evicted = None;
        {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if inner
                .entries
                .get(key)
                .is_some_and(|slot| Arc::ptr_eq(&slot.entry, entry))
            {
                if let Some(removed) = inner.entries.remove(key) {
                    inner.total_bytes = inner.total_bytes.saturating_sub(removed.entry.size);
                    evicted = Some(removed.entry);
                }
            }
        }
        drop(evicted);
    }

    /// Inspects the cache for `key` without touching LRU timestamps or claiming an inflight slot.
    /// Used when query-auth callers need to verify Subsonic credentials before reading or waiting.
    pub(crate) fn peek_status(&self, key: &TranscodeKey) -> PeekStatus {
        let now = Instant::now();
        let mut evicted = Vec::new();
        let status = {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(slot) = inner.entries.get(key) {
                if now.duration_since(slot.entry.created_at) < self.ttl {
                    PeekStatus::Cached
                } else if let Some(expired) = inner.entries.remove(key) {
                    inner.total_bytes = inner.total_bytes.saturating_sub(expired.entry.size);
                    evicted.push(expired.entry);
                    if inner.inflight.contains_key(key) {
                        PeekStatus::Inflight
                    } else {
                        PeekStatus::Miss
                    }
                } else {
                    PeekStatus::Miss
                }
            } else if inner.inflight.contains_key(key) {
                PeekStatus::Inflight
            } else {
                PeekStatus::Miss
            }
        };
        drop(evicted);
        status
    }

    /// Atomically claims the single-flight leader slot ONLY when `key` is neither cached nor
    /// inflight. Returns [`ClaimMissResult::ExistsOrInflight`] without touching LRU timestamps
    /// when a cached entry or inflight fill already exists, or [`ClaimMissResult::Bypass`] when
    /// `key` is negative-cached or concurrent fills are at capacity.
    pub(crate) fn try_claim_on_miss_only(
        self: &Arc<Self>,
        key: &TranscodeKey,
    ) -> ClaimMissResult {
        let now = Instant::now();
        let mut evicted = Vec::new();
        let result = {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(slot) = inner.entries.get(key) {
                if now.duration_since(slot.entry.created_at) < self.ttl {
                    ClaimMissResult::ExistsOrInflight
                } else {
                    if let Some(expired) = inner.entries.remove(key) {
                        inner.total_bytes = inner.total_bytes.saturating_sub(expired.entry.size);
                        evicted.push(expired.entry);
                    }
                    if self.is_negative_cached_locked(&mut inner, key, now) {
                        ClaimMissResult::Bypass
                    } else if inner.inflight.contains_key(key) {
                        ClaimMissResult::ExistsOrInflight
                    } else {
                        match Self::lookup_inflight_or_claim_locked(self, &mut inner, key, true) {
                            CacheLookup::Claimed(guard) => ClaimMissResult::Claimed(guard),
                            CacheLookup::Bypass => ClaimMissResult::Bypass,
                            _ => ClaimMissResult::ExistsOrInflight,
                        }
                    }
                }
            } else if self.is_negative_cached_locked(&mut inner, key, now) {
                ClaimMissResult::Bypass
            } else if inner.inflight.contains_key(key) {
                ClaimMissResult::ExistsOrInflight
            } else {
                match Self::lookup_inflight_or_claim_locked(self, &mut inner, key, true) {
                    CacheLookup::Claimed(guard) => ClaimMissResult::Claimed(guard),
                    CacheLookup::Bypass => ClaimMissResult::Bypass,
                    _ => ClaimMissResult::ExistsOrInflight,
                }
            }
        };
        drop(evicted);
        result
    }

    /// Looks up a cached entry or active inflight fill, and if `claim_on_miss` is `true`,
    /// atomically claims the single-flight slot so concurrent requests coalesce.
    pub(crate) fn lookup_or_claim(
        self: &Arc<Self>,
        key: &TranscodeKey,
        claim_on_miss: bool,
    ) -> CacheLookup {
        let now = Instant::now();
        let mut evicted = Vec::new();
        let result = {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(slot) = inner.entries.get(key) {
                if now.duration_since(slot.entry.created_at) < self.ttl {
                    inner.access_seq = inner.access_seq.wrapping_add(1);
                    let seq = inner.access_seq;
                    let slot_mut = inner.entries.get_mut(key).expect("entry present");
                    slot_mut.last_accessed = now;
                    slot_mut.access_seq = seq;
                    CacheLookup::Hit(Arc::clone(&slot_mut.entry))
                } else {
                    if let Some(expired) = inner.entries.remove(key) {
                        inner.total_bytes = inner.total_bytes.saturating_sub(expired.entry.size);
                        evicted.push(expired.entry);
                    }
                    if self.is_negative_cached_locked(&mut inner, key, now) {
                        CacheLookup::Bypass
                    } else {
                        Self::lookup_inflight_or_claim_locked(self, &mut inner, key, claim_on_miss)
                    }
                }
            } else if self.is_negative_cached_locked(&mut inner, key, now) {
                CacheLookup::Bypass
            } else {
                Self::lookup_inflight_or_claim_locked(self, &mut inner, key, claim_on_miss)
            }
        };
        drop(evicted);
        result
    }

    fn lookup_inflight_or_claim_locked(
        self: &Arc<Self>,
        inner: &mut CacheInner,
        key: &TranscodeKey,
        claim_on_miss: bool,
    ) -> CacheLookup {
        if let Some(slot) = inner.inflight.get(key) {
            return CacheLookup::Inflight(slot.rx.clone());
        }
        if !claim_on_miss {
            return CacheLookup::Miss;
        }
        if inner.inflight.len() >= self.max_inflight_fills {
            return CacheLookup::Bypass;
        }
        inner.next_slot_id = inner.next_slot_id.wrapping_add(1);
        let slot_id = inner.next_slot_id;
        let (tx, rx) = watch::channel(InflightState::Pending);
        inner.inflight.insert(
            key.clone(),
            InflightSlot {
                slot_id,
                rx: rx.clone(),
            },
        );
        CacheLookup::Claimed(InflightGuard {
            cache: Arc::clone(self),
            key: key.clone(),
            slot_id,
            tx: Some(tx),
            rx,
        })
    }

    fn release_inflight(&self, key: &TranscodeKey, slot_id: u64) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if inner
            .inflight
            .get(key)
            .is_some_and(|slot| slot.slot_id == slot_id)
        {
            inner.inflight.remove(key);
        }
    }

    fn finish_fill_ready(&self, key: &TranscodeKey, slot_id: u64, entry: Arc<CachedEntry>) {
        let now = Instant::now();
        let mut evicted = Vec::new();
        {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let still_active = if inner
                .inflight
                .get(key)
                .is_some_and(|slot| slot.slot_id == slot_id)
            {
                inner.inflight.remove(key);
                true
            } else {
                false
            };
            if still_active {
                self.insert_locked(&mut inner, key.clone(), entry, now, &mut evicted);
            } else {
                evicted.push(entry);
            }
        }
        drop(evicted);
    }

    fn insert_locked(
        &self,
        inner: &mut CacheInner,
        key: TranscodeKey,
        entry: Arc<CachedEntry>,
        now: Instant,
        evicted: &mut Vec<Arc<CachedEntry>>,
    ) {
        // Evict expired entries first.
        let expired_keys: Vec<TranscodeKey> = inner
            .entries
            .iter()
            .filter(|(_, slot)| now.duration_since(slot.entry.created_at) >= self.ttl)
            .map(|(k, _)| k.clone())
            .collect();
        for k in expired_keys {
            if let Some(old) = inner.entries.remove(&k) {
                inner.total_bytes = inner.total_bytes.saturating_sub(old.entry.size);
                evicted.push(old.entry);
            }
        }

        // Replace existing entry for the same key if present.
        if let Some(old) = inner.entries.remove(&key) {
            inner.total_bytes = inner.total_bytes.saturating_sub(old.entry.size);
            evicted.push(old.entry);
        }

        if self.max_entries == 0 || entry.size > self.effective_max_entry_bytes() {
            evicted.push(entry);
            return;
        }

        // Evict least-recently-used entries until count and byte budgets allow insertion.
        while inner.entries.len() >= self.max_entries
            || inner.total_bytes.saturating_add(entry.size) > self.max_cache_bytes
        {
            let lru_key = inner
                .entries
                .iter()
                .min_by_key(|(_, slot)| (slot.access_seq, slot.last_accessed))
                .map(|(k, _)| k.clone());
            let Some(victim_key) = lru_key else {
                break;
            };
            if let Some(victim) = inner.entries.remove(&victim_key) {
                inner.total_bytes = inner.total_bytes.saturating_sub(victim.entry.size);
                evicted.push(victim.entry);
            }
        }

        inner.negative_cache.remove(&key);
        inner.access_seq = inner.access_seq.wrapping_add(1);
        let seq = inner.access_seq;
        inner.total_bytes = inner.total_bytes.saturating_add(entry.size);
        inner.entries.insert(
            key,
            CacheSlot {
                entry,
                last_accessed: now,
                access_seq: seq,
            },
        );
    }

    /// Spawns a detached background task (bounded by `FILL_TIMEOUT` and `max_entry_bytes`) to
    /// stream `upstream_resp` into a temp file, commit it into the LRU cache, and notify all
    /// single-flight waiters.
    pub(crate) fn spawn_fill(
        self: &Arc<Self>,
        key: TranscodeKey,
        upstream_resp: reqwest::Response,
        content_type: HeaderValue,
        guard: InflightGuard,
    ) -> watch::Receiver<InflightState> {
        let rx = guard.subscribe();
        let cache = Arc::clone(self);
        tokio::spawn(async move {
            let max_bytes = cache.effective_max_entry_bytes();
            let dir = Arc::clone(&cache.dir);
            let fill_result = tokio::time::timeout(
                FILL_TIMEOUT,
                stream_to_temp_file(dir, upstream_resp, content_type, max_bytes),
            )
            .await;

            match fill_result {
                Ok(Ok(entry)) => {
                    guard.complete_ready(Arc::new(entry));
                }
                Ok(Err(FillError::Oversized { limit })) => {
                    cache.record_oversized(&key);
                    tracing::warn!(
                        song_id = %key.song_id,
                        format = %key.format,
                        "Navidrome transcode cache fill exceeded max entry size ({limit} bytes); negative-caching key"
                    );
                    guard.complete_failed();
                }
                Ok(Err(FillError::Other(err))) => {
                    tracing::warn!(
                        song_id = %key.song_id,
                        format = %key.format,
                        "Navidrome transcode cache fill failed: {err}"
                    );
                    guard.complete_failed();
                }
                Err(_) => {
                    tracing::warn!(
                        song_id = %key.song_id,
                        format = %key.format,
                        "Navidrome transcode cache fill timed out after {}s",
                        FILL_TIMEOUT.as_secs()
                    );
                    guard.complete_failed();
                }
            }
        });
        rx
    }

    #[cfg(test)]
    pub(crate) fn dir_path(&self) -> &Path {
        &self.dir.path
    }

    #[cfg(test)]
    pub(crate) fn entry_count(&self) -> usize {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entries
            .len()
    }

    #[cfg(test)]
    pub(crate) fn entry_path(&self, key: &TranscodeKey) -> Option<PathBuf> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entries
            .get(key)
            .map(|slot| slot.entry.path().to_path_buf())
    }

    #[cfg(test)]
    pub(crate) fn negative_cache_len(&self) -> usize {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .negative_cache
            .len()
    }

    #[cfg(test)]
    pub(crate) fn with_auth_cache_ttl(mut self, ttl: Duration) -> Self {
        self.auth_cache_ttl = ttl;
        self
    }

    #[cfg(test)]
    pub(crate) fn auth_cache_len(&self) -> usize {
        self.auth_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .len()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PeekStatus {
    Cached,
    Inflight,
    Miss,
}

enum FillError {
    Oversized { limit: u64 },
    Other(String),
}

async fn ensure_cache_dir(dir: &Path) -> Result<(), String> {
    let mut builder = tokio::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    builder.mode(0o700);
    builder
        .create(dir)
        .await
        .map_err(|e| format!("failed to create transcode cache dir: {e}"))
}

async fn stream_to_temp_file(
    dir: Arc<TempCacheDir>,
    upstream_resp: reqwest::Response,
    content_type: HeaderValue,
    max_entry_bytes: u64,
) -> Result<CachedEntry, FillError> {
    ensure_cache_dir(&dir.path).await.map_err(FillError::Other)?;

    let temp_path = dir.path.join(format!("{}.bin", Uuid::new_v4()));
    let mut partial = PartialFileGuard::new(temp_path.clone());

    let mut open_opts = tokio::fs::OpenOptions::new();
    open_opts.write(true).create_new(true);
    #[cfg(unix)]
    open_opts.mode(0o600);

    let mut file = open_opts
        .open(&temp_path)
        .await
        .map_err(|e| FillError::Other(format!("failed to create temp transcode file: {e}")))?;

    let mut total_size: u64 = 0;
    let mut hasher = Sha256::new();
    let mut body_stream = upstream_resp.bytes_stream();
    while let Some(chunk_res) = body_stream.next().await {
        let chunk = chunk_res
            .map_err(|e| FillError::Other(format!("upstream stream error: {}", e.without_url())))?;
        if chunk.is_empty() {
            continue;
        }
        let next_size = total_size
            .checked_add(chunk.len() as u64)
            .ok_or_else(|| FillError::Other("transcode size overflow".to_string()))?;
        if next_size > max_entry_bytes {
            return Err(FillError::Oversized {
                limit: max_entry_bytes,
            });
        }
        file.write_all(&chunk)
            .await
            .map_err(|e| FillError::Other(format!("failed writing temp transcode file: {e}")))?;
        hasher.update(&chunk);
        total_size = next_size;
    }

    file.flush()
        .await
        .map_err(|e| FillError::Other(format!("failed flushing temp transcode file: {e}")))?;
    drop(file);

    if total_size == 0 {
        return Err(FillError::Other(
            "upstream transcode stream was empty".to_string(),
        ));
    }

    let path = partial.disarm();
    let etag = format_content_etag(hasher.finalize());
    Ok(CachedEntry {
        file: TempEntryFile { path, _dir: dir },
        size: total_size,
        content_type,
        etag,
        created_at: Instant::now(),
    })
}

/// Awaits a single-flight receiver until it transitions out of [`InflightState::Pending`].
pub(crate) async fn wait_inflight(mut rx: watch::Receiver<InflightState>) -> InflightState {
    match rx
        .wait_for(|state| !matches!(state, InflightState::Pending))
        .await
    {
        Ok(state) => state.clone(),
        Err(_) => InflightState::Failed,
    }
}

/// Serves a `GET` or `HEAD` response from a completed [`CachedEntry`], honoring `Range` and
/// `If-Range` according to RFC 9110 and streaming slices in 64 KiB chunks.
///
/// If the cached temp file has disappeared from disk (`ErrorKind::NotFound`), evicts the broken
/// entry from `cache` and returns [`ServeError::EvictedMissing`] so the caller can transparently
/// fall through to upstream Navidrome.
pub(crate) async fn serve_cached_entry(
    cache: &TranscodeCache,
    key: &TranscodeKey,
    entry: Arc<CachedEntry>,
    method: &Method,
    req_headers: &HeaderMap,
    vary_auth: bool,
) -> Result<Response, ServeError> {
    if *method == Method::HEAD {
        if let Err(err) = tokio::fs::metadata(entry.path()).await {
            if err.kind() == std::io::ErrorKind::NotFound {
                tracing::warn!(
                    song_id = %key.song_id,
                    "Cached transcode file disappeared on HEAD; evicting stale entry"
                );
                cache.evict_if_same(key, &entry);
                return Err(ServeError::EvictedMissing);
            }
            tracing::warn!("Failed to stat cached transcode file: {err}");
            return Err(ServeError::IoError);
        }
        return Ok(build_cached_response(
            StatusCode::OK,
            &entry,
            None,
            entry.size,
            vary_auth,
            Body::empty(),
        ));
    }

    let if_range_allows_range = match req_headers.get(IF_RANGE) {
        None => true,
        Some(if_range_val) => if_range_val
            .to_str()
            .ok()
            .zip(entry.etag.to_str().ok())
            .is_some_and(|(ir, etag)| ir.trim() == etag),
    };

    let range_decision = if if_range_allows_range {
        match req_headers.get(RANGE) {
            None => None,
            Some(val) => match val.to_str() {
                Ok(raw) => Some(parse_byte_range(raw, entry.size)),
                Err(_) => Some(ByteRangeResult::Ignore),
            },
        }
    } else {
        None
    };

    let (status, start, len, content_range) = match range_decision {
        Some(ByteRangeResult::Unsatisfiable) => {
            let mut builder = Response::builder()
                .status(StatusCode::RANGE_NOT_SATISFIABLE)
                .header(ACCEPT_RANGES, "bytes")
                .header(CACHE_CONTROL, CACHE_CONTROL_NO_STORE)
                .header(CONTENT_RANGE, format!("bytes */{}", entry.size))
                .header(X_CONTENT_TYPE_OPTIONS, "nosniff")
                .header(CONTENT_SECURITY_POLICY, PROXY_CSP)
                .header(X_ACCEL_BUFFERING, "no");
            if vary_auth {
                builder = builder.header(VARY, VARY_AUTH);
            }
            return Ok(builder
                .body(Body::empty())
                .unwrap_or_else(|_| internal_error_response()));
        }
        Some(ByteRangeResult::Satisfiable { start, end }) => {
            let len = end - start + 1;
            let cr = format!("bytes {start}-{end}/{}", entry.size);
            (StatusCode::PARTIAL_CONTENT, start, len, Some(cr))
        }
        None | Some(ByteRangeResult::Ignore) => (StatusCode::OK, 0, entry.size, None),
    };

    let mut file = match tokio::fs::File::open(entry.path()).await {
        Ok(f) => f,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            tracing::warn!(
                song_id = %key.song_id,
                "Cached transcode file missing on disk; evicting stale entry and falling back upstream"
            );
            cache.evict_if_same(key, &entry);
            return Err(ServeError::EvictedMissing);
        }
        Err(err) => {
            tracing::warn!("Failed to open cached transcode file: {err}");
            return Err(ServeError::IoError);
        }
    };
    if start > 0 {
        if let Err(err) = file.seek(SeekFrom::Start(start)).await {
            tracing::warn!("Failed to seek cached transcode file: {err}");
            return Err(ServeError::IoError);
        }
    }

    let entry_for_headers = Arc::clone(&entry);
    let body_stream = stream::try_unfold((file, len, entry), |(mut file, remaining, entry)| async move {
        if remaining == 0 {
            return Ok(None);
        }
        let to_read = (remaining as usize).min(STREAM_CHUNK_SIZE);
        let mut buf = vec![0u8; to_read];
        let n = file.read(&mut buf).await?;
        if n == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "cached transcode file ended early",
            ));
        }
        buf.truncate(n);
        Ok(Some((Bytes::from(buf), (file, remaining - n as u64, entry))))
    });

    Ok(build_cached_response(
        status,
        &entry_for_headers,
        content_range.as_deref(),
        len,
        vary_auth,
        Body::from_stream(body_stream),
    ))
}

fn build_cached_response(
    status: StatusCode,
    entry: &CachedEntry,
    content_range: Option<&str>,
    content_length: u64,
    vary_auth: bool,
    body: Body,
) -> Response {
    let mut builder = Response::builder()
        .status(status)
        .header(ACCEPT_RANGES, "bytes")
        .header(CACHE_CONTROL, CACHE_CONTROL_PRIVATE)
        .header(CONTENT_LENGTH, content_length.to_string())
        .header(CONTENT_TYPE, entry.content_type.clone())
        .header(ETAG, entry.etag.clone())
        .header(X_CONTENT_TYPE_OPTIONS, "nosniff")
        .header(CONTENT_SECURITY_POLICY, PROXY_CSP)
        .header(X_ACCEL_BUFFERING, "no");
    if let Some(cr) = content_range {
        builder = builder.header(CONTENT_RANGE, cr);
    }
    if vary_auth {
        builder = builder.header(VARY, VARY_AUTH);
    }
    builder
        .body(body)
        .unwrap_or_else(|_| internal_error_response())
}

fn internal_error_response() -> Response {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        [(CACHE_CONTROL, CACHE_CONTROL_NO_STORE)],
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(raw: &[(&str, &str)]) -> Vec<(String, String)> {
        raw.iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect()
    }

    #[test]
    fn extract_transcode_key_maps_omitted_and_empty_format_to_non_colliding_sentinel() {
        let k_missing = extract_transcode_key(
            "stream",
            "http://navi:4533",
            &pairs(&[("id", "s1"), ("u", "alice"), ("c", "WebPlayer")]),
            None,
        )
        .expect("omitted format must be eligible for player-level transcode caching");
        let k_empty = extract_transcode_key(
            "stream",
            "http://navi:4533",
            &pairs(&[
                ("id", "s1"),
                ("format", ""),
                ("u", "alice"),
                ("c", "WebPlayer"),
            ]),
            None,
        )
        .expect("empty format must normalize to default sentinel");
        let k_spaces = extract_transcode_key(
            "stream",
            "http://navi:4533",
            &pairs(&[
                ("id", "s1"),
                ("format", "   "),
                ("u", "alice"),
                ("c", "WebPlayer"),
            ]),
            None,
        )
        .expect("whitespace-only format must normalize to default sentinel");
        assert_eq!(k_missing, k_empty);
        assert_eq!(k_missing, k_spaces);
        assert_eq!(k_missing.format, DEFAULT_FORMAT_KEY);

        // Explicit `format=default` must not collide with omitted `format`.
        let k_explicit_default = extract_transcode_key(
            "stream",
            "http://navi:4533",
            &pairs(&[
                ("id", "s1"),
                ("format", "default"),
                ("u", "alice"),
                ("c", "WebPlayer"),
            ]),
            None,
        )
        .unwrap();
        assert_eq!(k_explicit_default.format, "default");
        assert_ne!(k_missing, k_explicit_default);

        // Explicit sentinel value is rejected as non-alphanumeric, and `raw` still bypasses.
        assert!(extract_transcode_key(
            "stream",
            "http://navi:4533",
            &pairs(&[("id", "s1"), ("format", DEFAULT_FORMAT_KEY), ("u", "alice")]),
            None,
        )
        .is_none());
        assert!(extract_transcode_key(
            "stream",
            "http://navi:4533",
            &pairs(&[("id", "s1"), ("format", "raw"), ("u", "alice")]),
            None,
        )
        .is_none());
        assert!(extract_transcode_key(
            "stream",
            "http://navi:4533",
            &pairs(&[
                ("id", "s1"),
                ("format", ""),
                ("format", ""),
                ("u", "alice"),
            ]),
            None,
        )
        .is_none());

        // Distinct client names produce distinct player-level transcode keys.
        let k_other_client = extract_transcode_key(
            "stream",
            "http://navi:4533",
            &pairs(&[("id", "s1"), ("u", "alice"), ("c", "MobilePlayer")]),
            None,
        )
        .unwrap();
        assert_ne!(k_missing, k_other_client);
    }

    #[test]
    fn is_non_seekable_response_keeps_seekable_raw_passthrough_and_catches_player_transcodes() {
        let mut seekable = HeaderMap::new();
        seekable.insert(ACCEPT_RANGES, HeaderValue::from_static("bytes"));
        seekable.insert(CONTENT_LENGTH, HeaderValue::from_static("123456"));

        let empty_req = HeaderMap::new();
        let mut range_req = HeaderMap::new();
        range_req.insert(RANGE, HeaderValue::from_static("bytes=0-1"));

        assert!(!is_non_seekable_response(&seekable, &empty_req));
        assert!(!is_non_seekable_response(&seekable, &range_req));

        let mut non_seekable = HeaderMap::new();
        non_seekable.insert(ACCEPT_RANGES, HeaderValue::from_static("none"));
        assert!(is_non_seekable_response(&non_seekable, &empty_req));
        assert!(is_non_seekable_response(&non_seekable, &range_req));
    }
}
