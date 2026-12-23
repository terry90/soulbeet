//! Authenticated Web cover-art proxy (`GET /api/cover-art/{id}?size={size}`).
//!
//! Proxies Navidrome Subsonic `getCoverArt` requests using the signed-in user's
//! server-side Navidrome credentials, verifies the response is a real image (not a
//! Subsonic JSON/XML error envelope), and rejects Navidrome's built-in blue vinyl
//! and gray star placeholders (both raw and resized) with `404 Not Found` so the
//! frontend renders Soulbeet's own Midnight Studio fallback artwork.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::{
    extract::{Path, Query},
    http::{
        header::{CACHE_CONTROL, CONTENT_TYPE, ETAG, IF_NONE_MATCH, VARY},
        HeaderMap, HeaderName, HeaderValue, StatusCode,
    },
    response::{IntoResponse, Response},
    routing::get,
    Router,
};
use serde::Deserialize;

use crate::server_fns::AuthSession;

const ROUTE_PATH: &str = "/api/cover-art/{id}";
/// The covers of the caller's open Library Care review, as they are on disk.
const REVIEWED_ROUTE_PATH: &str = "/api/library-care/replace/file/{review_id}/{file_id}";
const MAX_COVER_ART_ID_LEN: usize = 256;
const MAX_COVER_ART_BYTES: usize = 10 * 1024 * 1024;
const MAX_DECODE_DIMENSION: u32 = 2048;
const MIN_DECODE_DIMENSION: u32 = 32;
const MAX_DECODE_ALLOC_BYTES: u64 = 32 * 1024 * 1024;
const X_CONTENT_TYPE_OPTIONS: HeaderName = HeaderName::from_static("x-content-type-options");
const VARY_AUTH: HeaderValue = HeaderValue::from_static("Cookie, Authorization");

const NAVIDROME_ALBUM_PLACEHOLDER_LEN: u64 = 69_228;
const NAVIDROME_ALBUM_PLACEHOLDER_FNV1A: u64 = 0xbed0_ba17_fa90_9643;
const NAVIDROME_ARTIST_PLACEHOLDER_LEN: u64 = 546;
const NAVIDROME_ARTIST_PLACEHOLDER_FNV1A: u64 = 0xa027_5d7a_1708_302f;

const PLACEHOLDER_CACHE_MAX: usize = 512;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct PlaceholderCacheKey {
    id: String,
    size: Option<u32>,
    etag_or_len: String,
}

struct PlaceholderVerdictCache {
    seq: u64,
    entries: HashMap<PlaceholderCacheKey, (u64, bool)>,
}

impl PlaceholderVerdictCache {
    fn new() -> Self {
        Self {
            seq: 0,
            entries: HashMap::new(),
        }
    }

    fn get(&self, key: &PlaceholderCacheKey) -> Option<bool> {
        self.entries.get(key).map(|(_, verdict)| *verdict)
    }

    fn insert(&mut self, key: PlaceholderCacheKey, is_placeholder: bool) {
        self.seq = self.seq.wrapping_add(1);
        if !self.entries.contains_key(&key) && self.entries.len() >= PLACEHOLDER_CACHE_MAX {
            if let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, (seq, _))| *seq)
                .map(|(k, _)| k.clone())
            {
                self.entries.remove(&oldest);
            }
        }
        self.entries.insert(key, (self.seq, is_placeholder));
    }
}

static PLACEHOLDER_CACHE: LazyLock<Mutex<PlaceholderVerdictCache>> =
    LazyLock::new(|| Mutex::new(PlaceholderVerdictCache::new()));

static COVER_ART_CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .connect_timeout(Duration::from_secs(5))
        .build()
        .expect("cover art proxy HTTP client")
});

#[derive(Debug, Deserialize)]
pub struct CoverArtQuery {
    pub size: Option<u32>,
}

/// Builds the cover-art proxy router to merge into the Axum app router.
pub fn router() -> Router {
    Router::new()
        .route(ROUTE_PATH, get(get_cover_art))
        .route(REVIEWED_ROUTE_PATH, get(get_reviewed_cover))
}

async fn get_reviewed_cover(auth: AuthSession, Path(ids): Path<(String, String)>) -> Response {
    reviewed_cover(auth.0.id(), ids).await
}

pub(crate) async fn reviewed_cover(
    user: crate::auth::UserId,
    (review, file): (String, String),
) -> Response {
    let picture =
        crate::core::tracks::replacement::reviewed_picture(user, review, file, Instant::now());
    let Some((kind, bytes)) = picture.await else {
        return unconfigured_not_found();
    };
    let headers = [
        (CONTENT_TYPE, HeaderValue::from_static(kind)),
        (CACHE_CONTROL, HeaderValue::from_static("no-store")),
        (VARY, VARY_AUTH),
        (X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff")),
    ];
    (headers, bytes).into_response()
}

/// Validates a cover-art identifier against empty values, excessive length,
/// path traversal sequences, slashes, and control characters.
pub fn validate_cover_art_id(raw: &str) -> Option<&str> {
    if raw.bytes().any(|b| b < 0x20 || b == 0x7f)
        || raw.contains('/')
        || raw.contains('\\')
        || raw.contains("..")
    {
        return None;
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_COVER_ART_ID_LEN {
        return None;
    }
    Some(trimmed)
}

fn sanitize_image_content_type(raw: &str) -> Option<&'static str> {
    let media_type = raw.split(';').next()?.trim().to_ascii_lowercase();
    match media_type.as_str() {
        "image/jpeg" | "image/jpg" => Some("image/jpeg"),
        "image/png" => Some("image/png"),
        "image/webp" => Some("image/webp"),
        "image/gif" => Some("image/gif"),
        "image/avif" => Some("image/avif"),
        _ => None,
    }
}

fn placeholder_not_found() -> Response {
    (
        StatusCode::NOT_FOUND,
        [
            (CACHE_CONTROL, HeaderValue::from_static("private, max-age=300")),
            (VARY, VARY_AUTH),
        ],
    )
        .into_response()
}

fn unconfigured_not_found() -> Response {
    (
        StatusCode::NOT_FOUND,
        [
            (CACHE_CONTROL, HeaderValue::from_static("no-store")),
            (VARY, VARY_AUTH),
        ],
    )
        .into_response()
}

fn bad_gateway_no_store() -> Response {
    (
        StatusCode::BAD_GATEWAY,
        [
            (CACHE_CONTROL, HeaderValue::from_static("no-store")),
            (VARY, VARY_AUTH),
        ],
    )
        .into_response()
}

fn not_modified_response(cache_control: &'static str, etag: Option<&HeaderValue>) -> Response {
    let mut builder = Response::builder()
        .status(StatusCode::NOT_MODIFIED)
        .header(CACHE_CONTROL, HeaderValue::from_static(cache_control))
        .header(VARY, VARY_AUTH);
    if let Some(etag) = etag {
        builder = builder.header(ETAG, etag.clone());
    }
    builder
        .body(axum::body::Body::empty())
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

fn cache_control_for_id(id: &str) -> &'static str {
    if id.starts_with("pl-") || id.starts_with("ar-") {
        "private, max-age=3600"
    } else {
        "private, max-age=86400"
    }
}

fn build_cover_art_request(
    client: &reqwest::Client,
    navidrome: &soulbeet::NavidromeClient,
    id: &str,
    size: Option<u32>,
) -> Option<reqwest::RequestBuilder> {
    let url = navidrome.cover_art_url(id, size).ok()?;
    let mut req = client.get(url);
    if let Some((header, username)) = navidrome.proxy_auth_header() {
        req = req.header(header, username);
    }
    Some(req)
}

async fn get_cover_art(
    auth: AuthSession,
    Path(id): Path<String>,
    Query(query): Query<CoverArtQuery>,
    req_headers: HeaderMap,
) -> Response {
    let Some(valid_id) = validate_cover_art_id(&id) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let size = query.size.map(|s| s.clamp(64, 1024));

    let navidrome = match crate::services::navidrome_client_for_user(&auth.0.user_id).await {
        Ok(client) => client,
        Err(_) => return unconfigured_not_found(),
    };

    proxy_cover_art_with(&COVER_ART_CLIENT, &navidrome, valid_id, size, &req_headers).await
}

async fn proxy_cover_art_with(
    client: &reqwest::Client,
    navidrome: &soulbeet::NavidromeClient,
    valid_id: &str,
    size: Option<u32>,
    req_headers: &HeaderMap,
) -> Response {
    let Some(mut req) = build_cover_art_request(client, navidrome, valid_id, size) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    if let Some(inm) = req_headers.get(IF_NONE_MATCH) {
        req = req.header(IF_NONE_MATCH, inm.clone());
    }

    let mut resp = match req.send().await {
        Ok(resp) => resp,
        Err(err) => {
            // The request URL carries the Subsonic token and salt.
            tracing::warn!(
                "Cover art upstream fetch failed for {valid_id}: {}",
                err.without_url()
            );
            return bad_gateway_no_store();
        }
    };

    let status = resp.status();
    let cache_control = cache_control_for_id(valid_id);
    let upstream_etag = resp.headers().get(ETAG).cloned();

    if status == reqwest::StatusCode::NOT_MODIFIED {
        return not_modified_response(cache_control, upstream_etag.as_ref());
    }

    if !status.is_success() {
        if status.is_server_error() || status == reqwest::StatusCode::TOO_MANY_REQUESTS {
            tracing::warn!("Cover art upstream returned transient status {status} for {valid_id}");
            return bad_gateway_no_store();
        }
        return placeholder_not_found();
    }

    let Some(content_type) = resp
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(sanitize_image_content_type)
    else {
        return placeholder_not_found();
    };

    if let Some(len) = resp.content_length() {
        if len == 0 || len > MAX_COVER_ART_BYTES as u64 {
            return placeholder_not_found();
        }
    }

    let mut bytes = Vec::with_capacity(
        resp.content_length()
            .map(|n| (n as usize).min(256 * 1024))
            .unwrap_or(16 * 1024),
    );
    loop {
        match resp.chunk().await {
            Ok(Some(chunk)) => {
                if bytes.len().saturating_add(chunk.len()) > MAX_COVER_ART_BYTES {
                    return placeholder_not_found();
                }
                bytes.extend_from_slice(&chunk);
            }
            Ok(None) => break,
            Err(err) => {
                tracing::warn!("Cover art upstream stream read failed for {valid_id}: {err}");
                return bad_gateway_no_store();
            }
        }
    }

    if bytes.is_empty() {
        return placeholder_not_found();
    }

    // Fast-path byte match before offloading image decoding to a blocking thread.
    if is_exact_navidrome_placeholder_bytes(&bytes) {
        return placeholder_not_found();
    }

    let etag_or_len = upstream_etag
        .as_ref()
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|e| format!("etag:{e}"))
        .unwrap_or_else(|| format!("len:{}:fnv:{:016x}", bytes.len(), fnv1a_64(&bytes)));
    let cache_key = PlaceholderCacheKey {
        id: valid_id.to_string(),
        size,
        etag_or_len,
    };

    let cached_verdict = PLACEHOLDER_CACHE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&cache_key);

    let (bytes, is_placeholder) = match cached_verdict {
        Some(verdict) => (bytes, verdict),
        None => {
            let check_bytes = bytes;
            let (bytes, verdict) = match tokio::task::spawn_blocking(move || {
                let placeholder = is_decoded_placeholder(&check_bytes);
                (check_bytes, placeholder)
            })
            .await
            {
                Ok(res) => res,
                Err(err) => {
                    tracing::warn!(
                        "Cover art placeholder check task failed for {valid_id}: {err}"
                    );
                    return bad_gateway_no_store();
                }
            };
            PLACEHOLDER_CACHE
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(cache_key, verdict);
            (bytes, verdict)
        }
    };

    if is_placeholder {
        return placeholder_not_found();
    }

    let mut builder = Response::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, HeaderValue::from_static(content_type))
        .header(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"))
        .header(CACHE_CONTROL, HeaderValue::from_static(cache_control))
        .header(VARY, VARY_AUTH);
    if let Some(etag) = upstream_etag {
        builder = builder.header(ETAG, etag);
    }
    builder
        .body(axum::body::Body::from(bytes))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

fn is_exact_navidrome_placeholder_bytes(bytes: &[u8]) -> bool {
    let len = bytes.len() as u64;
    if len != NAVIDROME_ALBUM_PLACEHOLDER_LEN && len != NAVIDROME_ARTIST_PLACEHOLDER_LEN {
        return false;
    }
    let hash = fnv1a_64(bytes);
    (len == NAVIDROME_ALBUM_PLACEHOLDER_LEN && hash == NAVIDROME_ALBUM_PLACEHOLDER_FNV1A)
        || (len == NAVIDROME_ARTIST_PLACEHOLDER_LEN && hash == NAVIDROME_ARTIST_PLACEHOLDER_FNV1A)
}

/// Detects Navidrome's built-in `album-placeholder.webp` (blue vinyl logo) and
/// `artist-placeholder.webp` / Last.fm gray star placeholders, both in their raw
/// form and after server-side resizing/transcoding to JPEG, PNG, or WebP.
pub fn is_navidrome_placeholder_bytes(bytes: &[u8]) -> bool {
    if is_exact_navidrome_placeholder_bytes(bytes) {
        return true;
    }
    is_decoded_placeholder(bytes)
}

fn is_decoded_placeholder(bytes: &[u8]) -> bool {
    let Ok(reader) = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format()
    else {
        return false;
    };
    let Ok((w, h)) = reader.into_dimensions() else {
        return false;
    };
    if w < MIN_DECODE_DIMENSION
        || h < MIN_DECODE_DIMENSION
        || w > MAX_DECODE_DIMENSION
        || h > MAX_DECODE_DIMENSION
    {
        return false;
    }
    let min_dim = u64::from(w.min(h));
    let max_dim = u64::from(w.max(h));
    if max_dim * 100 > min_dim * 105 {
        return false;
    }

    let Ok(mut reader) =
        image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format()
    else {
        return false;
    };
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_DECODE_DIMENSION);
    limits.max_image_height = Some(MAX_DECODE_DIMENSION);
    limits.max_alloc = Some(MAX_DECODE_ALLOC_BYTES);
    reader.limits(limits);

    let Ok(img) = reader.decode() else {
        return false;
    };
    let rgba = img.to_rgba8();
    is_blue_vinyl_placeholder(&rgba) || is_gray_star_placeholder(&rgba)
}

fn sample_frac(rgba: &image::RgbaImage, fx: f32, fy: f32) -> [u8; 4] {
    let w = rgba.width();
    let h = rgba.height();
    let x = ((w as f32 * fx) as u32).min(w.saturating_sub(1));
    let y = ((h as f32 * fy) as u32).min(h.saturating_sub(1));
    rgba.get_pixel(x, y).0
}

fn is_nearly_square(w: u32, h: u32) -> bool {
    if w < 16 || h < 16 {
        return false;
    }
    let max_dim = w.max(h);
    w.abs_diff(h) <= (max_dim / 20).max(1)
}

fn channel_spread(p: [u8; 4]) -> u8 {
    let max_c = p[0].max(p[1]).max(p[2]);
    let min_c = p[0].min(p[1]).min(p[2]);
    max_c - min_c
}

fn is_navidrome_blue(p: [u8; 4]) -> bool {
    let [r, g, b, a] = p;
    a >= 200
        && b >= 150
        && r <= 85
        && b >= g.saturating_add(50)
        && b >= r.saturating_add(100)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum VinylCornerBg {
    Transparent,
    Black,
    White,
}

fn classify_vinyl_corner(p: [u8; 4]) -> Option<VinylCornerBg> {
    let [r, g, b, a] = p;
    if a < 32 {
        Some(VinylCornerBg::Transparent)
    } else if r <= 25 && g <= 25 && b <= 25 {
        Some(VinylCornerBg::Black)
    } else if r >= 230 && g >= 230 && b >= 230 {
        Some(VinylCornerBg::White)
    } else {
        None
    }
}

fn matches_vinyl_bg(p: [u8; 4], bg: VinylCornerBg) -> bool {
    let [r, g, b, a] = p;
    match bg {
        VinylCornerBg::Transparent => a < 64,
        VinylCornerBg::Black => a >= 200 && r <= 30 && g <= 30 && b <= 30,
        VinylCornerBg::White => a >= 200 && r >= 225 && g >= 225 && b >= 225,
    }
}

/// Detects Navidrome's blue vinyl logo (`album-placeholder.webp`) raw or resized
/// (JPEG on black/white background, PNG, or WebP with alpha).
fn is_blue_vinyl_placeholder(rgba: &image::RgbaImage) -> bool {
    let (w, h) = rgba.dimensions();
    if !is_nearly_square(w, h) {
        return false;
    }

    let corners = [
        sample_frac(rgba, 0.02, 0.02),
        sample_frac(rgba, 0.98, 0.02),
        sample_frac(rgba, 0.02, 0.98),
        sample_frac(rgba, 0.98, 0.98),
    ];
    let Some(bg) = classify_vinyl_corner(corners[0]) else {
        return false;
    };
    if !corners.iter().all(|&c| classify_vinyl_corner(c) == Some(bg)) {
        return false;
    }

    // Center spindle area is dark charcoal neutral.
    let center = sample_frac(rgba, 0.50, 0.50);
    if center[3] < 200
        || center[0] > 75
        || center[1] > 75
        || center[2] > 75
        || channel_spread(center) > 30
    {
        return false;
    }

    // Symmetric blue vinyl ring points around the center.
    let ring_points = [
        sample_frac(rgba, 0.25, 0.50),
        sample_frac(rgba, 0.75, 0.50),
        sample_frac(rgba, 0.50, 0.25),
        sample_frac(rgba, 0.50, 0.75),
        sample_frac(rgba, 0.25, 0.25),
        sample_frac(rgba, 0.75, 0.25),
        sample_frac(rgba, 0.25, 0.75),
        sample_frac(rgba, 0.75, 0.75),
    ];
    let blue_ring_hits = ring_points.iter().filter(|&&p| is_navidrome_blue(p)).count();
    if blue_ring_hits < 7 {
        return false;
    }

    // Sample a 32x32 grid to verify overall color distribution and reject normal blue covers.
    const GRID: u32 = 32;
    let total = (GRID * GRID) as usize;
    let mut blue_count = 0usize;
    let mut bg_count = 0usize;
    let mut other_chromatic_count = 0usize;

    for gy in 0..GRID {
        let y = ((gy as f32 + 0.5) / GRID as f32 * h as f32) as u32;
        let y = y.min(h - 1);
        for gx in 0..GRID {
            let x = ((gx as f32 + 0.5) / GRID as f32 * w as f32) as u32;
            let x = x.min(w - 1);
            let p = rgba.get_pixel(x, y).0;
            if matches_vinyl_bg(p, bg) {
                bg_count += 1;
            } else if is_navidrome_blue(p) {
                blue_count += 1;
            } else if p[3] >= 128 && channel_spread(p) > 40 {
                // Allow anti-aliased blue edge pixels (blue still dominant).
                let is_blue_edge = p[2] > p[0].saturating_add(30) && p[2] > p[1].saturating_add(15);
                if !is_blue_edge {
                    other_chromatic_count += 1;
                }
            }
        }
    }

    let blue_pct = blue_count * 100 / total;
    let bg_pct = bg_count * 100 / total;
    let other_pct = other_chromatic_count * 100 / total;

    (32..=68).contains(&blue_pct) && (22..=58).contains(&bg_pct) && other_pct <= 3
}

/// Detects Navidrome's `artist-placeholder.webp` and Last.fm's gray star placeholder
/// (uniform light-gray canvas with a centered white star, zero dark photographic contrast).
fn is_gray_star_placeholder(rgba: &image::RgbaImage) -> bool {
    let (w, h) = rgba.dimensions();
    if !is_nearly_square(w, h) {
        return false;
    }

    let corners = [
        sample_frac(rgba, 0.02, 0.02),
        sample_frac(rgba, 0.98, 0.02),
        sample_frac(rgba, 0.02, 0.98),
        sample_frac(rgba, 0.98, 0.98),
    ];
    let mut bg_sum = 0u32;
    for &c in &corners {
        if c[3] < 200 || channel_spread(c) > 14 {
            return false;
        }
        let lum = (u32::from(c[0]) + u32::from(c[1]) + u32::from(c[2])) / 3;
        if !(150..=245).contains(&lum) {
            return false;
        }
        bg_sum += lum;
    }
    let bg = (bg_sum / 4) as u8;
    for &c in &corners {
        let lum = ((u32::from(c[0]) + u32::from(c[1]) + u32::from(c[2])) / 3) as u8;
        if lum.abs_diff(bg) > 14 {
            return false;
        }
    }

    // Center and upper star tip must be bright near-white above the gray background.
    let center = sample_frac(rgba, 0.50, 0.50);
    let upper_tip = sample_frac(rgba, 0.50, 0.25);
    for p in [center, upper_tip] {
        let lum = ((u32::from(p[0]) + u32::from(p[1]) + u32::from(p[2])) / 3) as u8;
        if p[3] < 200 || channel_spread(p) > 14 || lum < 235 || lum < bg.saturating_add(10) {
            return false;
        }
    }

    // Outer diagonal quadrants sit on the flat gray canvas outside the star.
    let outer_diags = [
        sample_frac(rgba, 0.20, 0.20),
        sample_frac(rgba, 0.80, 0.20),
        sample_frac(rgba, 0.20, 0.80),
        sample_frac(rgba, 0.80, 0.80),
    ];
    for p in outer_diags {
        let lum = ((u32::from(p[0]) + u32::from(p[1]) + u32::from(p[2])) / 3) as u8;
        if p[3] < 200 || channel_spread(p) > 16 || lum.abs_diff(bg) > 16 {
            return false;
        }
    }

    const GRID: u32 = 32;
    let total = (GRID * GRID) as usize;
    let mut achromatic = 0usize;
    let mut bg_pixels = 0usize;
    let mut star_pixels = 0usize;
    let mut darker_than_bg = 0usize;

    for gy in 0..GRID {
        let y = ((gy as f32 + 0.5) / GRID as f32 * h as f32) as u32;
        let y = y.min(h - 1);
        for gx in 0..GRID {
            let x = ((gx as f32 + 0.5) / GRID as f32 * w as f32) as u32;
            let x = x.min(w - 1);
            let p = rgba.get_pixel(x, y).0;
            if p[3] < 200 {
                return false;
            }
            if channel_spread(p) <= 16 {
                achromatic += 1;
            }
            let lum = ((u32::from(p[0]) + u32::from(p[1]) + u32::from(p[2])) / 3) as u8;
            if lum.abs_diff(bg) <= 18 {
                bg_pixels += 1;
            } else if lum >= 235 && lum >= bg.saturating_add(10) {
                star_pixels += 1;
            } else if lum < bg.saturating_sub(25) {
                darker_than_bg += 1;
            }
        }
    }

    let achromatic_pct = achromatic * 100 / total;
    let bg_pct = bg_pixels * 100 / total;
    let star_pct = star_pixels * 100 / total;
    let dark_pct = darker_than_bg * 100 / total;

    achromatic_pct >= 97 && bg_pct >= 45 && (10..=50).contains(&star_pct) && dark_pct == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, Rgba, RgbaImage};
    use std::io::Cursor;

    fn encode_image(img: &RgbaImage, fmt: ImageFormat) -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        let dyn_img = if fmt == ImageFormat::Jpeg {
            image::DynamicImage::ImageRgba8(img.clone()).into_rgb8().into()
        } else {
            image::DynamicImage::ImageRgba8(img.clone())
        };
        dyn_img.write_to(&mut buf, fmt).unwrap();
        buf.into_inner()
    }

    /// Synthesizes a 256x256 image matching Navidrome's blue vinyl logo proportions.
    fn synthetic_blue_vinyl(bg: Rgba<u8>) -> RgbaImage {
        let size = 256u32;
        let center = (size as f32) / 2.0;
        let outer_r = (size as f32) * 0.42;
        let inner_r = (size as f32) * 0.14;
        RgbaImage::from_fn(size, size, |x, y| {
            let dx = x as f32 - center;
            let dy = y as f32 - center;
            let dist = (dx * dx + dy * dy).sqrt();
            if dist <= inner_r {
                Rgba([32, 31, 27, 255])
            } else if dist <= outer_r {
                Rgba([2, 95, 215, 255])
            } else {
                bg
            }
        })
    }

    /// Synthesizes a 256x256 image matching Navidrome/Last.fm's gray star placeholder.
    fn synthetic_gray_star(bg_gray: u8) -> RgbaImage {
        let size = 256u32;
        let cx = (size as f32) / 2.0;
        let cy = (size as f32) / 2.0;
        let outer_r = (size as f32) * 0.34;
        let inner_r = (size as f32) * 0.14;
        // Build 5-pointed star polygon vertices (pointing straight up at -90 deg).
        let mut verts = [(0.0f32, 0.0f32); 10];
        for (i, slot) in verts.iter_mut().enumerate() {
            let angle = -std::f32::consts::FRAC_PI_2 + (i as f32) * std::f32::consts::PI / 5.0;
            let r = if i % 2 == 0 { outer_r } else { inner_r };
            *slot = (cx + r * angle.cos(), cy + r * angle.sin());
        }
        RgbaImage::from_fn(size, size, |x, y| {
            let px = x as f32;
            let py = y as f32;
            let mut inside = false;
            let mut j = verts.len() - 1;
            for i in 0..verts.len() {
                let (xi, yi) = verts[i];
                let (xj, yj) = verts[j];
                let intersect = ((yi > py) != (yj > py))
                    && (px < (xj - xi) * (py - yi) / (yj - yi) + xi);
                if intersect {
                    inside = !inside;
                }
                j = i;
            }
            if inside {
                Rgba([255, 255, 255, 255])
            } else {
                Rgba([bg_gray, bg_gray, bg_gray, 255])
            }
        })
    }

    #[test]
    fn detects_resized_blue_vinyl_placeholder_in_jpeg_and_png() {
        let on_black = synthetic_blue_vinyl(Rgba([0, 0, 0, 255]));
        let jpeg_black = encode_image(&on_black, ImageFormat::Jpeg);
        assert!(is_navidrome_placeholder_bytes(&jpeg_black));

        let on_white = synthetic_blue_vinyl(Rgba([255, 255, 255, 255]));
        let jpeg_white = encode_image(&on_white, ImageFormat::Jpeg);
        assert!(is_navidrome_placeholder_bytes(&jpeg_white));

        let transparent = synthetic_blue_vinyl(Rgba([0, 0, 0, 0]));
        let png_alpha = encode_image(&transparent, ImageFormat::Png);
        assert!(is_navidrome_placeholder_bytes(&png_alpha));
    }

    #[test]
    fn detects_gray_star_placeholder_in_jpeg_and_png() {
        for bg in [235u8, 214u8, 200u8] {
            let star = synthetic_gray_star(bg);
            let jpeg = encode_image(&star, ImageFormat::Jpeg);
            let png = encode_image(&star, ImageFormat::Png);
            assert!(
                is_navidrome_placeholder_bytes(&jpeg),
                "expected JPEG gray star (bg={bg}) to be detected"
            );
            assert!(
                is_navidrome_placeholder_bytes(&png),
                "expected PNG gray star (bg={bg}) to be detected"
            );
        }
    }

    #[test]
    fn allows_normal_colorful_and_monochrome_cover_art() {
        // Colorful warm gradient cover art.
        let colorful = RgbaImage::from_fn(256, 256, |x, y| {
            Rgba([
                ((x * 255) / 256) as u8,
                ((y * 180) / 256) as u8,
                140,
                255,
            ])
        });
        assert!(!is_navidrome_placeholder_bytes(&encode_image(
            &colorful,
            ImageFormat::Jpeg
        )));

        // Full-bleed blue album cover (blue corners, subject in center).
        let blue_album = RgbaImage::from_fn(256, 256, |x, y| {
            if (96..160).contains(&x) && (80..220).contains(&y) {
                Rgba([220, 175, 145, 255])
            } else {
                Rgba([10, 110, 210, 255])
            }
        });
        assert!(!is_navidrome_placeholder_bytes(&encode_image(
            &blue_album,
            ImageFormat::Jpeg
        )));

        // High-contrast monochrome portrait (light background, dark subject).
        let bw_portrait = RgbaImage::from_fn(256, 256, |x, y| {
            let dx = x as f32 - 128.0;
            let dy = y as f32 - 128.0;
            let dist = (dx * dx + dy * dy).sqrt();
            if dist < 70.0 {
                Rgba([35, 35, 35, 255])
            } else {
                Rgba([230, 230, 230, 255])
            }
        });
        assert!(!is_navidrome_placeholder_bytes(&encode_image(
            &bw_portrait,
            ImageFormat::Jpeg
        )));
    }

    #[test]
    fn validates_cover_art_ids_and_rejects_traversal_and_control_chars() {
        assert_eq!(validate_cover_art_id("al-12345"), Some("al-12345"));
        assert_eq!(validate_cover_art_id("pl-abc_123"), Some("pl-abc_123"));
        assert_eq!(validate_cover_art_id("  mf-99  "), Some("mf-99"));

        assert_eq!(validate_cover_art_id(""), None);
        assert_eq!(validate_cover_art_id("   "), None);
        assert_eq!(validate_cover_art_id("../etc/passwd"), None);
        assert_eq!(validate_cover_art_id("al..123"), None);
        assert_eq!(validate_cover_art_id("al/123"), None);
        assert_eq!(validate_cover_art_id("al\\123"), None);
        assert_eq!(validate_cover_art_id("al-1\0"), None);
        assert_eq!(validate_cover_art_id("al-1\n"), None);
        assert_eq!(validate_cover_art_id(&"a".repeat(257)), None);
        assert_eq!(
            validate_cover_art_id(&"a".repeat(256)).map(str::len),
            Some(256)
        );
    }

    #[test]
    fn cache_control_differentiates_mutable_and_immutable_ids() {
        assert_eq!(cache_control_for_id("pl-123"), "private, max-age=3600");
        assert_eq!(cache_control_for_id("ar-456"), "private, max-age=3600");
        assert_eq!(cache_control_for_id("al-789"), "private, max-age=86400");
        assert_eq!(cache_control_for_id("mf-001"), "private, max-age=86400");
    }

    #[test]
    fn sanitizes_image_content_types_and_rejects_non_images() {
        assert_eq!(
            sanitize_image_content_type("image/jpeg; charset=binary"),
            Some("image/jpeg")
        );
        assert_eq!(sanitize_image_content_type("image/jpg"), Some("image/jpeg"));
        assert_eq!(sanitize_image_content_type("image/png"), Some("image/png"));
        assert_eq!(sanitize_image_content_type("image/webp"), Some("image/webp"));
        assert_eq!(sanitize_image_content_type("image/gif"), Some("image/gif"));
        assert_eq!(sanitize_image_content_type("image/avif"), Some("image/avif"));
        assert_eq!(sanitize_image_content_type("image/svg+xml"), None);
        assert_eq!(sanitize_image_content_type("image/bmp"), None);
        assert_eq!(sanitize_image_content_type("application/json"), None);
        assert_eq!(sanitize_image_content_type("text/xml; charset=utf-8"), None);
    }

    #[test]
    fn skips_decode_for_tiny_non_square_or_oversized_images() {
        let tiny = RgbaImage::from_pixel(16, 16, Rgba([235, 235, 235, 255]));
        assert!(!is_navidrome_placeholder_bytes(&encode_image(
            &tiny,
            ImageFormat::Png
        )));

        let wide = RgbaImage::from_pixel(256, 128, Rgba([235, 235, 235, 255]));
        assert!(!is_navidrome_placeholder_bytes(&encode_image(
            &wide,
            ImageFormat::Png
        )));

        let oversized = RgbaImage::from_pixel(2049, 2049, Rgba([235, 235, 235, 255]));
        assert!(!is_navidrome_placeholder_bytes(&encode_image(
            &oversized,
            ImageFormat::Png
        )));
    }

    #[test]
    fn response_helpers_set_expected_status_cache_and_vary_headers() {
        let not_found = placeholder_not_found();
        assert_eq!(not_found.status(), StatusCode::NOT_FOUND);
        assert_eq!(
            not_found.headers().get(CACHE_CONTROL).and_then(|v| v.to_str().ok()),
            Some("private, max-age=300")
        );
        assert_eq!(
            not_found.headers().get(VARY).and_then(|v| v.to_str().ok()),
            Some("Cookie, Authorization")
        );

        let bad_gw = bad_gateway_no_store();
        assert_eq!(bad_gw.status(), StatusCode::BAD_GATEWAY);
        assert_eq!(
            bad_gw.headers().get(CACHE_CONTROL).and_then(|v| v.to_str().ok()),
            Some("no-store")
        );
        assert_eq!(
            bad_gw.headers().get(VARY).and_then(|v| v.to_str().ok()),
            Some("Cookie, Authorization")
        );
    }

    #[test]
    fn build_cover_art_request_attaches_proxy_auth_header_for_proxy_clients() {
        let proxy_client =
            soulbeet::NavidromeClient::with_proxy_user("http://127.0.0.1:4533", "Remote-User", "alice")
                .unwrap();
        let req = build_cover_art_request(&COVER_ART_CLIENT, &proxy_client, "al-123", Some(300))
            .unwrap()
            .build()
            .unwrap();

        assert_eq!(
            req.headers()
                .get("Remote-User")
                .and_then(|v| v.to_str().ok()),
            Some("alice")
        );
        let query = req.url().query().unwrap_or("");
        assert!(query.contains("id=al-123"), "{query}");
        assert!(query.contains("size=300"), "{query}");
        assert!(query.contains("u=alice"), "{query}");
        assert!(!query.contains("&t=") && !query.starts_with("t="), "{query}");
        assert!(!query.contains("&s=") && !query.starts_with("s="), "{query}");

        let pw_client = soulbeet::NavidromeClientBuilder::new()
            .base_url("http://127.0.0.1:4533")
            .username("alice")
            .password("secret")
            .build()
            .unwrap();
        let pw_req = build_cover_art_request(&COVER_ART_CLIENT, &pw_client, "al-123", None)
            .unwrap()
            .build()
            .unwrap();
        assert!(pw_req.headers().get("Remote-User").is_none());
        let pw_query = pw_req.url().query().unwrap_or("");
        assert!(pw_query.contains("u=alice"), "{pw_query}");
        assert!(pw_query.contains("t="), "{pw_query}");
        assert!(pw_query.contains("s="), "{pw_query}");
    }

    #[test]
    fn placeholder_verdict_cache_bounds_entries_at_capacity() {
        let mut cache = PlaceholderVerdictCache::new();
        for i in 0..(PLACEHOLDER_CACHE_MAX + 50) {
            cache.insert(
                PlaceholderCacheKey {
                    id: format!("al-{i}"),
                    size: Some(300),
                    etag_or_len: format!("etag:v{i}"),
                },
                i.is_multiple_of(2),
            );
        }
        assert_eq!(cache.entries.len(), PLACEHOLDER_CACHE_MAX);
        // Oldest entries were evicted, newest remain.
        assert_eq!(
            cache.get(&PlaceholderCacheKey {
                id: "al-0".to_string(),
                size: Some(300),
                etag_or_len: "etag:v0".to_string(),
            }),
            None
        );
        let last = PLACEHOLDER_CACHE_MAX + 49;
        assert_eq!(
            cache.get(&PlaceholderCacheKey {
                id: format!("al-{last}"),
                size: Some(300),
                etag_or_len: format!("etag:v{last}"),
            }),
            Some(last.is_multiple_of(2))
        );
    }

    #[tokio::test]
    async fn failed_upstream_fetch_logs_no_subsonic_credentials() {
        let log = crate::test_log::LogCapture::start();
        // Nothing listens on port 1, so the request fails before any answer.
        let navidrome = soulbeet::NavidromeClientBuilder::new()
            .base_url("http://127.0.0.1:1")
            .username("alice")
            .password("secret")
            .build()
            .unwrap();

        let resp =
            proxy_cover_art_with(&COVER_ART_CLIENT, &navidrome, "al-1", None, &HeaderMap::new())
                .await;

        assert_eq!(resp.status(), StatusCode::BAD_GATEWAY);
        let lines = log.lines().join("\n");
        assert!(lines.contains("Cover art upstream fetch failed for al-1"), "{lines}");
        for leak in [
            "u=alice",
            "&t=",
            "?t=",
            "&s=",
            "?s=",
            "secret",
            "getCoverArt?",
        ] {
            assert!(!lines.contains(leak), "{leak} in {lines}");
        }
    }

    #[tokio::test]
    async fn cover_art_forwards_if_none_match_returns_304_and_refuses_redirects() {
        use axum::routing::get as axum_get;

        let cover_img = RgbaImage::from_fn(128, 128, |x, y| {
            Rgba([((x * 2) as u8), ((y * 2) as u8), 100, 255])
        });
        let cover_bytes = std::sync::Arc::new(encode_image(&cover_img, ImageFormat::Png));
        let cover_for_route = cover_bytes.clone();

        let app = Router::new().route(
            "/rest/getCoverArt",
            axum_get(move |headers: HeaderMap, Query(q): Query<HashMap<String, String>>| {
                let bytes = cover_for_route.clone();
                async move {
                    if q.get("id").map(String::as_str) == Some("al-redirect") {
                        return Response::builder()
                            .status(StatusCode::FOUND)
                            .header(axum::http::header::LOCATION, "http://169.254.169.254/latest")
                            .body(axum::body::Body::empty())
                            .unwrap();
                    }
                    if headers.get(IF_NONE_MATCH).and_then(|v| v.to_str().ok())
                        == Some("\"etag-42\"")
                    {
                        return Response::builder()
                            .status(StatusCode::NOT_MODIFIED)
                            .header(ETAG, "\"etag-42\"")
                            .body(axum::body::Body::empty())
                            .unwrap();
                    }
                    Response::builder()
                        .status(StatusCode::OK)
                        .header(CONTENT_TYPE, "image/png")
                        .header(ETAG, "\"etag-42\"")
                        .body(axum::body::Body::from((*bytes).clone()))
                        .unwrap()
                }
            }),
        );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let base = format!("http://{addr}");
        let navidrome = soulbeet::NavidromeClientBuilder::new()
            .base_url(&base)
            .username("alice")
            .password("secret")
            .build()
            .unwrap();

        // First request returns 200 OK with ETag.
        let resp_ok =
            proxy_cover_art_with(&COVER_ART_CLIENT, &navidrome, "al-ok", Some(256), &HeaderMap::new())
                .await;
        assert_eq!(resp_ok.status(), StatusCode::OK);
        assert_eq!(
            resp_ok.headers().get(ETAG).and_then(|v| v.to_str().ok()),
            Some("\"etag-42\"")
        );

        // Conditional request forwards If-None-Match and returns 304 Not Modified with ETag & Cache-Control.
        let mut cond_headers = HeaderMap::new();
        cond_headers.insert(IF_NONE_MATCH, HeaderValue::from_static("\"etag-42\""));
        let resp_304 =
            proxy_cover_art_with(&COVER_ART_CLIENT, &navidrome, "al-ok", Some(256), &cond_headers)
                .await;
        assert_eq!(resp_304.status(), StatusCode::NOT_MODIFIED);
        assert_eq!(
            resp_304.headers().get(ETAG).and_then(|v| v.to_str().ok()),
            Some("\"etag-42\"")
        );
        assert_eq!(
            resp_304
                .headers()
                .get(CACHE_CONTROL)
                .and_then(|v| v.to_str().ok()),
            Some("private, max-age=86400")
        );

        // Redirect from upstream is NOT followed (returns 404 placeholder_not_found).
        let resp_redir = proxy_cover_art_with(
            &COVER_ART_CLIENT,
            &navidrome,
            "al-redirect",
            Some(256),
            &HeaderMap::new(),
        )
        .await;
        assert_eq!(resp_redir.status(), StatusCode::NOT_FOUND);
    }
}
