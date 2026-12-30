//! Same-origin OpenSubsonic streaming proxy (`GET`/`HEAD /api/navidrome-proxy/rest/{endpoint}`).
//!
//! Allows Web, Desktop, and Android clients to browse, load artwork, scrobble, and stream audio
//! through Soulbeet when `NAVIDROME_PUBLIC_URL` is not configured (for example when Navidrome only
//! listens on a container-internal hostname like `http://navidrome:4533`).
//!
//! Security boundaries:
//! - Upstream origin is strictly locked to `CONFIG.navidrome_url()` (never caller-controlled,
//!   redirects disabled).
//! - Only an explicit allowlist of client Subsonic `/rest/*` endpoints (with optional `.view`
//!   suffix) is proxied; admin and server-management endpoints are rejected.
//! - Callers must supply either non-empty Subsonic auth query parameters (`u` + (`t` & `s` or `p`)),
//!   OR (when `NAVIDROME_PROXY_USER_HEADER` is configured) a valid Soulbeet session (cookie or
//!   Bearer JWT), in which case Soulbeet strips any spoofed inbound proxy header, verifies `u`,
//!   and injects `<NAVIDROME_PROXY_USER_HEADER>: <authenticated_username>` upstream.
//! - Media responses stream zero-buffer via `Body::from_stream` with `Range` support and no
//!   overall request timeout so lossless FLAC streams never truncate.

pub(crate) mod cast;

use std::collections::HashSet;
use std::sync::{Arc, LazyLock, OnceLock};
use std::time::Duration;

use axum::{
    body::Body,
    extract::State,
    http::{
        header::{
            ACCEPT, ACCEPT_ENCODING, ACCEPT_RANGES, CACHE_CONTROL, CONTENT_DISPOSITION,
            CONTENT_LENGTH, CONTENT_RANGE, CONTENT_SECURITY_POLICY, CONTENT_TYPE, ETAG,
            IF_MODIFIED_SINCE, IF_NONE_MATCH, IF_RANGE, LAST_MODIFIED, RANGE, VARY,
        },
        HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Uri,
    },
    response::{IntoResponse, Response},
    routing::get,
    Router,
};
use futures::TryStreamExt;

use crate::models::discovery_playlist::{DiscoveryTrackRow, ScrobblePolicy};
use crate::navidrome_proxy_transcode::{
    audio_content_type, extract_auth_cache_key, extract_transcode_key, is_non_seekable_response,
    serve_cached_entry, sweep_stale_temp_dirs, wait_inflight, CacheLookup, ClaimMissResult,
    InflightGuard, InflightState, PeekStatus, ServeError, TranscodeCache,
};

/// Base path advertised by `/api/client/bootstrap` when `NAVIDROME_PUBLIC_URL` is unset.
pub const PROXY_BASE_PATH: &str = "/api/navidrome-proxy";

const REST_PREFIX: &str = "/api/navidrome-proxy/rest/";
const ROUTE_PATH: &str = "/api/navidrome-proxy/rest/{*endpoint}";
const X_ACCEL_BUFFERING: HeaderName = HeaderName::from_static("x-accel-buffering");
const X_CONTENT_TYPE_OPTIONS: HeaderName = HeaderName::from_static("x-content-type-options");
const PROXY_CSP: HeaderValue = HeaderValue::from_static("default-src 'none'; sandbox");
const VARY_AUTH: HeaderValue = HeaderValue::from_static("Cookie, Authorization");

/// Explicit allowlist of OpenSubsonic client endpoints (canonical names without `.view`).
/// Admin and server-management endpoints (such as `startScan`, `createUser`, `deleteUser`,
/// `createShare`, `jukeboxControl`, and playlist admin mutations) are intentionally excluded.
const ALLOWED_ENDPOINTS: &[&str] = &[
    "ping",
    "getOpenSubsonicExtensions",
    "getArtists",
    "getArtist",
    "getAlbumList2",
    "getAlbum",
    "getSong",
    "getPlaylists",
    "getPlaylist",
    "getStarred2",
    "getGenres",
    "search3",
    "getCoverArt",
    "stream",
    "download",
    "scrobble",
    "star",
    "unstar",
    "setRating",
    "getLyricsBySongId",
    "getLyrics",
];

const FORWARDED_REQUEST_HEADERS: &[HeaderName] = &[
    RANGE,
    IF_RANGE,
    IF_NONE_MATCH,
    IF_MODIFIED_SINCE,
    ACCEPT,
];

const FORWARDED_RESPONSE_HEADERS: &[HeaderName] = &[
    CONTENT_TYPE,
    CONTENT_LENGTH,
    CONTENT_RANGE,
    ACCEPT_RANGES,
    ETAG,
    LAST_MODIFIED,
    CACHE_CONTROL,
    CONTENT_DISPOSITION,
];

/// Shared HTTP client with connect timeout and NO overall request timeout so long lossless
/// FLAC streams never cut off mid-track. Redirects are disabled so upstream cannot redirect
/// Soulbeet to arbitrary hosts.
static PROXY_CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("navidrome proxy HTTP client")
});

/// Shared bounded LRU temp-file cache for non-seekable Navidrome transcode streams.
///
/// Lazily initialized on first production router creation so unit tests and processes that never
/// mount the proxy do not allocate temp directories, and so [`invalidate_transcode_song`] is a
/// zero-cost no-op when uninitialized.
static TRANSCODE_CACHE: OnceLock<Arc<TranscodeCache>> = OnceLock::new();

fn production_transcode_cache() -> Arc<TranscodeCache> {
    Arc::clone(TRANSCODE_CACHE.get_or_init(|| {
        sweep_stale_temp_dirs();
        Arc::new(TranscodeCache::new())
    }))
}

/// Evicts any cached transcodes and negative-cache entries for `song_id` from the production
/// transcode proxy cache. Zero-cost no-op if the proxy has not been initialized.
pub fn invalidate_transcode_song(song_id: &str) {
    if let Some(cache) = TRANSCODE_CACHE.get() {
        cache.invalidate_song(song_id);
    }
}

const SCROBBLE_OK_JSON: &str = r#"{"subsonic-response":{"status":"ok","version":"1.16.1","type":"navidrome","openSubsonic":true}}"#;
const SCROBBLE_OK_XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?><subsonic-response xmlns="http://subsonic.org/restapi" status="ok" version="1.16.1"/>"#;

#[derive(Clone)]
enum UpstreamSource {
    Config,
    #[cfg(test)]
    Fixed {
        base_url: Option<String>,
        proxy_user_header: Option<String>,
        session_store: Option<(sqlx::SqlitePool, std::sync::Arc<crate::secret_key::SecretKey>)>,
    },
}

impl UpstreamSource {
    fn base_url(&self) -> Option<&str> {
        match self {
            Self::Config => crate::config::CONFIG.navidrome_url(),
            #[cfg(test)]
            Self::Fixed { base_url, .. } => base_url.as_deref(),
        }
    }

    fn proxy_user_header(&self) -> Option<&str> {
        match self {
            Self::Config => crate::config::CONFIG.navidrome_proxy_user_header(),
            #[cfg(test)]
            Self::Fixed {
                proxy_user_header, ..
            } => proxy_user_header.as_deref(),
        }
    }

    async fn verify_session(
        &self,
        token: Option<&str>,
    ) -> Result<crate::auth::UserCtx, (StatusCode, String)> {
        match self {
            Self::Config => {
                crate::server_fns::guard::load_session(
                    token,
                    &crate::db::DB,
                    crate::secret_key::current(),
                )
                .await
            }
            #[cfg(test)]
            Self::Fixed {
                session_store: Some((db, key)),
                ..
            } => crate::server_fns::guard::load_session(token, db, key).await,
            #[cfg(test)]
            Self::Fixed {
                session_store: None,
                ..
            } => Err((StatusCode::UNAUTHORIZED, "No auth token found".to_string())),
        }
    }
}

struct OptionalCookies(Option<tower_cookies::Cookies>);

impl<S> axum::extract::FromRequestParts<S> for OptionalCookies
where
    S: Send + Sync,
{
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        _state: &S,
    ) -> Result<Self, Self::Rejection> {
        Ok(Self(
            parts.extensions.get::<tower_cookies::Cookies>().cloned(),
        ))
    }
}

#[derive(Clone)]
enum DiscoverySongLookup {
    /// Production lookup against Soulbeet's SQLite `discovery_tracks` table.
    Database,
    #[cfg(test)]
    Sqlite(sqlx::SqlitePool),
    #[cfg(test)]
    WithNative(sqlx::SqlitePool, Arc<soulbeet::navidrome::NavidromeClient>),
    #[cfg(test)]
    Static(std::sync::Arc<HashSet<String>>),
    #[cfg(test)]
    Failing,
}

impl DiscoverySongLookup {
    async fn scrobble_policy(
        &self,
        song_ids: &[&str],
        username: &str,
        session_user_id: Option<&crate::auth::UserId>,
    ) -> Result<ScrobblePolicy, String> {
        let pool: &sqlx::SqlitePool = match self {
            Self::Database => &crate::db::DB,
            #[cfg(test)]
            Self::Sqlite(pool) | Self::WithNative(pool, _) => pool,
            #[cfg(test)]
            Self::Static(ids) => {
                let mut policy = ScrobblePolicy::default();
                policy.excluded_ids.extend(ids.iter().cloned());
                return Ok(policy);
            }
            #[cfg(test)]
            Self::Failing => return Err("simulated database lookup error".into()),
        };
        DiscoveryTrackRow::scrobble_policy_in(pool, song_ids, Some(username), session_user_id)
            .await
            .map_err(|e| e.to_string())
    }

    async fn resolve_scan_gap(
        &self,
        policy: &mut ScrobblePolicy,
        ids: &[&str],
        username: &str,
        session_user_id: Option<&crate::auth::UserId>,
    ) -> Result<(), String> {
        let user = policy.user_id.as_ref().ok_or("Unknown listener")?;
        let (db, navi, music_path): (&sqlx::SqlitePool, _, _) = match self {
            Self::Database => (
                &crate::db::DB,
                crate::services::navidrome_client_for_user(user.as_str())
                    .await
                    .map_err(|e| e.to_string())?,
                crate::config::CONFIG.navidrome_music_path(),
            ),
            #[cfg(test)]
            Self::WithNative(pool, navi) => (pool, Arc::clone(navi), None),
            #[cfg(test)]
            _ => return Err("No native client".into()),
        };
        let resolved = policy.resolve_missing_in(db, &navi, music_path).await?;
        if self.scrobble_policy(ids, username, session_user_id).await? != *policy {
            return Err("Discovery changed during song lookup".into());
        }
        for id in &policy.unresolved_ids {
            if *resolved.get(id).ok_or("Unresolved song identity")? {
                policy.pending_ids.insert(id.clone());
            }
        }
        Ok(())
    }

    async fn resolve_user_id(&self, username: &str) -> Option<crate::auth::UserId> {
        let trimmed = username.trim();
        if trimmed.is_empty() {
            return None;
        }
        let pool: &sqlx::SqlitePool = match self {
            Self::Database => &crate::db::DB,
            #[cfg(test)]
            Self::Sqlite(pool) | Self::WithNative(pool, _) => pool,
            #[cfg(test)]
            Self::Static(_) | Self::Failing => return None,
        };
        // Reuse `User::find_by_name_in` so exact matches win over case variants and
        // ambiguous case collisions return `None` instead of picking an arbitrary user.
        match crate::models::user::User::find_by_name_in(pool, trimmed).await {
            Ok(crate::models::user::NameMatch::One(user)) => {
                Some(crate::auth::UserId::new(&user.id))
            }
            _ => None,
        }
    }
}

#[derive(Clone)]
struct ProxyState {
    upstream: UpstreamSource,
    discovery: DiscoverySongLookup,
    transcode_cache: Arc<TranscodeCache>,
}

/// Builds the Subsonic proxy router using `CONFIG.navidrome_url()`.
pub fn router() -> Router {
    router_with_state(ProxyState {
        upstream: UpstreamSource::Config,
        discovery: DiscoverySongLookup::Database,
        transcode_cache: production_transcode_cache(),
    })
}

#[cfg(test)]
fn fixed_upstream(upstream_url: Option<String>) -> UpstreamSource {
    UpstreamSource::Fixed {
        base_url: upstream_url,
        proxy_user_header: None,
        session_store: None,
    }
}

/// Builds the Subsonic proxy router pinned to an explicit upstream URL (for tests without a DB).
#[cfg(test)]
pub(crate) fn router_with_upstream(upstream_url: Option<String>) -> Router {
    router_with_state(ProxyState {
        upstream: fixed_upstream(upstream_url),
        discovery: DiscoverySongLookup::Static(Arc::new(HashSet::new())),
        transcode_cache: Arc::new(TranscodeCache::new()),
    })
}

#[cfg(test)]
fn router_with_transcode_cache(
    upstream_url: Option<String>,
    transcode_cache: Arc<TranscodeCache>,
) -> Router {
    router_with_state(ProxyState {
        upstream: fixed_upstream(upstream_url),
        discovery: DiscoverySongLookup::Static(Arc::new(HashSet::new())),
        transcode_cache,
    })
}

/// Builds the Subsonic proxy router pinned to an explicit upstream URL, proxy user header,
/// and test session store (for tests).
#[cfg(test)]
pub(crate) fn router_with_proxy_auth(
    upstream_url: Option<String>,
    proxy_user_header: Option<String>,
    db: sqlx::SqlitePool,
    key: Arc<crate::secret_key::SecretKey>,
) -> Router {
    router_with_state(ProxyState {
        upstream: UpstreamSource::Fixed {
            base_url: upstream_url,
            proxy_user_header,
            session_store: Some((db.clone(), key)),
        },
        discovery: DiscoverySongLookup::Sqlite(db),
        transcode_cache: Arc::new(TranscodeCache::new()),
    })
    .layer(tower_cookies::CookieManagerLayer::new())
}

#[cfg(test)]
fn router_with_discovery_ids(upstream_url: Option<String>, ids: HashSet<String>) -> Router {
    router_with_state(ProxyState {
        upstream: fixed_upstream(upstream_url),
        discovery: DiscoverySongLookup::Static(Arc::new(ids)),
        transcode_cache: Arc::new(TranscodeCache::new()),
    })
}

#[cfg(test)]
fn router_with_db(upstream_url: Option<String>, db: sqlx::SqlitePool) -> Router {
    router_with_state(ProxyState {
        upstream: fixed_upstream(upstream_url),
        discovery: DiscoverySongLookup::Sqlite(db),
        transcode_cache: Arc::new(TranscodeCache::new()),
    })
}

#[cfg(test)]
fn router_with_failing_discovery_lookup(upstream_url: Option<String>) -> Router {
    router_with_state(ProxyState {
        upstream: fixed_upstream(upstream_url),
        discovery: DiscoverySongLookup::Failing,
        transcode_cache: Arc::new(TranscodeCache::new()),
    })
}

fn router_with_state(state: ProxyState) -> Router {
    Router::new()
        .route(ROUTE_PATH, get(proxy_subsonic).head(proxy_subsonic))
        .route("/api/cast/stream", get(cast::stream).options(cast::stream))
        .with_state(state)
}

/// Validates a Subsonic endpoint path segment (accepting an optional `.view` suffix)
/// against path traversal, control characters, and the explicit client endpoint allowlist.
///
/// Returns the canonical endpoint name (without `.view`) on success.
pub fn validate_subsonic_endpoint(raw: &str) -> Result<&'static str, StatusCode> {
    if raw.is_empty()
        || raw.bytes().any(|b| b < 0x20 || b == 0x7f)
        || raw.contains('/')
        || raw.contains('\\')
        || raw.contains("..")
        || raw.contains('?')
        || raw.contains('#')
        || raw.contains('%')
    {
        return Err(StatusCode::BAD_REQUEST);
    }

    let canonical = raw.strip_suffix(".view").unwrap_or(raw);
    ALLOWED_ENDPOINTS
        .iter()
        .copied()
        .find(|&allowed| allowed == canonical)
        .ok_or(StatusCode::NOT_FOUND)
}

const NON_STREAMING_TIMEOUT: Duration = Duration::from_secs(30);

fn is_streaming_endpoint(canonical: &str) -> bool {
    matches!(canonical, "stream" | "download")
}

fn is_mutating_endpoint(canonical: &str) -> bool {
    matches!(canonical, "setRating" | "star" | "unstar" | "scrobble")
}

/// Checks whether the parsed query pairs contain non-empty Subsonic auth parameters:
/// `u` AND ((`t` AND `s`) OR `p`).
fn has_subsonic_auth(pairs: &[(String, String)]) -> bool {
    let non_empty = |key: &str| {
        pairs
            .iter()
            .any(|(k, v)| k == key && !v.trim().is_empty())
    };
    let has_user = non_empty("u");
    let has_token = non_empty("t") && non_empty("s");
    let has_password = non_empty("p");
    has_user && (has_token || has_password)
}

fn build_upstream_url(
    upstream_base: &str,
    raw_endpoint: &str,
    query_pairs: &[(String, String)],
) -> Result<url::Url, StatusCode> {
    let trimmed = upstream_base.trim();
    if trimmed.is_empty() {
        return Err(StatusCode::SERVICE_UNAVAILABLE);
    }
    let mut url = url::Url::parse(trimmed).map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err(StatusCode::SERVICE_UNAVAILABLE);
    }
    let base_path = url.path().trim_end_matches('/');
    let full_path = format!("{base_path}/rest/{raw_endpoint}");
    url.set_path(&full_path);
    url.set_fragment(None);
    url.set_query(None);
    {
        let mut qp = url.query_pairs_mut();
        for (k, v) in query_pairs {
            qp.append_pair(k, v);
        }
    }
    Ok(url)
}

/// Navidrome reads the first value of a scalar parameter. Reject conflicting identities
/// before header authentication can strip credentials or a filtered request can become a ping.
fn scrobble_submission(pairs: &mut [(String, String)]) -> Result<bool, StatusCode> {
    let mut seen = HashSet::new();
    let mut submission = true;
    let mut password = false;
    let mut token = false;
    for (key, value) in pairs {
        let name = key.to_ascii_lowercase();
        match name.as_str() {
            "submission" => {
                key.make_ascii_lowercase();
                submission = match value.to_ascii_lowercase().as_str() {
                    "true" | "on" | "1" => true,
                    "false" | "off" | "0" => false,
                    _ => return Err(StatusCode::BAD_REQUEST),
                };
            }
            "u" => {}
            "p" => password = !value.is_empty(),
            "t" | "s" => token |= !value.is_empty(),
            "jwt" | "apikey" => return Err(StatusCode::BAD_REQUEST),
            _ => continue,
        }
        if *key != name || !seen.insert(name) {
            return Err(StatusCode::BAD_REQUEST);
        }
    }
    if password && token {
        return Err(StatusCode::BAD_REQUEST);
    }
    Ok(submission)
}

/// Keep each timestamp with its original song. Return false when only a ping is needed.
fn filter_scrobble_query_pairs(
    query_pairs: &mut Vec<(String, String)>,
    excluded_ids: &HashSet<String>,
) -> bool {
    if excluded_ids.is_empty() {
        return true;
    }

    let keep: Vec<bool> = query_pairs
        .iter()
        .filter(|(k, _)| k == "id")
        .map(|(_, v)| !excluded_ids.contains(v))
        .collect();
    if !keep.contains(&true) {
        return false;
    }

    let mut ids = keep.iter().copied();
    let mut times = ids.clone();
    query_pairs.retain(|(k, _)| match k.as_str() {
        "id" => ids.next().unwrap_or(false),
        "time" => times.next().unwrap_or(false),
        _ => true,
    });
    true
}

fn subsonic_username(query_pairs: &[(String, String)]) -> Option<&str> {
    query_pairs
        .iter()
        .rev()
        .find(|(k, v)| k == "u" && !v.trim().is_empty())
        .map(|(_, v)| v.as_str())
}

enum SubsonicResponseFormat<'a> {
    Json,
    Jsonp(&'a str),
    Xml,
}

fn is_valid_jsonp_callback(callback: &str) -> bool {
    !callback.is_empty()
        && callback
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'$' || b == b'.')
}

fn subsonic_response_format(query_pairs: &[(String, String)]) -> SubsonicResponseFormat<'_> {
    let format = query_pairs
        .iter()
        .rev()
        .find(|(k, _)| k == "f")
        .map(|(_, v)| v.as_str());
    match format {
        Some(f) if f.eq_ignore_ascii_case("json") => SubsonicResponseFormat::Json,
        Some(f) if f.eq_ignore_ascii_case("jsonp") => {
            let callback = query_pairs
                .iter()
                .rev()
                .find(|(k, _)| k == "callback")
                .map(|(_, v)| v.as_str())
                .filter(|cb| is_valid_jsonp_callback(cb));
            match callback {
                Some(cb) => SubsonicResponseFormat::Jsonp(cb),
                None => SubsonicResponseFormat::Json,
            }
        }
        _ => SubsonicResponseFormat::Xml,
    }
}

fn subsonic_scrobble_ok_response(
    query_pairs: &[(String, String)],
    method: &Method,
    vary_auth: bool,
) -> Response {
    let (content_type, payload): (&'static str, String) =
        match subsonic_response_format(query_pairs) {
            SubsonicResponseFormat::Json => ("application/json", SCROBBLE_OK_JSON.to_string()),
            SubsonicResponseFormat::Jsonp(callback) => (
                "application/javascript; charset=utf-8",
                format!("{callback}({SCROBBLE_OK_JSON});"),
            ),
            SubsonicResponseFormat::Xml => ("application/xml", SCROBBLE_OK_XML.to_string()),
        };
    let len = payload.len();
    let body = if *method == Method::HEAD {
        Body::empty()
    } else {
        Body::from(payload)
    };
    let mut builder = Response::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, content_type)
        .header(CONTENT_LENGTH, len.to_string())
        .header(CACHE_CONTROL, "no-store")
        .header(X_CONTENT_TYPE_OPTIONS, "nosniff")
        .header(CONTENT_SECURITY_POLICY, PROXY_CSP);
    if vary_auth {
        builder = builder.header(VARY, VARY_AUTH);
    }
    builder
        .body(body)
        .unwrap_or_else(|_| error_response(StatusCode::INTERNAL_SERVER_ERROR))
}

fn ping_auth_query_pairs(query_pairs: &[(String, String)]) -> Vec<(String, String)> {
    let mut pairs: Vec<(String, String)> = query_pairs
        .iter()
        .filter(|(k, _)| matches!(k.as_str(), "u" | "t" | "s" | "p" | "v" | "c"))
        .cloned()
        .collect();
    pairs.push(("f".to_string(), "json".to_string()));
    pairs
}

/// Verifies the caller's Subsonic credentials against upstream `/rest/ping` (which never mutates
/// play counts) before short-circuiting a discovery scrobble. Returns `Ok(())` only when upstream
/// responds HTTP 2xx with a Subsonic JSON envelope whose `status == "ok"`. Otherwise returns the
/// upstream error response so callers with bogus credentials cannot probe discovery song IDs.
async fn verify_subsonic_auth_via_ping(
    upstream_base: &str,
    query_pairs: &[(String, String)],
    injected_proxy_header: Option<&(HeaderName, HeaderValue)>,
    method: &Method,
) -> Result<(), Response> {
    let ping_pairs = ping_auth_query_pairs(query_pairs);
    let ping_url =
        build_upstream_url(upstream_base, "ping", &ping_pairs).map_err(error_response)?;

    let mut ping_req = PROXY_CLIENT
        .get(ping_url)
        .header(ACCEPT_ENCODING, "identity")
        .timeout(Duration::from_secs(15));
    if let Some((header_name, header_value)) = injected_proxy_header {
        ping_req = ping_req.header(header_name.clone(), header_value.clone());
    }
    let upstream_resp = ping_req
        .send()
        .await
        .map_err(|err| {
            let sanitized = err.without_url();
            let status = if sanitized.is_timeout() {
                StatusCode::GATEWAY_TIMEOUT
            } else {
                StatusCode::BAD_GATEWAY
            };
            tracing::warn!(
                endpoint = "ping",
                "Navidrome Subsonic auth verification failed: {sanitized}"
            );
            error_response(status)
        })?;

    let status = upstream_resp.status();
    let content_type = upstream_resp.headers().get(CONTENT_TYPE).cloned();
    let body_bytes = upstream_resp.bytes().await.map_err(|err| {
        let sanitized = err.without_url();
        tracing::warn!(
            endpoint = "ping",
            "Navidrome Subsonic auth verification body read failed: {sanitized}"
        );
        error_response(StatusCode::BAD_GATEWAY)
    })?;

    if status.is_success() {
        let is_ok = serde_json::from_slice::<serde_json::Value>(&body_bytes)
            .ok()
            .and_then(|v| {
                v.get("subsonic-response")
                    .and_then(|r| r.get("status"))
                    .and_then(|s| s.as_str())
                    .map(|s| s.eq_ignore_ascii_case("ok"))
            })
            .unwrap_or(false);
        if is_ok {
            return Ok(());
        }
    }

    let mut builder = Response::builder()
        .status(status)
        .header(CONTENT_LENGTH, body_bytes.len().to_string())
        .header(CACHE_CONTROL, "no-store")
        .header(X_CONTENT_TYPE_OPTIONS, "nosniff")
        .header(CONTENT_SECURITY_POLICY, PROXY_CSP);
    if injected_proxy_header.is_some() {
        builder = builder.header(VARY, VARY_AUTH);
    }
    if let Some(ct) = content_type {
        builder = builder.header(CONTENT_TYPE, ct);
    }
    let body = if *method == Method::HEAD {
        Body::empty()
    } else {
        Body::from(body_bytes)
    };
    Err(builder
        .body(body)
        .unwrap_or_else(|_| error_response(StatusCode::INTERNAL_SERVER_ERROR)))
}

fn error_response(status: StatusCode) -> Response {
    (
        status,
        [(CACHE_CONTROL, HeaderValue::from_static("no-store"))],
    )
        .into_response()
}

/// Parses a Subsonic JSON, JSONP, or XML response body and returns `true` ONLY when the
/// Subsonic envelope explicitly reports `status="ok"`. Prevents failed HTTP 200 Subsonic
/// responses (e.g. bad credentials error 40) from triggering reactive invalidations or patches.
fn subsonic_body_status_is_ok(bytes: &[u8]) -> bool {
    let Ok(raw) = std::str::from_utf8(bytes) else {
        return false;
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.starts_with('{') {
        return json_subsonic_status_is_ok(trimmed);
    }
    if trimmed.starts_with('<') {
        let lower = trimmed.to_ascii_lowercase();
        let Some(tag_start) = lower.find("<subsonic-response") else {
            return false;
        };
        let rest = &lower[tag_start..];
        let Some(tag_end) = rest.find('>') else {
            return false;
        };
        let open_tag = &rest[..tag_end];
        let has_ok = open_tag.contains("status=\"ok\"") || open_tag.contains("status='ok'");
        let has_failed =
            open_tag.contains("status=\"failed\"") || open_tag.contains("status='failed'");
        return has_ok && !has_failed;
    }
    // JSONP wrapper such as `callback({"subsonic-response":{"status":"ok"}});`
    if let (Some(open), Some(close)) = (trimmed.find('('), trimmed.rfind(')')) {
        if open < close {
            let inner = trimmed[open + 1..close].trim();
            if inner.starts_with('{') {
                return json_subsonic_status_is_ok(inner);
            }
        }
    }
    false
}

fn json_subsonic_status_is_ok(json_str: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(json_str)
        .ok()
        .and_then(|v| {
            v.get("subsonic-response")
                .and_then(|r| r.get("status"))
                .and_then(|s| s.as_str())
                .map(|s| s.eq_ignore_ascii_case("ok"))
        })
        .unwrap_or(false)
}

async fn notify_subsonic_mutation(
    state: &ProxyState,
    canonical: &str,
    query_pairs: &[(String, String)],
    authed_user_id: Option<crate::auth::UserId>,
) {
    let resolved_uid = match authed_user_id {
        Some(uid) => Some(uid),
        None if canonical == "scrobble" => None,
        None => match subsonic_username(query_pairs) {
            Some(u) => state.discovery.resolve_user_id(u).await,
            None => None,
        },
    };
    let Some(uid) = resolved_uid else {
        return;
    };
    let song_ids: Vec<String> = query_pairs
        .iter()
        .filter(|(k, v)| k == "id" && !v.trim().is_empty())
        .map(|(_, v)| v.clone())
        .collect();
    match canonical {
        "star" | "unstar" => {
            let starred = canonical == "star";
            if song_ids.is_empty() {
                crate::events::notify_user(
                    &uid,
                    &[
                        shared::events::StateDomain::Curation,
                        shared::events::StateDomain::Mixes,
                    ],
                    None,
                    None,
                );
            } else {
                for sid in &song_ids {
                    crate::events::notify_user(
                        &uid,
                        &[shared::events::StateDomain::Curation],
                        Some(shared::events::CurationPatch {
                            song_id: sid.clone(),
                            starred: Some(starred),
                            rating: None,
                            dropped: None,
                            kept: None,
                        }),
                        Some(sid.clone()),
                    );
                }
                crate::events::notify_user(
                    &uid,
                    &[shared::events::StateDomain::Mixes],
                    None,
                    song_ids.first().cloned(),
                );
            }
        }
        "setRating" => {
            let rating = query_pairs
                .iter()
                .find(|(k, _)| k == "rating")
                .and_then(|(_, v)| v.trim().parse::<u8>().ok())
                .filter(|&r| r <= 5);
            let patch = song_ids.first().and_then(|sid| {
                rating.map(|r| shared::events::CurationPatch {
                    song_id: sid.clone(),
                    starred: None,
                    rating: Some(r),
                    dropped: None,
                    kept: None,
                })
            });
            crate::events::notify_user(
                &uid,
                &[
                    shared::events::StateDomain::Curation,
                    shared::events::StateDomain::Mixes,
                ],
                patch,
                song_ids.first().cloned(),
            );
        }
        "scrobble" => {
            crate::events::notify_user(
                &uid,
                &[
                    shared::events::StateDomain::Curation,
                    shared::events::StateDomain::Mixes,
                ],
                None,
                song_ids.first().cloned(),
            );
        }
        _ => {}
    }
}

async fn proxy_subsonic(
    State(state): State<ProxyState>,
    cookies: OptionalCookies,
    method: Method,
    uri: Uri,
    req_headers: HeaderMap,
) -> Response {
    forward(state, cookies, method, uri, req_headers, None).await
}

async fn forward(
    state: ProxyState,
    cookies: OptionalCookies,
    method: Method,
    uri: Uri,
    req_headers: HeaderMap,
    cast_listener: Option<crate::auth::UserCtx>,
) -> Response {
    // Inspect the raw URI path rather than percent-decoded `Path<String>` so crafted
    // percent-encoded paths like `stream%2Eview` are rejected and always stay consistent
    // with `web/src/compression.rs`'s raw path check.
    let Some(raw_endpoint) = uri.path().strip_prefix(REST_PREFIX) else {
        return error_response(StatusCode::BAD_REQUEST);
    };
    let canonical = match validate_subsonic_endpoint(raw_endpoint) {
        Ok(ep) => ep,
        Err(status) => return error_response(status),
    };

    let raw_query = uri.query().unwrap_or("");
    let mut query_pairs: Vec<(String, String)> = url::form_urlencoded::parse(raw_query.as_bytes())
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    let submission = if canonical == "scrobble" {
        match scrobble_submission(&mut query_pairs) {
            Ok(value) => value,
            Err(status) => return error_response(status),
        }
    } else {
        false
    };

    let configured_proxy_header = state
        .upstream
        .proxy_user_header()
        .map(str::trim)
        .filter(|h| !h.is_empty());

    let mut injected_proxy_header: Option<(HeaderName, HeaderValue)> = None;
    let mut authed_user_id: Option<crate::auth::UserId> = None;
    let mut authed_username: Option<String> = None;

    if !has_subsonic_auth(&query_pairs) {
        let Some(header_name_str) = configured_proxy_header else {
            return error_response(StatusCode::UNAUTHORIZED);
        };
        let cookie_token = cookies
            .0
            .as_ref()
            .and_then(|c| c.get(crate::AUTH_COOKIE_NAME))
            .map(|c| c.value().trim().to_string())
            .filter(|t| !t.is_empty());
        let bearer_token = crate::server_fns::guard::bearer_token(&req_headers);
        let (token, auth_via_cookie) = match (cookie_token, bearer_token) {
            (Some(c), _) => (Some(c), true),
            (None, Some(b)) => (Some(b), false),
            (None, None) => (None, false),
        };
        let auth_user = if let Some(listener) = cast_listener {
            listener
        } else {
            match state.upstream.verify_session(token.as_deref()).await {
                Ok(user) => user,
                Err((status, _)) => return error_response(status),
            }
        };
        authed_user_id = Some(auth_user.id());

        // Block cross-origin CSRF on state-mutating GET endpoints authenticated via ambient cookies.
        if auth_via_cookie
            && is_mutating_endpoint(canonical)
            && crate::csrf::check_origin(&req_headers, &uri).is_err()
        {
            return error_response(StatusCode::FORBIDDEN);
        }

        // Never trust a caller-supplied `u` query parameter to impersonate another user.
        if query_pairs
            .iter()
            .any(|(k, v)| k == "u" && !v.trim().is_empty() && v != &auth_user.username)
        {
            return error_response(StatusCode::FORBIDDEN);
        }

        let Ok(header_name) = HeaderName::from_bytes(header_name_str.as_bytes()) else {
            return error_response(StatusCode::INTERNAL_SERVER_ERROR);
        };
        let Ok(header_value) = HeaderValue::from_str(&auth_user.username) else {
            return error_response(StatusCode::BAD_REQUEST);
        };

        // Strip empty/partial credential params and pin `u` to the authenticated Soulbeet user.
        query_pairs.retain(|(k, _)| !matches!(k.as_str(), "u" | "t" | "s" | "p"));
        authed_username = Some(auth_user.username.clone());
        query_pairs.push(("u".to_string(), auth_user.username));
        injected_proxy_header = Some((header_name, header_value));
    }

    let Some(upstream_base) = state
        .upstream
        .base_url()
        .map(str::trim)
        .filter(|u| !u.is_empty())
    else {
        return error_response(StatusCode::SERVICE_UNAVAILABLE);
    };

    let upstream_method = match method {
        Method::HEAD => reqwest::Method::HEAD,
        Method::GET => reqwest::Method::GET,
        _ => return error_response(StatusCode::METHOD_NOT_ALLOWED),
    };

    if canonical == "scrobble" {
        let Some(username) = subsonic_username(&query_pairs) else {
            return error_response(StatusCode::UNAUTHORIZED);
        };
        let scrobble_ids: Vec<&str> = query_pairs
            .iter()
            .filter(|(k, _)| k == "id")
            .map(|(_, v)| v.as_str())
            .collect();
        let times = query_pairs.iter().filter(|(k, _)| k == "time").count();
        if scrobble_ids.is_empty()
            || scrobble_ids.iter().any(|id| id.trim().is_empty())
            || (times != 0 && times != scrobble_ids.len())
        {
            return error_response(StatusCode::BAD_REQUEST);
        }
        let mut policy = match state
            .discovery
            .scrobble_policy(&scrobble_ids, username, authed_user_id.as_ref())
            .await
        {
            Ok(policy) => policy,
            Err(err) => {
                tracing::warn!("Could not classify Discovery scrobbles: {err}");
                return error_response(StatusCode::SERVICE_UNAVAILABLE);
            }
        };
        // Validate raw credentials before reading the listener's private native catalog.
        let checked = !policy.unresolved_ids.is_empty();
        if checked {
            if let Err(resp) = verify_subsonic_auth_via_ping(
                upstream_base,
                &query_pairs,
                injected_proxy_header.as_ref(),
                &method,
            )
            .await
            {
                return resp;
            }
            if state
                .discovery
                .resolve_scan_gap(
                    &mut policy,
                    &scrobble_ids,
                    username,
                    authed_user_id.as_ref(),
                )
                .await
                .is_err()
            {
                return error_response(StatusCode::SERVICE_UNAVAILABLE);
            }
        }
        authed_user_id = policy.user_id;
        if !submission || policy.generation.is_none() {
            policy.excluded_ids.extend(policy.pending_ids);
        }
        if !filter_scrobble_query_pairs(&mut query_pairs, &policy.excluded_ids) {
            if !checked {
                if let Err(resp) = verify_subsonic_auth_via_ping(
                    upstream_base,
                    &query_pairs,
                    injected_proxy_header.as_ref(),
                    &method,
                )
                .await
                {
                    return resp;
                }
            }
            return subsonic_scrobble_ok_response(
                &query_pairs,
                &method,
                injected_proxy_header.is_some(),
            );
        }
    }

    let upstream_url = match build_upstream_url(upstream_base, raw_endpoint, &query_pairs) {
        Ok(url) => url,
        Err(status) => return error_response(status),
    };

    let transcode_key = extract_transcode_key(
        canonical,
        upstream_base,
        &query_pairs,
        authed_username.as_deref(),
    );
    let auth_cache_key = if injected_proxy_header.is_none() {
        extract_auth_cache_key(upstream_base, &query_pairs)
    } else {
        None
    };
    let mut inflight_guard: Option<InflightGuard> = None;
    let mut allow_post_upstream_fill = true;

    if let Some(ref key) = transcode_key {
        let lookup = if injected_proxy_header.is_some() {
            state
                .transcode_cache
                .lookup_or_claim(key, method == Method::GET)
        } else if method == Method::GET {
            match state.transcode_cache.try_claim_on_miss_only(key) {
                ClaimMissResult::Claimed(guard) => CacheLookup::Claimed(guard),
                ClaimMissResult::Bypass => CacheLookup::Bypass,
                ClaimMissResult::ExistsOrInflight => {
                    let auth_cached = auth_cache_key
                        .as_ref()
                        .is_some_and(|k| state.transcode_cache.is_auth_verified(k));
                    if !auth_cached {
                        if let Err(err_resp) = verify_subsonic_auth_via_ping(
                            upstream_base,
                            &query_pairs,
                            None,
                            &method,
                        )
                        .await
                        {
                            return err_resp;
                        }
                        if let Some(k) = auth_cache_key {
                            state.transcode_cache.record_auth_verified(k);
                        }
                    }
                    state.transcode_cache.lookup_or_claim(key, true)
                }
            }
        } else {
            match state.transcode_cache.peek_status(key) {
                PeekStatus::Cached | PeekStatus::Inflight => {
                    let auth_cached = auth_cache_key
                        .as_ref()
                        .is_some_and(|k| state.transcode_cache.is_auth_verified(k));
                    if !auth_cached {
                        if let Err(err_resp) = verify_subsonic_auth_via_ping(
                            upstream_base,
                            &query_pairs,
                            None,
                            &method,
                        )
                        .await
                        {
                            return err_resp;
                        }
                        if let Some(k) = auth_cache_key {
                            state.transcode_cache.record_auth_verified(k);
                        }
                    }
                    state.transcode_cache.lookup_or_claim(key, false)
                }
                PeekStatus::Miss => CacheLookup::Miss,
            }
        };

        match lookup {
            CacheLookup::Hit(entry) => {
                match serve_cached_entry(
                    &state.transcode_cache,
                    key,
                    entry,
                    &method,
                    &req_headers,
                    injected_proxy_header.is_some(),
                )
                .await
                {
                    Ok(resp) => return resp,
                    Err(ServeError::EvictedMissing) => {}
                    Err(ServeError::IoError) => return error_response(StatusCode::BAD_GATEWAY),
                }
            }
            CacheLookup::Inflight(rx) => match wait_inflight(rx).await {
                InflightState::Ready(entry) => {
                    match serve_cached_entry(
                        &state.transcode_cache,
                        key,
                        entry,
                        &method,
                        &req_headers,
                        injected_proxy_header.is_some(),
                    )
                    .await
                    {
                        Ok(resp) => return resp,
                        Err(ServeError::EvictedMissing) => {}
                        Err(ServeError::IoError) => {
                            return error_response(StatusCode::BAD_GATEWAY);
                        }
                    }
                }
                InflightState::PassThrough => {}
                InflightState::Failed | InflightState::Pending => {
                    allow_post_upstream_fill = false;
                }
            },
            CacheLookup::Claimed(guard) => {
                inflight_guard = Some(guard);
            }
            CacheLookup::Bypass => {
                allow_post_upstream_fill = false;
            }
            CacheLookup::Miss => {}
        }
    }

    // Request identity encoding from upstream so Navidrome preserves exact Content-Length and
    // byte ranges for audio/artwork; Soulbeet's own compression layer compresses JSON responses.
    let mut upstream_req = PROXY_CLIENT
        .request(upstream_method, upstream_url)
        .header(ACCEPT_ENCODING, "identity");
    if !is_streaming_endpoint(canonical) {
        upstream_req = upstream_req.timeout(NON_STREAMING_TIMEOUT);
    }

    for header_name in FORWARDED_REQUEST_HEADERS {
        if configured_proxy_header.is_some_and(|h| header_name.as_str().eq_ignore_ascii_case(h)) {
            continue;
        }
        if let Some(value) = req_headers.get(header_name) {
            upstream_req = upstream_req.header(header_name.clone(), value.clone());
        }
    }
    if let Some((header_name, header_value)) = injected_proxy_header.as_ref() {
        upstream_req = upstream_req.header(header_name.clone(), header_value.clone());
    }

    let upstream_resp = match upstream_req.send().await {
        Ok(resp) => resp,
        Err(err) => {
            // Strip the upstream URL before logging so Subsonic auth query params never leak.
            let sanitized = err.without_url();
            let status = if sanitized.is_timeout() {
                StatusCode::GATEWAY_TIMEOUT
            } else {
                StatusCode::BAD_GATEWAY
            };
            tracing::warn!(
                endpoint = canonical,
                "Navidrome Subsonic proxy upstream request failed: {sanitized}"
            );
            return error_response(status);
        }
    };

    let status = upstream_resp.status();

    if let Some(ref key) = transcode_key {
        if method == Method::GET
            && status == StatusCode::OK
            && allow_post_upstream_fill
            && is_non_seekable_response(upstream_resp.headers(), &req_headers)
        {
            if let Some(content_type) = audio_content_type(upstream_resp.headers()) {
                if let Some(k) = auth_cache_key {
                    state.transcode_cache.record_auth_verified(k);
                }
                let guard = match inflight_guard.take() {
                    Some(g) => Some(g),
                    None => match state.transcode_cache.lookup_or_claim(key, true) {
                        CacheLookup::Hit(entry) => {
                            // Keep `upstream_resp` alive until serving succeeds so a missing temp
                            // file falls through cleanly to our already-open upstream stream.
                            if let Ok(resp) = serve_cached_entry(
                                &state.transcode_cache,
                                key,
                                entry,
                                &method,
                                &req_headers,
                                injected_proxy_header.is_some(),
                            )
                            .await
                            {
                                drop(upstream_resp);
                                return resp;
                            }
                            None
                        }
                        CacheLookup::Inflight(rx) => {
                            // Keep `upstream_resp` alive while awaiting the leader: if the leader
                            // completes with PassThrough or Failed (or if the cached file vanished),
                            // stream our already-open `upstream_resp` cleanly instead of returning 502.
                            if let InflightState::Ready(entry) = wait_inflight(rx).await {
                                if let Ok(resp) = serve_cached_entry(
                                    &state.transcode_cache,
                                    key,
                                    entry,
                                    &method,
                                    &req_headers,
                                    injected_proxy_header.is_some(),
                                )
                                .await
                                {
                                    drop(upstream_resp);
                                    return resp;
                                }
                            }
                            None
                        }
                        CacheLookup::Claimed(g) => Some(g),
                        CacheLookup::Miss | CacheLookup::Bypass => None,
                    },
                };

                if let Some(guard) = guard {
                    let rx = state.transcode_cache.spawn_fill(
                        key.clone(),
                        upstream_resp,
                        content_type,
                        guard,
                    );
                    return match wait_inflight(rx).await {
                        InflightState::Ready(entry) => {
                            match serve_cached_entry(
                                &state.transcode_cache,
                                key,
                                entry,
                                &method,
                                &req_headers,
                                injected_proxy_header.is_some(),
                            )
                            .await
                            {
                                Ok(resp) => resp,
                                Err(_) => error_response(StatusCode::BAD_GATEWAY),
                            }
                        }
                        InflightState::Failed
                        | InflightState::PassThrough
                        | InflightState::Pending => error_response(StatusCode::BAD_GATEWAY),
                    };
                }
            }
        }
    }
    // Release any held single-flight slot before streaming a passthrough response so concurrent
    // waiters wake up immediately instead of waiting for our body stream to finish.
    drop(inflight_guard);

    let mut builder = Response::builder().status(status);
    if let Some(headers) = builder.headers_mut() {
        for header_name in FORWARDED_RESPONSE_HEADERS {
            if let Some(value) = upstream_resp.headers().get(header_name) {
                headers.insert(header_name.clone(), value.clone());
            }
        }
        headers.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
        headers.insert(CONTENT_SECURITY_POLICY, PROXY_CSP);
        if injected_proxy_header.is_some() {
            headers.insert(VARY, VARY_AUTH);
        }
        if is_streaming_endpoint(canonical) {
            headers.insert(X_ACCEL_BUFFERING, HeaderValue::from_static("no"));
        }
    }

    let should_verify_mutation = method == Method::GET
        && status.is_success()
        && (submission || matches!(canonical, "star" | "unstar" | "setRating"));

    let body = if method == Method::HEAD {
        Body::empty()
    } else if should_verify_mutation {
        // Subsonic returns HTTP 200 even on auth/validation failures (`status="failed"`).
        // Buffer the small mutation envelope and verify `status == "ok"` before emitting events.
        let body_bytes = match upstream_resp.bytes().await {
            Ok(bytes) => bytes,
            Err(err) => {
                let sanitized = err.without_url();
                tracing::warn!(
                    endpoint = canonical,
                    "Navidrome Subsonic mutation body read failed: {sanitized}"
                );
                return error_response(StatusCode::BAD_GATEWAY);
            }
        };
        if subsonic_body_status_is_ok(&body_bytes) {
            notify_subsonic_mutation(&state, canonical, &query_pairs, authed_user_id).await;
        }
        Body::from(body_bytes)
    } else {
        Body::from_stream(
            upstream_resp
                .bytes_stream()
                .map_err(|err| std::io::Error::other(err.without_url())),
        )
    };

    builder
        .body(body)
        .unwrap_or_else(|_| error_response(StatusCode::INTERNAL_SERVER_ERROR))
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::sync::Arc;

    use axum::{
        body::to_bytes,
        extract::{Path, Query},
        http::{header::CONTENT_LENGTH, Request},
        routing::get,
    };
    use tokio::sync::Mutex;
    use tower::ServiceExt;

    #[derive(Debug, Default)]
    struct RecordedRequest {
        method: String,
        path: String,
        query: Option<String>,
        range: Option<String>,
        if_none_match: Option<String>,
        cookie: Option<String>,
        authorization: Option<String>,
        remote_user: Option<String>,
    }

    #[tokio::test]
    async fn receiver_is_limited_to_one_song_and_a_live_session() {
        for (sso, raw) in [(true, true), (false, true), (false, false)] {
            let (base, recorded) = start_mock_navidrome().await;
            let db = crate::db::test_db::migrated().await;
            let key = Arc::new(crate::secret_key::SecretKey::new("k".repeat(32)));
            let user = crate::models::user::User::create_in(&db, "listener", "pw")
                .await
                .unwrap();
            if !sso {
                let password = crate::crypto::encrypt(&key, "password").unwrap();
                sqlx::query("UPDATE users SET navidrome_token = ? WHERE id = ?")
                    .bind(password)
                    .bind(&user.id)
                    .execute(&db)
                    .await
                    .unwrap();
            }
            let auth = crate::auth::create_token(&key, &user.id, user.credentials_version).unwrap();
            let claims = crate::auth::verify_token(&key, &auth).unwrap();
            let jti = claims.jti.clone();
            let exp = claims.exp;
            let app = router_with_proxy_auth(
                Some(base),
                sso.then(|| "Remote-User".into()),
                db.clone(),
                key.clone(),
            );
            let ticket = cast::issue(claims, "song&u=other".into(), raw);
            assert!(cast::lookup(
                &ticket,
                std::time::Instant::now() + Duration::from_secs(1800)
            )
            .is_none());
            assert!(crate::auth::verify_token(&key, &ticket).is_err());
            let path = format!("/api/cast/stream?ticket={ticket}");
            let send = |method: Method, path: &str| {
                app.clone().oneshot(
                    Request::builder()
                        .method(method)
                        .uri(path)
                        .header("Remote-User", "other")
                        .header("Cookie", "auth_token=fake")
                        .header(RANGE, "bytes=4-7")
                        .body(Body::empty())
                        .unwrap(),
                )
            };
            assert_eq!(
                send(Method::OPTIONS, "/api/cast/stream")
                    .await
                    .unwrap()
                    .status(),
                StatusCode::NO_CONTENT
            );
            for wrong in [
                format!("{path}&id=other"),
                format!("{path}a"),
                "/api/cast/stream".to_owned(),
            ] {
                assert_eq!(
                    send(Method::GET, &wrong).await.unwrap().status(),
                    StatusCode::UNAUTHORIZED
                );
            }
            assert!(recorded.lock().await.is_empty());
            for method in [Method::HEAD, Method::GET] {
                let response = send(method.clone(), &path).await.unwrap();
                if method == Method::HEAD {
                    assert_eq!(response.status(), StatusCode::OK);
                    assert_eq!(response.headers()[CONTENT_LENGTH], "40");
                } else {
                    assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
                    assert_eq!(response.headers()[CONTENT_RANGE], "bytes 4-7/40");
                }
                assert_eq!(response.headers()["access-control-allow-origin"], "*");
                assert_eq!(response.headers()[CACHE_CONTROL], "private, no-store");
                let bytes = to_bytes(response.into_body(), 1024).await.unwrap();
                assert_eq!(
                    bytes.as_ref(),
                    if method == Method::HEAD {
                        &b""[..]
                    } else {
                        &b"0123"[..]
                    }
                );
            }
            crate::models::revoked_session::RevokedSession::revoke_in(&db, &jti, exp as i64, 0)
                .await
                .unwrap();
            assert_eq!(
                send(Method::GET, &path).await.unwrap().status(),
                StatusCode::UNAUTHORIZED
            );
            let log = recorded.lock().await;
            assert_eq!(log.len(), 2);
            for req in log.iter() {
                assert_eq!(req.path, "/rest/stream");
                assert_eq!(req.range.as_deref(), Some("bytes=4-7"));
                let q = req.query.as_ref().unwrap();
                assert!(q.contains("id=song%26u%3Dother"));
                if raw {
                    assert!(q.contains("format=raw"));
                } else {
                    assert!(q.contains("format=mp3") && q.contains("maxBitRate=320"));
                }
                assert!(!q.contains(&ticket) && !q.contains(&auth));
                assert_eq!(req.remote_user.as_deref(), sso.then_some("listener"));
                assert_eq!(q.contains("&t="), !sso);
                assert!(req.cookie.is_none() && req.authorization.is_none());
            }
        }
    }

    async fn start_mock_navidrome() -> (String, Arc<Mutex<Vec<RecordedRequest>>>) {
        let recorded = Arc::new(Mutex::new(Vec::<RecordedRequest>::new()));
        let rec_clone = recorded.clone();

        let mock_audio: &'static [u8] = b"fLaC0123456789abcdefghijklmnopqrstuvwxyz";
        let mock_cover: &'static [u8] = b"\x89PNG\r\n\x1a\nFAKE_COVER_ART_BYTES";

        let app = Router::new()
            .route(
                "/rest/{*endpoint}",
                get({
                    let rec = rec_clone.clone();
                    move |method: Method,
                          Path(endpoint): Path<String>,
                          uri: Uri,
                          headers: HeaderMap,
                          Query(q): Query<Vec<(String, String)>>| {
                        let rec = rec.clone();
                        async move {
                            rec.lock().await.push(RecordedRequest {
                                method: method.to_string(),
                                path: format!("/rest/{endpoint}"),
                                query: uri.query().map(str::to_string),
                                range: headers
                                    .get(RANGE)
                                    .and_then(|v| v.to_str().ok())
                                    .map(str::to_string),
                                if_none_match: headers
                                    .get(IF_NONE_MATCH)
                                    .and_then(|v| v.to_str().ok())
                                    .map(str::to_string),
                                cookie: headers
                                    .get(axum::http::header::COOKIE)
                                    .and_then(|v| v.to_str().ok())
                                    .map(str::to_string),
                                authorization: headers
                                    .get(axum::http::header::AUTHORIZATION)
                                    .and_then(|v| v.to_str().ok())
                                    .map(str::to_string),
                                remote_user: headers
                                    .get("remote-user")
                                    .and_then(|v| v.to_str().ok())
                                    .map(str::to_string),
                            });

                            let canonical = endpoint.strip_suffix(".view").unwrap_or(&endpoint);
                            match canonical {
                                "ping" | "scrobble" | "star" | "unstar" | "setRating" => {
                                    let is_http_err = q
                                        .iter()
                                        .any(|(k, v)| k == "u" && v == "upstream_500");
                                    if is_http_err {
                                        return (
                                            StatusCode::INTERNAL_SERVER_ERROR,
                                            [(CONTENT_TYPE, "text/plain")],
                                            "upstream boom",
                                        )
                                            .into_response();
                                    }
                                    let bad_auth = q.iter().any(|(k, v)| {
                                        (k == "u" && v == "intruder")
                                            || (k == "p" && v == "wrong")
                                            || (k == "t" && v == "invalid")
                                    });
                                    if bad_auth {
                                        return (
                                            StatusCode::OK,
                                            [(CONTENT_TYPE, "application/json")],
                                            r#"{"subsonic-response":{"status":"failed","version":"1.16.1","error":{"code":40,"message":"Wrong username or password"}}}"#,
                                        )
                                            .into_response();
                                    }
                                    (
                                        StatusCode::OK,
                                        [(CONTENT_TYPE, "application/json")],
                                        r#"{"subsonic-response":{"status":"ok","version":"1.16.1"}}"#,
                                    )
                                        .into_response()
                                }
                                "getAlbumList2" => (
                                    StatusCode::OK,
                                    [(CONTENT_TYPE, "application/json")],
                                    r#"{"subsonic-response":{"status":"ok","albumList2":{"album":[{"id":"al-1","name":"Moon Safari"}]}}}"#,
                                )
                                    .into_response(),
                                "stream" | "download" => {
                                    if let Some(range) =
                                        headers.get(RANGE).and_then(|v| v.to_str().ok())
                                    {
                                        if let Some(spec) = range.strip_prefix("bytes=") {
                                            let parts: Vec<&str> = spec.split('-').collect();
                                            let start: usize = parts[0].parse().unwrap_or(0);
                                            let end: usize = parts
                                                .get(1)
                                                .and_then(|s| s.parse().ok())
                                                .unwrap_or(mock_audio.len() - 1)
                                                .min(mock_audio.len() - 1);
                                            let slice = &mock_audio[start..=end];
                                            let content_range = format!(
                                                "bytes {start}-{end}/{}",
                                                mock_audio.len()
                                            );
                                            return Response::builder()
                                                .status(StatusCode::PARTIAL_CONTENT)
                                                .header(CONTENT_TYPE, "audio/flac")
                                                .header(ACCEPT_RANGES, "bytes")
                                                .header(CONTENT_RANGE, content_range)
                                                .header(CONTENT_LENGTH, slice.len().to_string())
                                                .body(if method == Method::HEAD {
                                                    Body::empty()
                                                } else {
                                                    Body::from(slice)
                                                })
                                                .unwrap();
                                        }
                                    }
                                    Response::builder()
                                        .status(StatusCode::OK)
                                        .header(CONTENT_TYPE, "audio/flac")
                                        .header(ACCEPT_RANGES, "bytes")
                                        .header(CONTENT_LENGTH, mock_audio.len().to_string())
                                        .header(
                                            CONTENT_DISPOSITION,
                                            "inline; filename=\"track.flac\"",
                                        )
                                        .body(if method == Method::HEAD {
                                            Body::empty()
                                        } else {
                                            Body::from(mock_audio)
                                        })
                                        .unwrap()
                                }
                                "getCoverArt" => {
                                    if headers.get(IF_NONE_MATCH).and_then(|v| v.to_str().ok())
                                        == Some("\"art-v1\"")
                                    {
                                        return Response::builder()
                                            .status(StatusCode::NOT_MODIFIED)
                                            .header(ETAG, "\"art-v1\"")
                                            .header(CACHE_CONTROL, "public, max-age=31536000")
                                            .body(Body::empty())
                                            .unwrap();
                                    }
                                    Response::builder()
                                        .status(StatusCode::OK)
                                        .header(CONTENT_TYPE, "image/png")
                                        .header(ETAG, "\"art-v1\"")
                                        .header(CACHE_CONTROL, "public, max-age=31536000")
                                        .header(CONTENT_LENGTH, mock_cover.len().to_string())
                                        .body(if method == Method::HEAD {
                                            Body::empty()
                                        } else {
                                            Body::from(mock_cover)
                                        })
                                        .unwrap()
                                }
                                _ => StatusCode::NOT_FOUND.into_response(),
                            }
                        }
                    }
                })
                .head({
                    let rec = rec_clone;
                    move |method: Method,
                          Path(endpoint): Path<String>,
                          uri: Uri,
                          headers: HeaderMap| {
                        let rec = rec.clone();
                        async move {
                            rec.lock().await.push(RecordedRequest {
                                method: method.to_string(),
                                path: format!("/rest/{endpoint}"),
                                query: uri.query().map(str::to_string),
                                range: headers
                                    .get(RANGE)
                                    .and_then(|v| v.to_str().ok())
                                    .map(str::to_string),
                                if_none_match: headers
                                    .get(IF_NONE_MATCH)
                                    .and_then(|v| v.to_str().ok())
                                    .map(str::to_string),
                                cookie: None,
                                authorization: None,
                                remote_user: headers
                                    .get("remote-user")
                                    .and_then(|v| v.to_str().ok())
                                    .map(str::to_string),
                            });
                            Response::builder()
                                .status(StatusCode::OK)
                                .header(CONTENT_TYPE, "audio/flac")
                                .header(ACCEPT_RANGES, "bytes")
                                .header(CONTENT_LENGTH, mock_audio.len().to_string())
                                .body(Body::empty())
                                .unwrap()
                        }
                    }
                }),
            );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        (format!("http://{addr}"), recorded)
    }

    const AUTH_QS: &str = "u=alice&t=deadbeef&s=salt123&v=1.16.1&c=Soulbeet&f=json";

    #[test]
    fn validates_allowed_endpoints_and_rejects_disallowed_or_malformed() {
        for ok in [
            "ping",
            "ping.view",
            "getAlbumList2",
            "getAlbumList2.view",
            "stream",
            "stream.view",
            "download",
            "download.view",
            "getCoverArt",
            "getCoverArt.view",
            "scrobble",
            "star",
            "unstar",
            "setRating",
            "getLyricsBySongId",
            "getLyrics",
            "search3",
        ] {
            assert!(validate_subsonic_endpoint(ok).is_ok(), "expected ok: {ok}");
        }

        for not_found in [
            "startScan",
            "startScan.view",
            "createUser",
            "deleteUser",
            "updateUser",
            "createShare",
            "createPlaylist",
            "deletePlaylist",
            "jukeboxControl",
            "unknownEndpoint",
            "ping.view.view",
        ] {
            assert_eq!(
                validate_subsonic_endpoint(not_found),
                Err(StatusCode::NOT_FOUND),
                "expected 404: {not_found}"
            );
        }

        for bad_req in [
            "",
            "../ping",
            "ping/extra",
            "ping\\extra",
            "foo..bar",
            "ping\n",
            "ping\0",
            "ping?u=a",
            "ping%2Fextra",
        ] {
            assert_eq!(
                validate_subsonic_endpoint(bad_req),
                Err(StatusCode::BAD_REQUEST),
                "expected 400: {bad_req:?}"
            );
        }
    }

    #[tokio::test]
    async fn proxies_allowlisted_json_endpoints_and_strips_soulbeet_cookies() {
        let (base, recorded) = start_mock_navidrome().await;
        let app = router_with_upstream(Some(base));

        let resp = app
            .clone()
            .oneshot(
                Request::get(format!("/api/navidrome-proxy/rest/ping?{AUTH_QS}"))
                    .header("cookie", "auth_token=supersecret")
                    .header("authorization", "Bearer soulbeet-token")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(resp.headers()[CONTENT_TYPE], "application/json");
        assert_eq!(resp.headers()[X_CONTENT_TYPE_OPTIONS], "nosniff");
        assert_eq!(
            resp.headers()[CONTENT_SECURITY_POLICY],
            "default-src 'none'; sandbox"
        );
        assert!(resp.headers().get(X_ACCEL_BUFFERING).is_none());
        let body = to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        assert!(std::str::from_utf8(&body).unwrap().contains("\"status\":\"ok\""));

        let resp2 = app
            .oneshot(
                Request::get(format!(
                    "/api/navidrome-proxy/rest/getAlbumList2.view?{AUTH_QS}&type=recent&size=10"
                ))
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp2.status(), StatusCode::OK);
        let body2 = to_bytes(resp2.into_body(), usize::MAX).await.unwrap();
        assert!(std::str::from_utf8(&body2).unwrap().contains("Moon Safari"));

        let log = recorded.lock().await;
        assert_eq!(log.len(), 2);
        assert_eq!(log[0].path, "/rest/ping");
        assert_eq!(log[0].cookie, None);
        assert_eq!(log[0].authorization, None);
        assert_eq!(log[1].path, "/rest/getAlbumList2.view");
        assert!(log[1].query.as_deref().unwrap().contains("type=recent"));
    }

    #[tokio::test]
    async fn proxies_range_stream_with_206_headers_exact_bytes_and_no_accel_buffering() {
        let (base, recorded) = start_mock_navidrome().await;
        let app = router_with_upstream(Some(base));

        let resp = app
            .oneshot(
                Request::get(format!(
                    "/api/navidrome-proxy/rest/stream.view?id=song-1&{AUTH_QS}"
                ))
                .header(RANGE, "bytes=4-13")
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(resp.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(resp.headers()[CONTENT_TYPE], "audio/flac");
        assert_eq!(resp.headers()[ACCEPT_RANGES], "bytes");
        assert_eq!(resp.headers()[CONTENT_RANGE], "bytes 4-13/40");
        assert_eq!(resp.headers()[CONTENT_LENGTH], "10");
        assert_eq!(resp.headers()[X_CONTENT_TYPE_OPTIONS], "nosniff");
        assert_eq!(
            resp.headers()[CONTENT_SECURITY_POLICY],
            "default-src 'none'; sandbox"
        );
        assert_eq!(resp.headers()[X_ACCEL_BUFFERING], "no");

        let body = to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        assert_eq!(&body[..], b"0123456789");

        let log = recorded.lock().await;
        assert_eq!(log.len(), 1);
        assert_eq!(log[0].range.as_deref(), Some("bytes=4-13"));
    }

    #[tokio::test]
    async fn supports_head_requests_without_body() {
        let (base, recorded) = start_mock_navidrome().await;
        let app = router_with_upstream(Some(base));

        let resp = app
            .oneshot(
                Request::head(format!(
                    "/api/navidrome-proxy/rest/stream.view?id=song-1&{AUTH_QS}"
                ))
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(resp.headers()[CONTENT_TYPE], "audio/flac");
        assert_eq!(resp.headers()[ACCEPT_RANGES], "bytes");
        assert_eq!(resp.headers()[CONTENT_LENGTH], "40");
        assert_eq!(resp.headers()[X_ACCEL_BUFFERING], "no");

        let body = to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        assert!(body.is_empty());

        let log = recorded.lock().await;
        assert_eq!(log.len(), 1);
        assert_eq!(log[0].method, "HEAD");
    }

    #[tokio::test]
    async fn preserves_cover_art_etag_cache_control_and_conditional_304() {
        let (base, recorded) = start_mock_navidrome().await;
        let app = router_with_upstream(Some(base));

        let resp = app
            .clone()
            .oneshot(
                Request::get(format!(
                    "/api/navidrome-proxy/rest/getCoverArt.view?id=al-1&size=300&{AUTH_QS}"
                ))
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(resp.headers()[CONTENT_TYPE], "image/png");
        assert_eq!(resp.headers()[ETAG], "\"art-v1\"");
        assert_eq!(resp.headers()[CACHE_CONTROL], "public, max-age=31536000");
        assert_eq!(resp.headers()[X_CONTENT_TYPE_OPTIONS], "nosniff");
        assert_eq!(
            resp.headers()[CONTENT_SECURITY_POLICY],
            "default-src 'none'; sandbox"
        );
        assert!(resp.headers().get(X_ACCEL_BUFFERING).is_none());
        let body = to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        assert!(body.starts_with(b"\x89PNG"));

        let not_mod = app
            .oneshot(
                Request::get(format!(
                    "/api/navidrome-proxy/rest/getCoverArt?id=al-1&size=300&{AUTH_QS}"
                ))
                .header(IF_NONE_MATCH, "\"art-v1\"")
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(not_mod.status(), StatusCode::NOT_MODIFIED);
        assert_eq!(not_mod.headers()[ETAG], "\"art-v1\"");
        assert_eq!(not_mod.headers()[CACHE_CONTROL], "public, max-age=31536000");

        let log = recorded.lock().await;
        assert_eq!(log.len(), 2);
        assert_eq!(log[0].if_none_match, None);
        assert_eq!(log[1].if_none_match.as_deref(), Some("\"art-v1\""));
    }

    #[tokio::test]
    async fn rejects_disallowed_endpoints_and_traversal_attempts() {
        let (base, recorded) = start_mock_navidrome().await;
        let app = router_with_upstream(Some(base));

        for (path, expected) in [
            (
                format!("/api/navidrome-proxy/rest/startScan?{AUTH_QS}"),
                StatusCode::NOT_FOUND,
            ),
            (
                format!("/api/navidrome-proxy/rest/createUser.view?{AUTH_QS}"),
                StatusCode::NOT_FOUND,
            ),
            (
                format!("/api/navidrome-proxy/rest/unknown?{AUTH_QS}"),
                StatusCode::NOT_FOUND,
            ),
            (
                format!("/api/navidrome-proxy/rest/foo/bar?{AUTH_QS}"),
                StatusCode::BAD_REQUEST,
            ),
            (
                format!("/api/navidrome-proxy/rest/..%2Fadmin?{AUTH_QS}"),
                StatusCode::BAD_REQUEST,
            ),
            (
                format!("/api/navidrome-proxy/rest/stream%2Eview?{AUTH_QS}"),
                StatusCode::BAD_REQUEST,
            ),
            (
                format!("/api/navidrome-proxy/rest/%70ing?{AUTH_QS}"),
                StatusCode::BAD_REQUEST,
            ),
        ] {
            let resp = app
                .clone()
                .oneshot(Request::get(&path).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(resp.status(), expected, "path={path}");
        }

        // Upstream Navidrome must never be contacted for rejected requests.
        assert!(recorded.lock().await.is_empty());
    }

    #[tokio::test]
    async fn rejects_missing_subsonic_auth_with_401() {
        let (base, recorded) = start_mock_navidrome().await;
        let app = router_with_upstream(Some(base));

        for qs in [
            "",
            "u=alice",
            "u=alice&t=deadbeef",
            "u=alice&s=salt123",
            "t=deadbeef&s=salt123",
            "u=&t=deadbeef&s=salt123",
            "u=alice&p=",
        ] {
            let resp = app
                .clone()
                .oneshot(
                    Request::get(format!("/api/navidrome-proxy/rest/ping?{qs}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::UNAUTHORIZED, "qs={qs}");
        }

        // Legacy `u` + `p` auth is accepted.
        let legacy_ok = app
            .oneshot(
                Request::get("/api/navidrome-proxy/rest/ping?u=alice&p=enc:deadbeef&v=1.16.1&c=Soulbeet&f=json")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(legacy_ok.status(), StatusCode::OK);
        assert_eq!(recorded.lock().await.len(), 1);
    }

    #[tokio::test]
    async fn returns_503_when_navidrome_url_is_unset() {
        let app = router_with_upstream(None);
        let resp = app
            .oneshot(
                Request::get(format!("/api/navidrome-proxy/rest/ping?{AUTH_QS}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
    }

    #[tokio::test]
    async fn scrobble_rejects_unauthenticated_discovery_request_with_401() {
        let (base, recorded) = start_mock_navidrome().await;
        let app = router_with_discovery_ids(Some(base), HashSet::from(["disc-1".into()]));

        let resp = app
            .oneshot(
                Request::get("/api/navidrome-proxy/rest/scrobble?id=disc-1&submission=true&f=json")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
        assert!(recorded.lock().await.is_empty());
    }

    #[tokio::test]
    async fn scrobble_short_circuits_all_discovery_ids_in_json_and_xml_after_ping_auth() {
        let (base, recorded) = start_mock_navidrome().await;
        let app = router_with_discovery_ids(
            Some(base),
            HashSet::from(["disc-1".into(), "disc-2".into()]),
        );

        // submission=true (permanent scrobble) with f=json
        let json_resp = app
            .clone()
            .oneshot(
                Request::get(format!(
                    "/api/navidrome-proxy/rest/scrobble?id=disc-1&id=disc-2&time=1000&time=2000&submission=true&{AUTH_QS}"
                ))
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(json_resp.status(), StatusCode::OK);
        assert_eq!(json_resp.headers()[CONTENT_TYPE], "application/json");
        assert_eq!(json_resp.headers()[CACHE_CONTROL], "no-store");
        assert_eq!(json_resp.headers()[X_CONTENT_TYPE_OPTIONS], "nosniff");
        let body = to_bytes(json_resp.into_body(), usize::MAX).await.unwrap();
        assert_eq!(std::str::from_utf8(&body).unwrap(), SCROBBLE_OK_JSON);

        // submission=false (NowPlaying) with .view and f=xml
        let xml_resp = app
            .clone()
            .oneshot(
                Request::get(
                    "/api/navidrome-proxy/rest/scrobble.view?id=disc-1&submission=false&u=alice&t=deadbeef&s=salt123&v=1.16.1&c=Soulbeet&f=xml",
                )
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(xml_resp.status(), StatusCode::OK);
        assert_eq!(xml_resp.headers()[CONTENT_TYPE], "application/xml");
        let xml_body = to_bytes(xml_resp.into_body(), usize::MAX).await.unwrap();
        assert_eq!(std::str::from_utf8(&xml_body).unwrap(), SCROBBLE_OK_XML);

        // Omitted f defaults to XML
        let default_xml_resp = app
            .oneshot(
                Request::get(
                    "/api/navidrome-proxy/rest/scrobble?id=disc-2&u=alice&t=deadbeef&s=salt123&v=1.16.1&c=Soulbeet",
                )
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(default_xml_resp.status(), StatusCode::OK);
        assert_eq!(default_xml_resp.headers()[CONTENT_TYPE], "application/xml");
        let default_xml_body = to_bytes(default_xml_resp.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(
            std::str::from_utf8(&default_xml_body).unwrap(),
            SCROBBLE_OK_XML
        );

        // Valid credentials must verify via /rest/ping and NEVER hit /rest/scrobble.
        let log = recorded.lock().await;
        assert_eq!(log.len(), 3);
        assert!(log.iter().all(|r| r.path == "/rest/ping"));
        assert!(log
            .iter()
            .all(|r| r.query.as_deref().unwrap_or("").contains("f=json")));
    }

    #[tokio::test]
    async fn scrobble_strips_only_discovery_ids_and_paired_times_in_mixed_batches() {
        let (base, recorded) = start_mock_navidrome().await;
        let app = router_with_discovery_ids(
            Some(base),
            HashSet::from(["disc-1".into(), "disc-2".into()]),
        );

        // Interleaved id/time pairs: disc-1 (1000), lib-1 (2000), disc-2 (3000), lib-2 (4000)
        let resp = app
            .clone()
            .oneshot(
                Request::get(format!(
                    "/api/navidrome-proxy/rest/scrobble?id=disc-1&time=1000&id=lib-1&time=2000&id=disc-2&time=3000&id=lib-2&time=4000&submission=true&{AUTH_QS}"
                ))
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        // Grouped id...&time... pairs: disc-1, lib-3 with times 5000, 6000
        let resp2 = app
            .oneshot(
                Request::get(format!(
                    "/api/navidrome-proxy/rest/scrobble?id=disc-1&id=lib-3&time=5000&time=6000&submission=true&{AUTH_QS}"
                ))
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp2.status(), StatusCode::OK);

        let log = recorded.lock().await;
        assert_eq!(log.len(), 2);

        let pairs1: Vec<(String, String)> = url::form_urlencoded::parse(
            log[0].query.as_deref().unwrap_or("").as_bytes(),
        )
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
        let ids1: Vec<&str> = pairs1
            .iter()
            .filter(|(k, _)| k == "id")
            .map(|(_, v)| v.as_str())
            .collect();
        let times1: Vec<&str> = pairs1
            .iter()
            .filter(|(k, _)| k == "time")
            .map(|(_, v)| v.as_str())
            .collect();
        assert_eq!(ids1, ["lib-1", "lib-2"]);
        assert_eq!(times1, ["2000", "4000"]);

        let pairs2: Vec<(String, String)> = url::form_urlencoded::parse(
            log[1].query.as_deref().unwrap_or("").as_bytes(),
        )
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
        let ids2: Vec<&str> = pairs2
            .iter()
            .filter(|(k, _)| k == "id")
            .map(|(_, v)| v.as_str())
            .collect();
        let times2: Vec<&str> = pairs2
            .iter()
            .filter(|(k, _)| k == "time")
            .map(|(_, v)| v.as_str())
            .collect();
        assert_eq!(ids2, ["lib-3"]);
        assert_eq!(times2, ["6000"]);
    }

    #[tokio::test]
    async fn scrobble_forwards_owned_library_tracks_unchanged() {
        let (base, recorded) = start_mock_navidrome().await;
        let app = router_with_discovery_ids(Some(base), HashSet::from(["disc-1".into()]));

        let resp = app
            .oneshot(
                Request::get(format!(
                    "/api/navidrome-proxy/rest/scrobble?id=lib-1&time=12345&submission=true&{AUTH_QS}"
                ))
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let log = recorded.lock().await;
        assert_eq!(log.len(), 1);
        assert!(log[0].query.as_deref().unwrap().contains("id=lib-1"));
        assert!(log[0].query.as_deref().unwrap().contains("time=12345"));
    }

    #[tokio::test]
    async fn scrobble_checks_sqlite_discovery_tracks_blocking_non_promoted_and_allowing_promoted() {
        let db = crate::db::test_db::migrated().await;
        let folder_id = crate::core::folder_of(&db, "alice").await;
        for (id, song_id, status) in [
            ("dt-pending", "s-pending", "Pending"),
            ("dt-promoting", "s-promoting", "Promoting"),
            ("dt-removing", "s-removing", "Removing"),
            ("dt-removed", "s-removed", "Removed"),
            ("dt-expired", "s-expired", "Expired"),
            ("dt-promoted", "s-promoted", "Promoted"),
        ] {
            sqlx::query(
                "INSERT INTO discovery_tracks \
                    (id, song_id, title, artist, album, path, folder_id, profile, status) \
                 VALUES (?, ?, 'Title', 'Artist', 'Album', '/music/alice/01.flac', ?, 'Balanced', ?)",
            )
            .bind(id)
            .bind(song_id)
            .bind(&folder_id)
            .bind(status)
            .execute(&db)
            .await
            .unwrap();
        }

        let (base, recorded) = start_mock_navidrome().await;
        let app = router_with_db(Some(base), db);

        for blocked in [
            "s-pending",
            "s-promoting",
            "s-removing",
            "s-removed",
            "s-expired",
        ] {
            let resp = app
                .clone()
                .oneshot(
                    Request::get(format!(
                        "/api/navidrome-proxy/rest/scrobble?id={blocked}&submission=true&{AUTH_QS}"
                    ))
                    .body(Body::empty())
                    .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::OK, "blocked={blocked}");
        }
        {
            let log = recorded.lock().await;
            assert_eq!(log.len(), 5);
            assert!(
                log.iter().all(|r| r.path == "/rest/ping"),
                "non-promoted discovery tracks must only hit /rest/ping for auth, never /rest/scrobble"
            );
        }

        // Promoted track MUST forward upstream to /rest/scrobble.
        let promoted_resp = app
            .oneshot(
                Request::get(format!(
                    "/api/navidrome-proxy/rest/scrobble?id=s-promoted&submission=true&{AUTH_QS}"
                ))
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(promoted_resp.status(), StatusCode::OK);
        let log = recorded.lock().await;
        assert_eq!(log.len(), 6);
        assert_eq!(log[5].path, "/rest/scrobble");
        assert!(log[5].query.as_deref().unwrap().contains("id=s-promoted"));
    }

    #[tokio::test]
    async fn scrobble_returns_retryable_error_when_classification_fails() {
        let (base, recorded) = start_mock_navidrome().await;
        let app = router_with_failing_discovery_lookup(Some(base));

        let resp = app
            .oneshot(
                Request::get(format!(
                    "/api/navidrome-proxy/rest/scrobble?id=lib-1&submission=true&{AUTH_QS}"
                ))
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert!(recorded.lock().await.is_empty());
    }

    async fn proxy_scrobble(app: &Router, query: &str) -> Response {
        app.clone()
            .oneshot(
                Request::get(format!("/api/navidrome-proxy/rest/scrobble?{query}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap()
    }

    async fn preview_consent(db: &sqlx::SqlitePool, user: &str, enabled: bool, generation: i64) {
        sqlx::query(
            "INSERT INTO user_settings (user_id, scrobble_discovery_previews, scrobble_discovery_generation) \
             VALUES (?1, ?2, ?3) ON CONFLICT(user_id) DO UPDATE SET \
             scrobble_discovery_previews = ?2, scrobble_discovery_generation = ?3",
        )
        .bind(user)
        .bind(enabled)
        .bind(generation)
        .execute(db)
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn scrobble_rejects_ambiguous_credentials_flags_and_unpaired_times() {
        let (base, recorded) = start_mock_navidrome().await;
        let app = router_with_discovery_ids(Some(base), HashSet::from(["preview".into()]));
        for extra in [
            "submission=",
            "submission=%20",
            "submission=yes",
            "submission=true&submission=1",
            "submission=off&Submission=on",
            "u=bob",
            "u=alice",
            "U=alice",
            "u=",
            "t=invalid",
            "s=other",
            "p=wrong",
            "jwt=other",
            "apiKey=other",
            "id=library&time=100",
            "id=",
        ] {
            let resp = proxy_scrobble(&app, &format!("id=preview&{AUTH_QS}&{extra}")).await;
            assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "{extra}");
        }
        assert!(recorded.lock().await.is_empty());
    }

    #[tokio::test]
    async fn scrobble_checks_missing_ids_once_per_batch_and_keeps_verified_library_plays() {
        use crate::core::delete_guard::test_support::Library;
        use crate::test_navidrome::{song_requests, subsonic_failed, NavidromeStub};

        let lib = Library::new().await;
        let root = lib.root.join("music");
        let file = "alice/Discovery/Balanced/preview.flac";
        lib.write(file, b"audio");
        lib.pending_track("row", "alice-music", "Balanced", &root.join(file), None)
            .await;
        let song = |id: &str, path: &str| {
            serde_json::json!({
                "id": id, "title": "Title", "artist": "Artist", "albumArtist": "Artist",
                "album": "Album", "path": path, "size": 5, "duration": 200.0,
                "libraryId": 1, "libraryPath": root, "missing": false,
                "updatedAt": "2026-01-01T12:00:00Z"
            })
        };
        let stub = NavidromeStub::start();
        let songs = serde_json::json!([song("s1", "alice/A/x.flac"), song("new", file)]);
        stub.answer("/api/song", &[&songs.to_string()]);
        stub.answer_when(
            "/rest/ping",
            "t=invalid",
            200,
            &subsonic_failed(40, "Denied"),
        );
        let app = router_with_state(ProxyState {
            upstream: fixed_upstream(Some(stub.url.clone())),
            discovery: DiscoverySongLookup::WithNative(lib.db.clone(), stub.client()),
            transcode_cache: Arc::new(TranscodeCache::new()),
        });

        let denied = proxy_scrobble(&app, "id=new&u=alice&t=invalid&s=salt&v=1.16.1&c=app").await;
        let body = to_bytes(denied.into_body(), usize::MAX).await.unwrap();
        assert!(!subsonic_body_status_is_ok(&body));
        assert_eq!(stub.asked(), ["/rest/ping"]);

        let batch = format!("id=new&id=s1&time=100&time=200&{AUTH_QS}");
        for (i, (enabled, submission)) in [(false, true), (true, false), (true, true)]
            .into_iter()
            .enumerate()
        {
            preview_consent(&lib.db, "alice", enabled, 1).await;
            let resp = proxy_scrobble(&app, &format!("{batch}&submission={submission}")).await;
            assert_eq!(resp.status(), StatusCode::OK);
            assert_eq!(song_requests(&stub).len(), i + 1);
            let log = stub.asked_with_queries();
            let forwarded = log.last().unwrap();
            assert!(forwarded.starts_with("/rest/scrobble?"));
            assert!(forwarded.contains("id=s1") && forwarded.contains("time=200"));
            assert_eq!(forwarded.contains("id=new"), enabled && submission);
            assert_eq!(forwarded.contains("time=100"), enabled && submission);
        }

        stub.answer("/api/song", &["[]"]);
        let before = stub.asked().len();
        let retry = proxy_scrobble(&app, &batch).await;
        assert_eq!(retry.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(&stub.asked()[before..], ["/rest/ping", "/api/song"]);
        let row = DiscoveryTrackRow::get_by_id_in(&lib.db, "row")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.song_id, None);

        DiscoveryTrackRow::update_song_id_in(&lib.db, "row", "new")
            .await
            .unwrap();
        let before = stub.asked().len();
        assert_eq!(proxy_scrobble(&app, &batch).await.status(), StatusCode::OK);
        assert_eq!(&stub.asked()[before..], ["/rest/scrobble"]);
    }

    #[tokio::test]
    async fn scrobble_applies_current_consent_only_to_permanent_pending_plays() {
        let db = crate::db::test_db::migrated().await;
        let name = "preview_listener";
        let uid = crate::auth::UserId::new(name);
        let folder = crate::core::folder_of(&db, name).await;
        for status in [
            "Pending",
            "Removing",
            "Removed",
            "Promoting",
            "Expired",
            "Promoted",
        ] {
            sqlx::query(
                "INSERT INTO discovery_tracks (id, song_id, title, artist, album, path, folder_id, profile, status) \
                 VALUES (?1, ?1, 'Title', 'Artist', 'Album', ?1, ?2, 'Balanced', ?1)",
            )
            .bind(status)
            .bind(&folder)
            .execute(&db)
            .await
            .unwrap();
        }
        let (base, recorded) = start_mock_navidrome().await;
        let app = router_with_db(Some(base), db.clone());
        let auth = "u=Preview_Listener&p=ok&v=1.16.1&c=app";
        preview_consent(&db, name, true, 1).await;

        for (flag, permanent) in [
            ("", true),
            ("&submission=TrUe", true),
            ("&submission=ON", true),
            ("&submission=1", true),
            ("&submission=FaLSe", false),
            ("&submission=oFf", false),
            ("&submission=0", false),
        ] {
            let before = crate::events::current_revisions(&uid);
            let resp = proxy_scrobble(
                &app,
                &format!(
                    "{auth}{flag}&id=Pending&time=10&id=Removing&time=20&id=Removed&time=30\
                     &id=Promoting&time=40&id=Expired&time=50&id=Promoted&time=60&id=Library&time=70"
                ),
            )
            .await;
            assert_eq!(resp.status(), StatusCode::OK);
            let after = crate::events::current_revisions(&uid);
            assert_eq!(after.curation, before.curation + u64::from(permanent));
            assert_eq!(after.mixes, before.mixes + u64::from(permanent));
            let mut log = recorded.lock().await;
            assert_eq!(log.len(), 1);
            let sent = log.pop().unwrap();
            assert_eq!(sent.path, "/rest/scrobble");
            let pending = if permanent { "&id=Pending&time=10" } else { "" };
            assert_eq!(
                sent.query.unwrap(),
                format!("{auth}{flag}{pending}&id=Promoted&time=60&id=Library&time=70")
            );
        }

        let before = crate::events::current_revisions(&uid);
        let denied = proxy_scrobble(
            &app,
            "id=Pending&u=preview_listener&p=wrong&v=1.16.1&c=app&f=json",
        )
        .await;
        let body = to_bytes(denied.into_body(), usize::MAX).await.unwrap();
        assert!(std::str::from_utf8(&body).unwrap().contains("\"code\":40"));
        assert_eq!(
            crate::events::current_revisions(&uid).curation,
            before.curation
        );
        assert_eq!(recorded.lock().await.pop().unwrap().path, "/rest/scrobble");

        for (enabled, generation) in [(false, 2), (true, 0)] {
            preview_consent(&db, name, enabled, generation).await;
            let resp = proxy_scrobble(&app, &format!("{auth}&id=Pending&f=xml")).await;
            assert_eq!(resp.headers()[CONTENT_TYPE], "application/xml");
            assert_eq!(recorded.lock().await.pop().unwrap().path, "/rest/ping");
        }
    }

    #[tokio::test]
    async fn scrobble_requires_unique_account_or_pinned_session_for_preview_consent() {
        let db = crate::db::test_db::colliding(&["listener", "Listener"]).await;
        for (id, status, enabled) in [
            ("id-listener", "Pending", true),
            ("id-Listener", "Promoted", false),
        ] {
            sqlx::query("INSERT INTO folders (id, user_id, name, path) VALUES (?1, ?1, 'f', ?1)")
                .bind(id)
                .execute(&db)
                .await
                .unwrap();
            sqlx::query(
                "INSERT INTO discovery_tracks (id, song_id, title, artist, album, path, folder_id, profile, status) \
                 VALUES (?1, 'preview', 'Title', 'Artist', 'Album', ?1, ?1, 'Balanced', ?2)",
            )
            .bind(id)
            .bind(status)
            .execute(&db)
            .await
            .unwrap();
            preview_consent(&db, id, enabled, 1).await;
        }
        let (base, recorded) = start_mock_navidrome().await;
        let key = Arc::new(crate::secret_key::SecretKey::new("k".repeat(32)));
        let token = crate::auth::create_token(&key, "id-listener", 0).unwrap();
        let app = router_with_proxy_auth(Some(base), Some("Remote-User".into()), db, key);
        for user in ["listener", "LISTENER", "missing"] {
            let resp =
                proxy_scrobble(&app, &format!("id=preview&u={user}&p=ok&v=1.16.1&c=app")).await;
            assert_eq!(resp.status(), StatusCode::OK);
            assert_eq!(recorded.lock().await.pop().unwrap().path, "/rest/ping");
        }
        for (extra, expected) in [
            ("&u=Listener", StatusCode::FORBIDDEN),
            ("&u=listener&u=listener", StatusCode::BAD_REQUEST),
            ("", StatusCode::OK),
        ] {
            let resp = app
                .clone()
                .oneshot(
                    Request::get(format!(
                        "/api/navidrome-proxy/rest/scrobble?id=preview&v=1.16.1&c=app{extra}"
                    ))
                    .header("authorization", format!("Bearer {token}"))
                    .body(Body::empty())
                    .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(resp.status(), expected);
        }
        let log = recorded.lock().await;
        assert_eq!(log.len(), 1);
        assert_eq!(log[0].path, "/rest/scrobble");
        assert_eq!(log[0].remote_user.as_deref(), Some("listener"));
    }

    #[tokio::test]
    async fn scrobble_rejects_bogus_credentials_on_discovery_id_without_oracle_leak() {
        let (base, recorded) = start_mock_navidrome().await;
        let app = router_with_discovery_ids(Some(base), HashSet::from(["disc-1".into()]));

        // Bogus password on a discovery song_id must return Navidrome's error code 40, not synthetic ok.
        let bad_pass = app
            .clone()
            .oneshot(
                Request::get(
                    "/api/navidrome-proxy/rest/scrobble?id=disc-1&submission=true&u=intruder&p=wrong&v=1.16.1&c=Soulbeet&f=json",
                )
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad_pass.status(), StatusCode::OK);
        let body = to_bytes(bad_pass.into_body(), usize::MAX).await.unwrap();
        let body_str = std::str::from_utf8(&body).unwrap();
        assert!(
            body_str.contains("\"status\":\"failed\"") && body_str.contains("\"code\":40"),
            "expected Navidrome auth error 40, got: {body_str}"
        );

        // Bogus token on a discovery song_id also returns Navidrome's error code 40.
        let bad_token = app
            .clone()
            .oneshot(
                Request::get(
                    "/api/navidrome-proxy/rest/scrobble?id=disc-1&submission=true&u=alice&t=invalid&s=salt123&v=1.16.1&c=Soulbeet&f=json",
                )
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();
        let body2 = to_bytes(bad_token.into_body(), usize::MAX).await.unwrap();
        let body2_str = std::str::from_utf8(&body2).unwrap();
        assert!(
            body2_str.contains("\"status\":\"failed\"") && body2_str.contains("\"code\":40"),
            "expected Navidrome auth error 40, got: {body2_str}"
        );

        // Upstream HTTP 500 on /rest/ping propagates HTTP 500 rather than synthetic ok.
        let http_err = app
            .oneshot(
                Request::get(
                    "/api/navidrome-proxy/rest/scrobble?id=disc-1&submission=true&u=upstream_500&p=ok&v=1.16.1&c=Soulbeet&f=json",
                )
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(http_err.status(), StatusCode::INTERNAL_SERVER_ERROR);

        // Every auth verification hit /rest/ping and NEVER /rest/scrobble.
        let log = recorded.lock().await;
        assert_eq!(log.len(), 3);
        assert!(log.iter().all(|r| r.path == "/rest/ping"));
    }

    #[tokio::test]
    async fn scrobble_short_circuit_supports_jsonp_and_guards_invalid_callback() {
        let (base, recorded) = start_mock_navidrome().await;
        let app = router_with_discovery_ids(Some(base), HashSet::from(["disc-1".into()]));

        let jsonp_resp = app
            .clone()
            .oneshot(
                Request::get(
                    "/api/navidrome-proxy/rest/scrobble?id=disc-1&submission=true&u=alice&t=deadbeef&s=salt123&v=1.16.1&c=Soulbeet&f=jsonp&callback=myApp.cb_1$",
                )
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(jsonp_resp.status(), StatusCode::OK);
        assert_eq!(
            jsonp_resp.headers()[CONTENT_TYPE],
            "application/javascript; charset=utf-8"
        );
        let body = to_bytes(jsonp_resp.into_body(), usize::MAX).await.unwrap();
        assert_eq!(
            std::str::from_utf8(&body).unwrap(),
            format!("myApp.cb_1$({SCROBBLE_OK_JSON});")
        );

        // Malicious callback characters must NOT be echoed into executable JavaScript.
        let bad_cb_resp = app
            .oneshot(
                Request::get(
                    "/api/navidrome-proxy/rest/scrobble?id=disc-1&submission=true&u=alice&t=deadbeef&s=salt123&v=1.16.1&c=Soulbeet&f=jsonp&callback=cb()%3Balert(1)",
                )
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad_cb_resp.status(), StatusCode::OK);
        assert_eq!(bad_cb_resp.headers()[CONTENT_TYPE], "application/json");
        let bad_cb_body = to_bytes(bad_cb_resp.into_body(), usize::MAX).await.unwrap();
        assert_eq!(std::str::from_utf8(&bad_cb_body).unwrap(), SCROBBLE_OK_JSON);

        let log = recorded.lock().await;
        assert_eq!(log.len(), 2);
        assert!(log.iter().all(|r| r.path == "/rest/ping"));
    }

    #[tokio::test]
    async fn scrobble_allows_repromoted_song_id_and_scopes_lookup_by_subsonic_user() {
        let db = crate::db::test_db::migrated().await;
        let alice_folder = crate::core::folder_of(&db, "alice").await;
        let bob_folder = crate::core::folder_of(&db, "bob").await;
        preview_consent(&db, "alice", true, 1).await;

        // s-repromoted has BOTH an old Expired row and a newer Promoted row for alice -> MUST NOT be suppressed.
        for (id, song_id, folder_id, status) in [
            ("dt-old-exp", "s-repromoted", alice_folder.as_str(), "Expired"),
            ("dt-new-pro", "s-repromoted", alice_folder.as_str(), "Promoted"),
            ("dt-bob-pend", "s-bob-only", bob_folder.as_str(), "Pending"),
        ] {
            sqlx::query(
                "INSERT INTO discovery_tracks \
                    (id, song_id, title, artist, album, path, folder_id, profile, status) \
                 VALUES (?, ?, 'Title', 'Artist', 'Album', '/music/01.flac', ?, 'Balanced', ?)",
            )
            .bind(id)
            .bind(song_id)
            .bind(folder_id)
            .bind(status)
            .execute(&db)
            .await
            .unwrap();
        }

        let (base, recorded) = start_mock_navidrome().await;
        let app = router_with_db(Some(base), db);

        // 1. Re-promoted song_id (old Expired + newer Promoted) must forward to /rest/scrobble.
        let r1 = app
            .clone()
            .oneshot(
                Request::get(format!(
                    "/api/navidrome-proxy/rest/scrobble?id=s-repromoted&submission=true&{AUTH_QS}"
                ))
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r1.status(), StatusCode::OK);

        // 2. alice scrobbling s-bob-only (pending only in bob's folder) must forward to /rest/scrobble.
        let r2 = app
            .clone()
            .oneshot(
                Request::get(format!(
                    "/api/navidrome-proxy/rest/scrobble?id=s-bob-only&submission=true&{AUTH_QS}"
                ))
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r2.status(), StatusCode::OK);

        // 3. bob scrobbling s-bob-only MUST be suppressed (hits /rest/ping, never /rest/scrobble).
        let r3 = app
            .oneshot(
                Request::get(
                    "/api/navidrome-proxy/rest/scrobble?id=s-bob-only&submission=true&u=bob&t=deadbeef&s=salt123&v=1.16.1&c=Soulbeet&f=json",
                )
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r3.status(), StatusCode::OK);

        let log = recorded.lock().await;
        assert_eq!(log.len(), 3);
        assert_eq!(log[0].path, "/rest/scrobble");
        assert!(log[0].query.as_deref().unwrap().contains("id=s-repromoted"));
        assert_eq!(log[1].path, "/rest/scrobble");
        assert!(log[1].query.as_deref().unwrap().contains("id=s-bob-only"));
        assert_eq!(log[2].path, "/rest/ping");
    }

    #[tokio::test]
    async fn proxy_user_header_allows_authenticated_passwordless_user_and_blocks_spoofing() {
        let (base, recorded) = start_mock_navidrome().await;
        let db = crate::db::test_db::migrated().await;
        let alice = crate::models::user::User::create_in(&db, "alice", "pw")
            .await
            .unwrap();
        let key = Arc::new(crate::secret_key::SecretKey::new("k".repeat(32)));
        let token = crate::auth::create_token(&key, &alice.id, alice.credentials_version).unwrap();

        let app = router_with_proxy_auth(
            Some(base),
            Some("Remote-User".to_string()),
            db.clone(),
            key.clone(),
        );

        // Authenticated via auth_token cookie with empty t/s and spoofed inbound Remote-User header.
        let resp_cookie = app
            .clone()
            .oneshot(
                Request::get(
                    "/api/navidrome-proxy/rest/stream.view?id=song-1&u=alice&t=&s=&v=1.16.1&c=Soulbeet",
                )
                .header("cookie", format!("auth_token={token}"))
                .header("Remote-User", "admin")
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp_cookie.status(), StatusCode::OK);
        assert_eq!(resp_cookie.headers()[VARY], "Cookie, Authorization");

        // Authenticated via Bearer token with omitted u/t/s.
        let resp_bearer = app
            .clone()
            .oneshot(
                Request::get("/api/navidrome-proxy/rest/ping?v=1.16.1&c=Soulbeet&f=json")
                    .header("authorization", format!("Bearer {token}"))
                    .header("Remote-User", "evil")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp_bearer.status(), StatusCode::OK);

        // Spoofing another user via ?u=admin (or duplicate u=alice&u=admin) is rejected with 403.
        for spoof_uri in [
            "/api/navidrome-proxy/rest/ping?u=admin&v=1.16.1&c=Soulbeet&f=json",
            "/api/navidrome-proxy/rest/ping?u=alice&u=admin&v=1.16.1&c=Soulbeet&f=json",
        ] {
            let spoof_resp = app
                .clone()
                .oneshot(
                    Request::get(spoof_uri)
                        .header("cookie", format!("auth_token={token}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(spoof_resp.status(), StatusCode::FORBIDDEN, "uri={spoof_uri}");
        }

        // Only the 2 legitimate authenticated requests reached upstream, both pinned to alice.
        let log = recorded.lock().await;
        assert_eq!(log.len(), 2);
        assert_eq!(log[0].remote_user.as_deref(), Some("alice"));
        assert_eq!(log[0].cookie, None);
        assert_eq!(log[0].authorization, None);
        let q0 = log[0].query.as_deref().unwrap();
        assert!(q0.contains("u=alice"), "{q0}");
        assert!(!q0.contains("t=") && !q0.contains("s="), "{q0}");

        assert_eq!(log[1].remote_user.as_deref(), Some("alice"));
        assert_eq!(log[1].cookie, None);
        assert_eq!(log[1].authorization, None);
        assert!(log[1].query.as_deref().unwrap().contains("u=alice"));
    }

    #[tokio::test]
    async fn proxy_user_header_rejects_unauthenticated_and_keeps_password_mode_unchanged() {
        let (base, recorded) = start_mock_navidrome().await;
        let db = crate::db::test_db::migrated().await;
        let key = Arc::new(crate::secret_key::SecretKey::new("k".repeat(32)));

        let app = router_with_proxy_auth(
            Some(base),
            Some("Remote-User".to_string()),
            db,
            key,
        );

        // Unauthenticated caller with empty t/s (even with spoofed Remote-User) gets 401.
        for uri in [
            "/api/navidrome-proxy/rest/ping?u=alice&t=&s=&v=1.16.1&c=Soulbeet&f=json",
            "/api/navidrome-proxy/rest/ping?u=alice&v=1.16.1&c=Soulbeet&f=json",
            "/api/navidrome-proxy/rest/ping?v=1.16.1&c=Soulbeet&f=json",
        ] {
            let resp = app
                .clone()
                .oneshot(
                    Request::get(uri)
                        .header("Remote-User", "admin")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::UNAUTHORIZED, "uri={uri}");
        }

        // Invalid bearer token also gets 401.
        let bad_tok = app
            .clone()
            .oneshot(
                Request::get("/api/navidrome-proxy/rest/ping?u=alice&t=&s=")
                    .header("authorization", "Bearer invalid.jwt.here")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad_tok.status(), StatusCode::UNAUTHORIZED);
        assert!(recorded.lock().await.is_empty());

        // Existing password-mode t/s works unchanged and strips any spoofed inbound Remote-User header.
        let pw_resp = app
            .oneshot(
                Request::get(format!("/api/navidrome-proxy/rest/ping?{AUTH_QS}"))
                    .header("Remote-User", "admin")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(pw_resp.status(), StatusCode::OK);
        let log = recorded.lock().await;
        assert_eq!(log.len(), 1);
        assert_eq!(log[0].remote_user, None);
        assert!(log[0].query.as_deref().unwrap().contains("t=deadbeef"));
    }

    #[tokio::test]
    async fn proxy_user_header_short_circuits_discovery_scrobble_with_forwarded_ping_header() {
        let (base, recorded) = start_mock_navidrome().await;
        let db = crate::db::test_db::migrated().await;
        let alice = crate::models::user::User::create_in(&db, "alice", "pw")
            .await
            .unwrap();
        let alice_folder = "alice-folder";
        sqlx::query("INSERT INTO folders (id, user_id, name, path) VALUES (?, ?, 'f', '/music/alice')")
            .bind(alice_folder)
            .bind(&alice.id)
            .execute(&db)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO discovery_tracks \
                (id, song_id, title, artist, album, path, folder_id, profile, status) \
             VALUES ('dt-proxy-pend', 's-proxy-pend', 'Title', 'Artist', 'Album', '/music/01.flac', ?, 'Balanced', 'Pending')",
        )
        .bind(alice_folder)
        .execute(&db)
        .await
        .unwrap();

        let key = Arc::new(crate::secret_key::SecretKey::new("k".repeat(32)));
        let token = crate::auth::create_token(&key, &alice.id, alice.credentials_version).unwrap();
        let app = router_with_proxy_auth(
            Some(base),
            Some("Remote-User".to_string()),
            db,
            key,
        );

        let resp = app
            .oneshot(
                Request::get(
                    "/api/navidrome-proxy/rest/scrobble?id=s-proxy-pend&submission=true&v=1.16.1&c=Soulbeet&f=json",
                )
                .header("authorization", format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(resp.headers()[VARY], "Cookie, Authorization");
        let body = to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        assert_eq!(std::str::from_utf8(&body).unwrap(), SCROBBLE_OK_JSON);

        let log = recorded.lock().await;
        assert_eq!(log.len(), 1);
        assert_eq!(log[0].path, "/rest/ping");
        assert_eq!(log[0].remote_user.as_deref(), Some("alice"));
        assert!(log[0].query.as_deref().unwrap().contains("u=alice"));
    }

    #[tokio::test]
    async fn cookie_auth_mutating_endpoints_reject_cross_origin_requests() {
        let (base, recorded) = start_mock_navidrome().await;
        let db = crate::db::test_db::migrated().await;
        let alice = crate::models::user::User::create_in(&db, "alice", "pw")
            .await
            .unwrap();
        let key = Arc::new(crate::secret_key::SecretKey::new("k".repeat(32)));
        let token = crate::auth::create_token(&key, &alice.id, alice.credentials_version).unwrap();

        let app = router_with_proxy_auth(
            Some(base),
            Some("Remote-User".to_string()),
            db,
            key,
        );

        // Cookie-authenticated mutations from another site, or from another host of the same
        // site, are rejected with 403 before touching upstream.
        for endpoint in ["setRating", "star", "unstar", "scrobble"] {
            for (header, value) in [
                ("sec-fetch-site", "cross-site"),
                ("sec-fetch-site", "same-site"),
                ("origin", "https://other.example.com"),
                ("origin", "null"),
            ] {
                let uri = format!(
                    "/api/navidrome-proxy/rest/{endpoint}?id=s-1&rating=5&v=1.16.1&c=Soulbeet&f=json"
                );
                let resp = app
                    .clone()
                    .oneshot(
                        Request::get(&uri)
                            .header("cookie", format!("auth_token={token}"))
                            .header("host", "music.example.com")
                            .header(header, value)
                            .body(Body::empty())
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                assert_eq!(
                    resp.status(),
                    StatusCode::FORBIDDEN,
                    "expected 403 for {header}={value} on {endpoint}"
                );
            }
        }
        assert!(recorded.lock().await.is_empty());

        // Same-origin cookie-authenticated mutation succeeds.
        let same_origin = app
            .clone()
            .oneshot(
                Request::get(
                    "/api/navidrome-proxy/rest/star?id=s-1&v=1.16.1&c=Soulbeet&f=json",
                )
                .header("cookie", format!("auth_token={token}"))
                .header("sec-fetch-site", "same-origin")
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(same_origin.status(), StatusCode::OK);

        // Cross-site cookie-authenticated read-only endpoint is still allowed.
        let read_only = app
            .clone()
            .oneshot(
                Request::get("/api/navidrome-proxy/rest/ping?v=1.16.1&c=Soulbeet&f=json")
                    .header("cookie", format!("auth_token={token}"))
                    .header("sec-fetch-site", "cross-site")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(read_only.status(), StatusCode::OK);

        // Bearer-authenticated mutation is allowed even with Sec-Fetch-Site: cross-site.
        let bearer_mut = app
            .clone()
            .oneshot(
                Request::get(
                    "/api/navidrome-proxy/rest/setRating?id=s-1&rating=4&v=1.16.1&c=Soulbeet&f=json",
                )
                .header("authorization", format!("Bearer {token}"))
                .header("sec-fetch-site", "cross-site")
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bearer_mut.status(), StatusCode::OK);

        // Explicit Subsonic query-credential mutation is allowed even with Sec-Fetch-Site: cross-site.
        let subsonic_mut = app
            .oneshot(
                Request::get(format!(
                    "/api/navidrome-proxy/rest/unstar?id=s-1&{AUTH_QS}"
                ))
                .header("sec-fetch-site", "cross-site")
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(subsonic_mut.status(), StatusCode::OK);

        assert_eq!(recorded.lock().await.len(), 4);
    }

    #[test]
    fn subsonic_body_status_is_ok_handles_json_jsonp_and_xml() {
        assert!(subsonic_body_status_is_ok(
            br#"{"subsonic-response":{"status":"ok","version":"1.16.1"}}"#
        ));
        assert!(!subsonic_body_status_is_ok(
            br#"{"subsonic-response":{"status":"failed","error":{"code":40}}}"#
        ));
        assert!(subsonic_body_status_is_ok(
            br#"cb({"subsonic-response":{"status":"ok"}});"#
        ));
        assert!(!subsonic_body_status_is_ok(
            br#"cb({"subsonic-response":{"status":"failed"}});"#
        ));
        assert!(subsonic_body_status_is_ok(
            br#"<?xml version="1.0"?><subsonic-response xmlns="http://subsonic.org/restapi" status="ok" version="1.16.1"/>"#
        ));
        assert!(!subsonic_body_status_is_ok(
            br#"<?xml version="1.0"?><subsonic-response xmlns="http://subsonic.org/restapi" status="failed" version="1.16.1"><error code="40"/></subsonic-response>"#
        ));
        assert!(!subsonic_body_status_is_ok(b"not valid"));
    }

    #[tokio::test]
    async fn subsonic_http_200_failed_body_does_not_emit_curation_notifications() {
        let db = crate::db::test_db::migrated().await;
        let uname = format!("proxy_user_{}", &uuid::Uuid::new_v4().to_string()[..8]);
        let user = crate::models::user::User::create_in(&db, &uname, "pw")
            .await
            .unwrap();

        let (upstream_url, _recorded) = start_mock_navidrome().await;

        let app = router_with_state(ProxyState {
            upstream: fixed_upstream(Some(upstream_url)),
            discovery: DiscoverySongLookup::Sqlite(db),
            transcode_cache: Arc::new(TranscodeCache::new()),
        });

        let user_id = crate::auth::UserId::new(&user.id);
        let before = crate::events::current_revisions(&user_id);

        // HTTP 200 with Subsonic status="failed" (mock fails on t=invalid) MUST NOT notify.
        let failed_resp = app
            .clone()
            .oneshot(
                Request::get(format!(
                    "/api/navidrome-proxy/rest/star?id=bad-auth&u={uname}&t=invalid&s=salt&v=1.16.1&c=app&f=json"
                ))
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(failed_resp.status(), StatusCode::OK);
        let after_failed = crate::events::current_revisions(&user_id);
        assert_eq!(after_failed.curation, before.curation);
        assert_eq!(after_failed.mixes, before.mixes);

        // HTTP 200 with Subsonic status="ok" MUST notify Curation and Mixes.
        let ok_resp = app
            .oneshot(
                Request::get(format!(
                    "/api/navidrome-proxy/rest/star?id=good-song&u={uname}&t=valid&s=salt&v=1.16.1&c=app&f=json"
                ))
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ok_resp.status(), StatusCode::OK);
        let after_ok = crate::events::current_revisions(&user_id);
        assert_eq!(after_ok.curation, before.curation + 1);
        assert_eq!(after_ok.mixes, before.mixes + 1);
    }

    // -------------------------------------------------------------------------
    // Transcode 206 Partial Content cache unit & Axum integration tests
    // -------------------------------------------------------------------------

    struct TranscodeMockCounters {
        stream_hits: std::sync::atomic::AtomicUsize,
        ping_hits: std::sync::atomic::AtomicUsize,
        download_hits: std::sync::atomic::AtomicUsize,
    }

    impl TranscodeMockCounters {
        fn new() -> Self {
            Self {
                stream_hits: std::sync::atomic::AtomicUsize::new(0),
                ping_hits: std::sync::atomic::AtomicUsize::new(0),
                download_hits: std::sync::atomic::AtomicUsize::new(0),
            }
        }
    }

    async fn start_mock_transcoding_navidrome(
        payload: Vec<u8>,
        gate: Option<(Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>)>,
    ) -> (String, Arc<TranscodeMockCounters>) {
        use std::sync::atomic::Ordering;

        let counters = Arc::new(TranscodeMockCounters::new());
        let counters_clone = Arc::clone(&counters);
        let payload = Arc::new(payload);

        let app = Router::new().route(
            "/rest/{*endpoint}",
            get({
                let counters = counters_clone;
                let payload = Arc::clone(&payload);
                move |Path(endpoint): Path<String>,
                      headers: HeaderMap,
                      Query(q): Query<Vec<(String, String)>>| {
                    let counters = Arc::clone(&counters);
                    let payload = Arc::clone(&payload);
                    let gate = gate.clone();
                    async move {
                        let canonical = endpoint.strip_suffix(".view").unwrap_or(&endpoint);
                        match canonical {
                            "ping" => {
                                counters.ping_hits.fetch_add(1, Ordering::SeqCst);
                                if q.iter()
                                    .any(|(k, v)| (k == "u" || k == "t") && v == "unauth401")
                                {
                                    return (
                                        StatusCode::UNAUTHORIZED,
                                        [(CONTENT_TYPE, "text/plain")],
                                        "unauthorized",
                                    )
                                        .into_response();
                                }
                                let bad_auth = q.iter().any(|(k, v)| {
                                    (k == "u" && v == "intruder")
                                        || (k == "t" && v == "invalid")
                                        || (k == "p" && v == "wrong")
                                });
                                if bad_auth {
                                    return (
                                        StatusCode::OK,
                                        [(CONTENT_TYPE, "application/json")],
                                        r#"{"subsonic-response":{"status":"failed","version":"1.16.1","error":{"code":40,"message":"Wrong username or password"}}}"#,
                                    )
                                        .into_response();
                                }
                                (
                                    StatusCode::OK,
                                    [(CONTENT_TYPE, "application/json")],
                                    r#"{"subsonic-response":{"status":"ok","version":"1.16.1"}}"#,
                                )
                                    .into_response()
                            }
                            "download" => {
                                counters.download_hits.fetch_add(1, Ordering::SeqCst);
                                let chunks = vec![Ok::<_, std::io::Error>(
                                    axum::body::Bytes::copy_from_slice(&payload),
                                )];
                                Response::builder()
                                    .status(StatusCode::OK)
                                    .header(CONTENT_TYPE, "audio/mpeg")
                                    .header(ACCEPT_RANGES, "none")
                                    .body(Body::from_stream(futures::stream::iter(chunks)))
                                    .unwrap()
                            }
                            "stream" => {
                                counters.stream_hits.fetch_add(1, Ordering::SeqCst);
                                let song_id = q
                                    .iter()
                                    .find(|(k, _)| k == "id")
                                    .map(|(_, v)| v.as_str())
                                    .unwrap_or("");

                                if song_id == "subsonic-error" {
                                    return Response::builder()
                                        .status(StatusCode::OK)
                                        .header(CONTENT_TYPE, "application/json")
                                        .header(ACCEPT_RANGES, "none")
                                        .body(Body::from(
                                            r#"{"subsonic-response":{"status":"failed","version":"1.16.1","error":{"code":70,"message":"Song not found"}}}"#,
                                        ))
                                        .unwrap();
                                }

                                if song_id == "navidrome-hit" {
                                    if let Some(range) =
                                        headers.get(RANGE).and_then(|v| v.to_str().ok())
                                    {
                                        if let crate::navidrome_proxy_transcode::ByteRangeResult::Satisfiable { start, end } =
                                            crate::navidrome_proxy_transcode::parse_byte_range(
                                                range,
                                                payload.len() as u64,
                                            )
                                        {
                                            let slice = payload[start as usize..=end as usize].to_vec();
                                            return Response::builder()
                                                .status(StatusCode::PARTIAL_CONTENT)
                                                .header(CONTENT_TYPE, "audio/mpeg")
                                                .header(ACCEPT_RANGES, "bytes")
                                                .header(
                                                    CONTENT_RANGE,
                                                    format!("bytes {start}-{end}/{}", payload.len()),
                                                )
                                                .header(CONTENT_LENGTH, slice.len().to_string())
                                                .body(Body::from(slice))
                                                .unwrap();
                                        }
                                    }
                                    return Response::builder()
                                        .status(StatusCode::OK)
                                        .header(CONTENT_TYPE, "audio/mpeg")
                                        .header(ACCEPT_RANGES, "bytes")
                                        .header(CONTENT_LENGTH, payload.len().to_string())
                                        .body(Body::from(payload.as_ref().clone()))
                                        .unwrap();
                                }

                                if song_id == "alice-only" {
                                    let effective_user = headers
                                        .get("remote-user")
                                        .and_then(|v| v.to_str().ok())
                                        .or_else(|| {
                                            q.iter()
                                                .find(|(k, _)| k == "u")
                                                .map(|(_, v)| v.as_str())
                                        })
                                        .unwrap_or("");
                                    if effective_user != "alice" {
                                        return Response::builder()
                                            .status(StatusCode::OK)
                                            .header(CONTENT_TYPE, "application/json")
                                            .header(ACCEPT_RANGES, "none")
                                            .body(Body::from(
                                                r#"{"subsonic-response":{"status":"failed","version":"1.16.1","error":{"code":70,"message":"Access denied"}}}"#,
                                            ))
                                            .unwrap();
                                    }
                                }

                                if song_id == "per-client" {
                                    let client = q
                                        .iter()
                                        .find(|(k, _)| k == "c")
                                        .map(|(_, v)| v.as_str())
                                        .unwrap_or("");
                                    let per_client_body =
                                        format!("CLIENT:{client}:AUDIO-PAYLOAD-0123456789")
                                            .into_bytes();
                                    let chunks = vec![Ok::<_, std::io::Error>(
                                        axum::body::Bytes::from(per_client_body),
                                    )];
                                    return Response::builder()
                                        .status(StatusCode::OK)
                                        .header(CONTENT_TYPE, "audio/mpeg")
                                        .header(ACCEPT_RANGES, "none")
                                        .body(Body::from_stream(futures::stream::iter(chunks)))
                                        .unwrap();
                                }

                                if song_id != "ungated" {
                                    if let Some((started, release)) = gate {
                                        started.notify_one();
                                        release.notified().await;
                                    }
                                }

                                // Simulate a Navidrome transcode cache miss:
                                // ignores Range, returns 200 OK + Accept-Ranges: none + chunked body (no Content-Length).
                                let mut chunks: Vec<Result<axum::body::Bytes, std::io::Error>> =
                                    Vec::new();
                                for chunk in payload.chunks(4096) {
                                    chunks.push(Ok(axum::body::Bytes::copy_from_slice(chunk)));
                                }
                                Response::builder()
                                    .status(StatusCode::OK)
                                    .header(CONTENT_TYPE, "audio/mpeg")
                                    .header(ACCEPT_RANGES, "none")
                                    .body(Body::from_stream(futures::stream::iter(chunks)))
                                    .unwrap()
                            }
                            _ => StatusCode::NOT_FOUND.into_response(),
                        }
                    }
                }
            }),
        );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        (format!("http://{addr}"), counters)
    }

    #[test]
    fn parse_byte_range_covers_rfc_9110_cases() {
        use crate::navidrome_proxy_transcode::{parse_byte_range, ByteRangeResult};

        // Standard bounded range
        assert_eq!(
            parse_byte_range("bytes=0-1", 100),
            ByteRangeResult::Satisfiable { start: 0, end: 1 }
        );
        // Open-ended range
        assert_eq!(
            parse_byte_range("bytes=10-", 100),
            ByteRangeResult::Satisfiable { start: 10, end: 99 }
        );
        // Suffix range
        assert_eq!(
            parse_byte_range("bytes=-5", 100),
            ByteRangeResult::Satisfiable { start: 95, end: 99 }
        );
        // Suffix larger than file clamps to whole file
        assert_eq!(
            parse_byte_range("bytes=-500", 10),
            ByteRangeResult::Satisfiable { start: 0, end: 9 }
        );
        // Suffix zero is unsatisfiable
        assert_eq!(parse_byte_range("bytes=-0", 100), ByteRangeResult::Unsatisfiable);
        // End beyond EOF clamps to total_size - 1
        assert_eq!(
            parse_byte_range("bytes=50-999", 100),
            ByteRangeResult::Satisfiable { start: 50, end: 99 }
        );
        // Start at or past EOF -> 416
        assert_eq!(
            parse_byte_range("bytes=100-105", 100),
            ByteRangeResult::Unsatisfiable
        );
        assert_eq!(
            parse_byte_range("bytes=999-1000", 100),
            ByteRangeResult::Unsatisfiable
        );
        assert_eq!(
            parse_byte_range("bytes=100-", 100),
            ByteRangeResult::Unsatisfiable
        );
        // Multi-range -> ignore (fallback to 200 OK)
        assert_eq!(parse_byte_range("bytes=0-1, 4-5", 100), ByteRangeResult::Ignore);
        // Invalid syntax / reversed bounds / unknown unit / signed digits -> ignore
        assert_eq!(parse_byte_range("bytes=10-5", 100), ByteRangeResult::Ignore);
        assert_eq!(parse_byte_range("items=0-1", 100), ByteRangeResult::Ignore);
        assert_eq!(parse_byte_range("garbage", 100), ByteRangeResult::Ignore);
        assert_eq!(parse_byte_range("bytes=-", 100), ByteRangeResult::Ignore);
        assert_eq!(parse_byte_range("bytes=abc-def", 100), ByteRangeResult::Ignore);
        assert_eq!(parse_byte_range("bytes=+0-1", 100), ByteRangeResult::Ignore);
        // Empty file
        assert_eq!(parse_byte_range("bytes=0-0", 0), ByteRangeResult::Unsatisfiable);
        assert_eq!(parse_byte_range("bytes=0-", 0), ByteRangeResult::Unsatisfiable);
        assert_eq!(parse_byte_range("bytes=-5", 0), ByteRangeResult::Unsatisfiable);
    }

    #[tokio::test]
    async fn transcode_cache_miss_buffers_non_seekable_stream_and_serves_exact_206_and_subsequent_hits() {
        use std::sync::atomic::Ordering;

        let audio = b"ID3-FAKE-MP3-PAYLOAD-0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ".to_vec();
        let (base, counters) = start_mock_transcoding_navidrome(audio.clone(), None).await;
        let cache = Arc::new(TranscodeCache::new());
        let app = router_with_transcode_cache(Some(base), Arc::clone(&cache));

        // 1. iOS Safari probe: Range: bytes=0-1 on transcode cache miss
        let probe_uri = format!(
            "/api/navidrome-proxy/rest/stream.view?id=s-ogg&format=mp3&maxBitRate=320&{AUTH_QS}"
        );
        let resp1 = app
            .clone()
            .oneshot(
                Request::get(&probe_uri)
                    .header(RANGE, "bytes=0-1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(resp1.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(resp1.headers()[ACCEPT_RANGES], "bytes");
        assert_eq!(resp1.headers()[CACHE_CONTROL], "private, no-cache");
        assert_eq!(
            resp1.headers()[CONTENT_RANGE],
            format!("bytes 0-1/{}", audio.len())
        );
        assert_eq!(resp1.headers()[CONTENT_LENGTH], "2");
        assert_eq!(resp1.headers()[CONTENT_TYPE], "audio/mpeg");
        assert_eq!(resp1.headers()[X_ACCEL_BUFFERING], "no");
        assert_eq!(resp1.headers()[X_CONTENT_TYPE_OPTIONS], "nosniff");
        let etag = resp1.headers()[ETAG].to_str().unwrap().to_string();
        assert_eq!(etag.len(), 66, "strong SHA-256 content ETag must be 64 hex + quotes");
        assert!(etag.starts_with('"') && etag.ends_with('"'));
        let body1 = to_bytes(resp1.into_body(), usize::MAX).await.unwrap();
        assert_eq!(&body1[..], &audio[0..=1]);
        assert_eq!(counters.stream_hits.load(Ordering::SeqCst), 1);
        assert_eq!(counters.ping_hits.load(Ordering::SeqCst), 0);
        assert_eq!(cache.entry_count(), 1);

        // 2. Subsequent Range request hits cache; upstream /rest/stream hit count stays 1!
        let resp2 = app
            .clone()
            .oneshot(
                Request::get(&probe_uri)
                    .header(RANGE, "bytes=2-9")
                    .header(IF_RANGE, &etag)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp2.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(resp2.headers()[CACHE_CONTROL], "private, no-cache");
        assert_eq!(
            resp2.headers()[CONTENT_RANGE],
            format!("bytes 2-9/{}", audio.len())
        );
        assert_eq!(resp2.headers()[CONTENT_LENGTH], "8");
        let body2 = to_bytes(resp2.into_body(), usize::MAX).await.unwrap();
        assert_eq!(&body2[..], &audio[2..=9]);
        assert_eq!(counters.stream_hits.load(Ordering::SeqCst), 1);
        // Req 1's verified 200 OK audio/* upstream miss seeded the bounded positive-only auth
        // cache for AUTH_QS, so immediate follow-up Range hits incur zero /rest/ping round-trips.
        assert_eq!(counters.ping_hits.load(Ordering::SeqCst), 0);

        // 3. Mismatched If-Range falls back to full 200 OK
        let resp3 = app
            .clone()
            .oneshot(
                Request::get(&probe_uri)
                    .header(RANGE, "bytes=2-9")
                    .header(IF_RANGE, "\"stale-etag\"")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp3.status(), StatusCode::OK);
        assert_eq!(resp3.headers()[ACCEPT_RANGES], "bytes");
        assert_eq!(resp3.headers()[CACHE_CONTROL], "private, no-cache");
        assert_eq!(resp3.headers()[CONTENT_LENGTH], audio.len().to_string());
        let body3 = to_bytes(resp3.into_body(), usize::MAX).await.unwrap();
        assert_eq!(&body3[..], &audio[..]);
        assert_eq!(counters.stream_hits.load(Ordering::SeqCst), 1);

        // 4. Unsatisfiable Range returns 416 with Content-Range: bytes */<size> and Cache-Control: no-store
        let resp4 = app
            .clone()
            .oneshot(
                Request::get(&probe_uri)
                    .header(RANGE, "bytes=9999-10000")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp4.status(), StatusCode::RANGE_NOT_SATISFIABLE);
        assert_eq!(resp4.headers()[CACHE_CONTROL], "no-store");
        assert_eq!(
            resp4.headers()[CONTENT_RANGE],
            format!("bytes */{}", audio.len())
        );
        let body4 = to_bytes(resp4.into_body(), usize::MAX).await.unwrap();
        assert!(body4.is_empty());
        assert_eq!(counters.stream_hits.load(Ordering::SeqCst), 1);

        // 5. HEAD request on cached entry returns 200 OK with exact Content-Length and empty body
        let resp5 = app
            .oneshot(
                Request::head(&probe_uri)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp5.status(), StatusCode::OK);
        assert_eq!(resp5.headers()[ACCEPT_RANGES], "bytes");
        assert_eq!(resp5.headers()[CACHE_CONTROL], "private, no-cache");
        assert_eq!(resp5.headers()[CONTENT_LENGTH], audio.len().to_string());
        assert_eq!(resp5.headers()[ETAG], etag.as_str());
        let body5 = to_bytes(resp5.into_body(), usize::MAX).await.unwrap();
        assert!(body5.is_empty());
        assert_eq!(counters.stream_hits.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn transcode_cache_coalesces_concurrent_range_misses_into_single_upstream_request() {
        use std::sync::atomic::Ordering;

        let audio: Vec<u8> = (0..150_000usize).map(|i| (i % 251) as u8).collect();
        let started = Arc::new(tokio::sync::Notify::new());
        let release = Arc::new(tokio::sync::Notify::new());
        let (base, counters) = start_mock_transcoding_navidrome(
            audio.clone(),
            Some((Arc::clone(&started), Arc::clone(&release))),
        )
        .await;

        let db = crate::db::test_db::migrated().await;
        let alice = crate::models::user::User::create_in(&db, "alice", "pw")
            .await
            .unwrap();
        let key = Arc::new(crate::secret_key::SecretKey::new("k".repeat(32)));
        let token = crate::auth::create_token(&key, &alice.id, alice.credentials_version).unwrap();
        let app = router_with_proxy_auth(
            Some(base),
            Some("Remote-User".to_string()),
            db,
            key,
        );

        let uri = "/api/navidrome-proxy/rest/stream?id=s-concurrent&format=mp3&maxBitRate=320&v=1.16.1&c=Soulbeet";

        let app1 = app.clone();
        let tok1 = token.clone();
        let task1 = tokio::spawn(async move {
            app1.oneshot(
                Request::get(uri)
                    .header("authorization", format!("Bearer {tok1}"))
                    .header(RANGE, "bytes=0-1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap()
        });

        // Wait until request 1 has entered upstream /rest/stream.
        started.notified().await;
        assert_eq!(counters.stream_hits.load(Ordering::SeqCst), 1);

        // Launch request 2 concurrently for a range past the 64 KiB chunk boundary.
        let app2 = app.clone();
        let tok2 = token.clone();
        let task2 = tokio::spawn(async move {
            app2.oneshot(
                Request::get(uri)
                    .header("authorization", format!("Bearer {tok2}"))
                    .header(RANGE, "bytes=70000-140000")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap()
        });

        // Give task2 a brief turn to register as a single-flight waiter before releasing upstream.
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert_eq!(counters.stream_hits.load(Ordering::SeqCst), 1);
        release.notify_one();

        let (r1, r2) = tokio::join!(task1, task2);
        let r1 = r1.unwrap();
        let r2 = r2.unwrap();

        assert_eq!(r1.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(r1.headers()[VARY], "Cookie, Authorization");
        let b1 = to_bytes(r1.into_body(), usize::MAX).await.unwrap();
        assert_eq!(&b1[..], &audio[0..=1]);

        assert_eq!(r2.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(r2.headers()[VARY], "Cookie, Authorization");
        let b2 = to_bytes(r2.into_body(), usize::MAX).await.unwrap();
        assert_eq!(&b2[..], &audio[70_000..=140_000]);

        // Coalesced into exactly 1 upstream request, and zero ping calls for session auth.
        assert_eq!(counters.stream_hits.load(Ordering::SeqCst), 1);
        assert_eq!(counters.ping_hits.load(Ordering::SeqCst), 0);

        // Follow-up Range request with session auth hits cache with zero additional upstream traffic.
        let r3 = app
            .oneshot(
                Request::get(uri)
                    .header("authorization", format!("Bearer {token}"))
                    .header(RANGE, "bytes=-10")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r3.status(), StatusCode::PARTIAL_CONTENT);
        let b3 = to_bytes(r3.into_body(), usize::MAX).await.unwrap();
        assert_eq!(&b3[..], &audio[audio.len() - 10..]);
        assert_eq!(counters.stream_hits.load(Ordering::SeqCst), 1);
        assert_eq!(counters.ping_hits.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn transcode_cache_rejects_invalid_query_auth_without_leaking_cached_audio() {
        use std::sync::atomic::Ordering;

        let secret_audio = b"PRIVATE-USER-AUDIO-BYTES-DO-NOT-LEAK".to_vec();
        let (base, counters) = start_mock_transcoding_navidrome(secret_audio.clone(), None).await;
        let cache = Arc::new(TranscodeCache::new());
        let app = router_with_transcode_cache(Some(base), Arc::clone(&cache));

        // Legitimate user populates the transcode cache.
        let valid_resp = app
            .clone()
            .oneshot(
                Request::get(format!(
                    "/api/navidrome-proxy/rest/stream?id=s-secret&format=mp3&maxBitRate=320&{AUTH_QS}"
                ))
                .header(RANGE, "bytes=0-3")
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(valid_resp.status(), StatusCode::PARTIAL_CONTENT);
        let valid_bytes = to_bytes(valid_resp.into_body(), usize::MAX).await.unwrap();
        assert_eq!(&valid_bytes[..], &secret_audio[0..=3]);
        assert_eq!(cache.entry_count(), 1);
        assert_eq!(counters.stream_hits.load(Ordering::SeqCst), 1);

        // Intruder impersonating Alice with bogus Subsonic credentials tries to read Alice's
        // cached audio (Subsonic status=failed). Must be rejected via /rest/ping before cache read.
        let bad_resp = app
            .clone()
            .oneshot(
                Request::get(
                    "/api/navidrome-proxy/rest/stream?id=s-secret&format=mp3&maxBitRate=320&u=alice&t=invalid&s=salt&v=1.16.1&c=Soulbeet",
                )
                .header(RANGE, "bytes=0-10")
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad_resp.headers()[CONTENT_TYPE], "application/json");
        let bad_body = to_bytes(bad_resp.into_body(), usize::MAX).await.unwrap();
        assert!(std::str::from_utf8(&bad_body).unwrap().contains("\"failed\""));
        assert!(!bad_body.windows(7).any(|w| w == b"PRIVATE"));
        assert_eq!(counters.ping_hits.load(Ordering::SeqCst), 1);
        assert_eq!(counters.stream_hits.load(Ordering::SeqCst), 1);

        // Intruder impersonating Alice whose ping returns HTTP 401 is also rejected cleanly.
        let unauth_resp = app
            .clone()
            .oneshot(
                Request::get(
                    "/api/navidrome-proxy/rest/stream?id=s-secret&format=mp3&maxBitRate=320&u=alice&t=unauth401&s=salt&v=1.16.1&c=Soulbeet",
                )
                .header(RANGE, "bytes=0-10")
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(unauth_resp.status(), StatusCode::UNAUTHORIZED);
        let unauth_body = to_bytes(unauth_resp.into_body(), usize::MAX).await.unwrap();
        assert!(!unauth_body.windows(7).any(|w| w == b"PRIVATE"));
        assert_eq!(counters.ping_hits.load(Ordering::SeqCst), 2);
        assert_eq!(counters.stream_hits.load(Ordering::SeqCst), 1);

        // HEAD impersonating Alice with invalid credentials is also rejected via ping.
        let head_bad = app
            .oneshot(
                Request::head(
                    "/api/navidrome-proxy/rest/stream?id=s-secret&format=mp3&maxBitRate=320&u=alice&t=unauth401&s=salt&v=1.16.1&c=Soulbeet",
                )
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(head_bad.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(counters.ping_hits.load(Ordering::SeqCst), 3);
    }

    #[tokio::test]
    async fn transcode_cache_skips_non_audio_raw_omitted_format_time_offset_download_and_upstream_206() {
        use std::sync::atomic::Ordering;

        let audio = b"AUDIO-BYTES-0123456789-ABCDEFGHIJ".to_vec();
        let (base, counters) = start_mock_transcoding_navidrome(audio.clone(), None).await;
        let cache = Arc::new(TranscodeCache::new());
        let app = router_with_transcode_cache(Some(base), Arc::clone(&cache));

        // 1. Non-audio (Subsonic 200 OK JSON error) is NEVER cached and passed verbatim.
        let err_resp = app
            .clone()
            .oneshot(
                Request::get(format!(
                    "/api/navidrome-proxy/rest/stream?id=subsonic-error&format=mp3&{AUTH_QS}"
                ))
                .header(RANGE, "bytes=0-1")
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(err_resp.status(), StatusCode::OK);
        assert_eq!(err_resp.headers()[CONTENT_TYPE], "application/json");
        let err_body = to_bytes(err_resp.into_body(), usize::MAX).await.unwrap();
        assert!(std::str::from_utf8(&err_body).unwrap().contains("Song not found"));
        assert_eq!(cache.entry_count(), 0);

        // 2. format=raw bypasses transcode cache completely.
        let raw_resp = app
            .clone()
            .oneshot(
                Request::get(format!(
                    "/api/navidrome-proxy/rest/stream?id=s-raw&format=RAW&{AUTH_QS}"
                ))
                .header(RANGE, "bytes=0-1")
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(raw_resp.status(), StatusCode::OK);
        assert_eq!(raw_resp.headers()[ACCEPT_RANGES], "none");
        let _ = to_bytes(raw_resp.into_body(), usize::MAX).await.unwrap();
        assert_eq!(cache.entry_count(), 0);

        // 3. Omitted format on a seekable raw file (200 OK with Accept-Ranges: bytes + Content-Length)
        // passes straight through without populating the transcode cache.
        let no_fmt_seekable_resp = app
            .clone()
            .oneshot(
                Request::get(format!(
                    "/api/navidrome-proxy/rest/stream?id=navidrome-hit&{AUTH_QS}"
                ))
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(no_fmt_seekable_resp.status(), StatusCode::OK);
        assert_eq!(no_fmt_seekable_resp.headers()[ACCEPT_RANGES], "bytes");
        assert_eq!(
            no_fmt_seekable_resp.headers()[CONTENT_LENGTH],
            audio.len().to_string()
        );
        let no_fmt_body = to_bytes(no_fmt_seekable_resp.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(&no_fmt_body[..], &audio[..]);
        assert_eq!(cache.entry_count(), 0);

        // 4. timeOffset > 0 bypasses transcode cache completely.
        let offset_resp = app
            .clone()
            .oneshot(
                Request::get(format!(
                    "/api/navidrome-proxy/rest/stream?id=s-off&format=mp3&timeOffset=30&{AUTH_QS}"
                ))
                .header(RANGE, "bytes=0-1")
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(offset_resp.status(), StatusCode::OK);
        let _ = to_bytes(offset_resp.into_body(), usize::MAX).await.unwrap();
        assert_eq!(cache.entry_count(), 0);

        // 5. download endpoint bypasses transcode cache completely.
        let dl_resp = app
            .clone()
            .oneshot(
                Request::get(format!(
                    "/api/navidrome-proxy/rest/download?id=s-dl&format=mp3&{AUTH_QS}"
                ))
                .header(RANGE, "bytes=0-1")
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(dl_resp.status(), StatusCode::OK);
        let _ = to_bytes(dl_resp.into_body(), usize::MAX).await.unwrap();
        assert_eq!(counters.download_hits.load(Ordering::SeqCst), 1);
        assert_eq!(cache.entry_count(), 0);

        // 6. Upstream 206 Partial Content (Navidrome fscache hit) passes straight through without
        // populating Soulbeet's transcode cache.
        let hit_resp = app
            .oneshot(
                Request::get(format!(
                    "/api/navidrome-proxy/rest/stream?id=navidrome-hit&format=mp3&maxBitRate=320&{AUTH_QS}"
                ))
                .header(RANGE, "bytes=0-4")
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(hit_resp.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(hit_resp.headers()[CONTENT_LENGTH], "5");
        let hit_body = to_bytes(hit_resp.into_body(), usize::MAX).await.unwrap();
        assert_eq!(&hit_body[..], &audio[0..=4]);
        assert_eq!(cache.entry_count(), 0);
    }

    #[tokio::test]
    async fn transcode_cache_lru_eviction_deletes_temp_files_and_drop_cleans_up_dir() {
        let audio = vec![b'X'; 40];
        let (base, _counters) = start_mock_transcoding_navidrome(audio.clone(), None).await;

        // Allow at most 2 entries and 80 bytes total (each entry is 40 bytes).
        let cache = Arc::new(TranscodeCache::with_limits(
            80,
            64,
            2,
            Duration::from_secs(1800),
            crate::navidrome_proxy_transcode::MAX_INFLIGHT_FILLS,
        ));
        let cache_dir = cache.dir_path().to_path_buf();
        let app = router_with_transcode_cache(Some(base.clone()), Arc::clone(&cache));

        // Insert song-1 and song-2.
        for song in ["song-1", "song-2"] {
            let resp = app
                .clone()
                .oneshot(
                    Request::get(format!(
                        "/api/navidrome-proxy/rest/stream?id={song}&format=mp3&{AUTH_QS}"
                    ))
                    .header(RANGE, "bytes=0-1")
                    .body(Body::empty())
                    .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::PARTIAL_CONTENT);
            let _ = to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        }
        assert!(cache_dir.exists());
        assert_eq!(cache.entry_count(), 2);

        let key1 = extract_transcode_key(
            "stream",
            &base,
            &[
                ("id".to_string(), "song-1".to_string()),
                ("format".to_string(), "mp3".to_string()),
                ("u".to_string(), "alice".to_string()),
                ("c".to_string(), "Soulbeet".to_string()),
            ],
            None,
        )
        .unwrap();
        let key2 = extract_transcode_key(
            "stream",
            &base,
            &[
                ("id".to_string(), "song-2".to_string()),
                ("format".to_string(), "mp3".to_string()),
                ("u".to_string(), "alice".to_string()),
                ("c".to_string(), "Soulbeet".to_string()),
            ],
            None,
        )
        .unwrap();

        let path1 = cache.entry_path(&key1).expect("song-1 cached");
        let path2 = cache.entry_path(&key2).expect("song-2 cached");
        assert!(path1.exists());
        assert!(path2.exists());

        // Touch song-1 so song-2 becomes the LRU victim.
        let touch_resp = app
            .clone()
            .oneshot(
                Request::get(format!(
                    "/api/navidrome-proxy/rest/stream?id=song-1&format=mp3&{AUTH_QS}"
                ))
                .header(RANGE, "bytes=0-1")
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(touch_resp.status(), StatusCode::PARTIAL_CONTENT);
        let _ = to_bytes(touch_resp.into_body(), usize::MAX).await.unwrap();

        // Insert song-3 -> must evict song-2 and delete path2 from disk while keeping path1.
        let resp3 = app
            .clone()
            .oneshot(
                Request::get(format!(
                    "/api/navidrome-proxy/rest/stream?id=song-3&format=mp3&{AUTH_QS}"
                ))
                .header(RANGE, "bytes=0-1")
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp3.status(), StatusCode::PARTIAL_CONTENT);
        let _ = to_bytes(resp3.into_body(), usize::MAX).await.unwrap();

        assert_eq!(cache.entry_count(), 2);
        assert!(path1.exists(), "recently accessed song-1 must remain");
        assert!(!path2.exists(), "evicted song-2 temp file must be deleted");

        // Dropping router and cache must remove the temp directory completely.
        drop(app);
        drop(cache);
        assert!(
            !cache_dir.exists(),
            "cache temp directory must be removed on Drop"
        );
    }

    #[tokio::test]
    async fn transcode_cache_rejects_oversized_entry_removes_partial_and_negative_caches_retry() {
        let oversized = vec![b'Z'; 128];
        let (base, _counters) = start_mock_transcoding_navidrome(oversized.clone(), None).await;
        let cache = Arc::new(TranscodeCache::with_limits(
            256,
            64,
            4,
            Duration::from_secs(1800),
            crate::navidrome_proxy_transcode::MAX_INFLIGHT_FILLS,
        ));
        let cache_dir = cache.dir_path().to_path_buf();
        let app = router_with_transcode_cache(Some(base), Arc::clone(&cache));

        let uri = format!("/api/navidrome-proxy/rest/stream?id=too-big&format=mp3&{AUTH_QS}");
        let resp = app
            .clone()
            .oneshot(
                Request::get(&uri)
                    .header(RANGE, "bytes=0-1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_GATEWAY);
        assert_eq!(cache.entry_count(), 0);
        assert_eq!(cache.negative_cache_len(), 1);

        // No leftover partial temp files in cache_dir.
        if cache_dir.exists() {
            let leftover: Vec<_> = std::fs::read_dir(&cache_dir).unwrap().collect();
            assert!(leftover.is_empty(), "partial temp file leaked: {leftover:?}");
        }

        // Retry of the oversized key MUST bypass cache via negative cache and stream 200 OK
        // directly from upstream instead of repeating 502!
        let retry_resp = app
            .clone()
            .oneshot(
                Request::get(&uri)
                    .header(RANGE, "bytes=0-1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(retry_resp.status(), StatusCode::OK);
        let retry_body = to_bytes(retry_resp.into_body(), usize::MAX).await.unwrap();
        assert_eq!(&retry_body[..], &oversized[..]);
        assert_eq!(cache.entry_count(), 0);

        drop(app);
        drop(cache);
        assert!(!cache_dir.exists());
    }

    #[tokio::test]
    async fn transcode_cache_rejects_invalid_query_auth_on_inflight_join_before_completion() {
        use std::sync::atomic::Ordering;

        let audio = b"INFLIGHT-SECRET-AUDIO-BYTES-0123456789".to_vec();
        let started = Arc::new(tokio::sync::Notify::new());
        let release = Arc::new(tokio::sync::Notify::new());
        let (base, counters) = start_mock_transcoding_navidrome(
            audio.clone(),
            Some((Arc::clone(&started), Arc::clone(&release))),
        )
        .await;
        let cache = Arc::new(TranscodeCache::new());
        let app = router_with_transcode_cache(Some(base), Arc::clone(&cache));

        // Legitimate user starts an in-flight cache fill (with timeOffset=0, which is eligible).
        let app1 = app.clone();
        let leader = tokio::spawn(async move {
            app1.oneshot(
                Request::get(format!(
                    "/api/navidrome-proxy/rest/stream?id=s-inflight-auth&format=MP3&timeOffset=0&{AUTH_QS}"
                ))
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap()
        });

        started.notified().await;
        assert_eq!(counters.stream_hits.load(Ordering::SeqCst), 1);

        // Intruder impersonating Alice attempts to join the in-flight fill while upstream is
        // still blocked. Must be rejected immediately via /rest/ping without waiting for release
        // or leaking audio.
        let intruder_resp = app
            .oneshot(
                Request::get(
                    "/api/navidrome-proxy/rest/stream?id=s-inflight-auth&format=mp3&u=alice&t=invalid&s=salt&v=1.16.1&c=Soulbeet",
                )
                .header(RANGE, "bytes=0-7")
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(intruder_resp.headers()[CONTENT_TYPE], "application/json");
        let intruder_body = to_bytes(intruder_resp.into_body(), usize::MAX).await.unwrap();
        assert!(std::str::from_utf8(&intruder_body).unwrap().contains("\"failed\""));
        assert!(!intruder_body.windows(8).any(|w| w == b"INFLIGHT"));
        assert_eq!(counters.ping_hits.load(Ordering::SeqCst), 1);
        assert_eq!(counters.stream_hits.load(Ordering::SeqCst), 1);

        // Release the leader; because no Range was sent on Accept-Ranges: none, leader receives
        // 200 OK + Accept-Ranges: bytes + exact Content-Length.
        release.notify_one();
        let leader_resp = leader.await.unwrap();
        assert_eq!(leader_resp.status(), StatusCode::OK);
        assert_eq!(leader_resp.headers()[ACCEPT_RANGES], "bytes");
        assert_eq!(leader_resp.headers()[CONTENT_LENGTH], audio.len().to_string());
        let leader_body = to_bytes(leader_resp.into_body(), usize::MAX).await.unwrap();
        assert_eq!(&leader_body[..], &audio[..]);
        assert_eq!(cache.entry_count(), 1);
    }

    #[test]
    fn extract_transcode_key_normalizes_bitrate_validates_format_and_isolates_user_and_client() {
        let pairs = |raw: &[(&str, &str)]| -> Vec<(String, String)> {
            raw.iter()
                .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                .collect()
        };

        // maxBitRate normalization: "0128" == "128", absent == "" == "0" == 0u32
        let k_padded = extract_transcode_key(
            "stream",
            "http://navi:4533/",
            &pairs(&[
                ("id", "s1"),
                ("format", "MP3"),
                ("maxBitRate", "0128"),
                ("u", "alice"),
                ("c", "Web"),
            ]),
            None,
        )
        .unwrap();
        let k_plain = extract_transcode_key(
            "stream",
            "http://navi:4533",
            &pairs(&[
                ("id", "s1"),
                ("format", "mp3"),
                ("maxBitRate", "128"),
                ("u", "alice"),
                ("c", "Web"),
            ]),
            None,
        )
        .unwrap();
        assert_eq!(k_padded, k_plain);
        assert_eq!(k_padded.max_bit_rate, 128);
        assert_eq!(k_padded.navidrome_user, "alice");
        assert_eq!(k_padded.client_name, "Web");

        let k_zero = extract_transcode_key(
            "stream",
            "http://navi:4533",
            &pairs(&[("id", "s1"), ("format", "opus"), ("maxBitRate", "0"), ("u", "alice")]),
            None,
        )
        .unwrap();
        let k_absent = extract_transcode_key(
            "stream",
            "http://navi:4533",
            &pairs(&[("id", "s1"), ("format", "opus"), ("u", "alice")]),
            None,
        )
        .unwrap();
        let k_empty = extract_transcode_key(
            "stream",
            "http://navi:4533",
            &pairs(&[("id", "s1"), ("format", "opus"), ("maxBitRate", ""), ("u", "alice")]),
            None,
        )
        .unwrap();
        assert_eq!(k_zero, k_absent);
        assert_eq!(k_zero, k_empty);
        assert_eq!(k_zero.max_bit_rate, 0);
        assert_eq!(k_zero.client_name, "");

        // Invalid maxBitRate values bypass cache.
        for bad_br in ["-128", "+128", "abc", "128k", "999999999999999"] {
            assert!(
                extract_transcode_key(
                    "stream",
                    "http://navi:4533",
                    &pairs(&[
                        ("id", "s1"),
                        ("format", "mp3"),
                        ("maxBitRate", bad_br),
                        ("u", "alice"),
                    ]),
                    None,
                )
                .is_none(),
                "expected invalid maxBitRate {bad_br:?} to bypass cache"
            );
        }

        // Omitted and empty format map to the canonical `_default` sentinel (player-level transcode)
        // without colliding with an explicit `format=default`.
        let k_omitted_fmt = extract_transcode_key(
            "stream",
            "http://navi:4533",
            &pairs(&[("id", "s1"), ("u", "alice"), ("c", "Web")]),
            None,
        )
        .unwrap();
        let k_empty_fmt = extract_transcode_key(
            "stream",
            "http://navi:4533",
            &pairs(&[("id", "s1"), ("format", ""), ("u", "alice"), ("c", "Web")]),
            None,
        )
        .unwrap();
        let k_literal_default = extract_transcode_key(
            "stream",
            "http://navi:4533",
            &pairs(&[
                ("id", "s1"),
                ("format", "default"),
                ("u", "alice"),
                ("c", "Web"),
            ]),
            None,
        )
        .unwrap();
        assert_eq!(k_omitted_fmt, k_empty_fmt);
        assert_eq!(k_omitted_fmt.format, "_default");
        assert_ne!(k_omitted_fmt, k_literal_default);

        // Invalid format values bypass cache (raw, >16 chars, non-alphanumeric).
        for bad_fmt in ["raw", "RAW", "_default", "mp-3", "mp/3", "abcdefghijklmnopq"] {
            assert!(
                extract_transcode_key(
                    "stream",
                    "http://navi:4533",
                    &pairs(&[("id", "s1"), ("format", bad_fmt), ("u", "alice")]),
                    None,
                )
                .is_none(),
                "expected invalid format {bad_fmt:?} to bypass cache"
            );
        }

        // Missing or duplicated `u` in query-auth mode bypasses cache.
        assert!(extract_transcode_key(
            "stream",
            "http://navi:4533",
            &pairs(&[("id", "s1"), ("format", "mp3")]),
            None,
        )
        .is_none());
        assert!(extract_transcode_key(
            "stream",
            "http://navi:4533",
            &pairs(&[("id", "s1"), ("format", "mp3"), ("u", "alice"), ("u", "bob")]),
            None,
        )
        .is_none());

        // Duplicated `c` bypasses cache.
        assert!(extract_transcode_key(
            "stream",
            "http://navi:4533",
            &pairs(&[
                ("id", "s1"),
                ("format", "mp3"),
                ("u", "alice"),
                ("c", "Web"),
                ("c", "Mobile"),
            ]),
            None,
        )
        .is_none());

        // Authenticated user override in proxy-header mode takes precedence.
        let k_proxy = extract_transcode_key(
            "stream",
            "http://navi:4533",
            &pairs(&[("id", "s1"), ("format", "mp3"), ("c", "Soulbeet")]),
            Some("alice"),
        )
        .unwrap();
        assert_eq!(k_proxy.navidrome_user, "alice");
        assert_eq!(k_proxy.client_name, "Soulbeet");
    }

    #[tokio::test]
    async fn transcode_cache_isolates_users_in_proxy_auth_and_query_auth_and_isolates_clients() {
        use std::sync::atomic::Ordering;

        let audio = b"ALICE-PRIVATE-LIBRARY-AUDIO-0123456789".to_vec();
        let (base, counters) = start_mock_transcoding_navidrome(audio.clone(), None).await;

        // 1. Proxy-header auth mode: Alice caches `alice-only`, Bob (valid Soulbeet session)
        // MUST NOT receive Alice's cached audio; Bob hits upstream and gets Navidrome's denial.
        let db = crate::db::test_db::migrated().await;
        let alice = crate::models::user::User::create_in(&db, "alice", "pw")
            .await
            .unwrap();
        let bob = crate::models::user::User::create_in(&db, "bob", "pw")
            .await
            .unwrap();
        let key = Arc::new(crate::secret_key::SecretKey::new("k".repeat(32)));
        let alice_tok =
            crate::auth::create_token(&key, &alice.id, alice.credentials_version).unwrap();
        let bob_tok = crate::auth::create_token(&key, &bob.id, bob.credentials_version).unwrap();
        let proxy_app = router_with_proxy_auth(
            Some(base.clone()),
            Some("Remote-User".to_string()),
            db,
            key,
        );

        let acl_uri =
            "/api/navidrome-proxy/rest/stream?id=alice-only&format=mp3&maxBitRate=128&v=1.16.1&c=Soulbeet";
        let alice_resp = proxy_app
            .clone()
            .oneshot(
                Request::get(acl_uri)
                    .header("authorization", format!("Bearer {alice_tok}"))
                    .header(RANGE, "bytes=0-4")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(alice_resp.status(), StatusCode::PARTIAL_CONTENT);
        let alice_bytes = to_bytes(alice_resp.into_body(), usize::MAX).await.unwrap();
        assert_eq!(&alice_bytes[..], &audio[0..=4]);
        assert_eq!(counters.stream_hits.load(Ordering::SeqCst), 1);

        let bob_resp = proxy_app
            .oneshot(
                Request::get(acl_uri)
                    .header("authorization", format!("Bearer {bob_tok}"))
                    .header(RANGE, "bytes=0-4")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bob_resp.status(), StatusCode::OK);
        assert_eq!(bob_resp.headers()[CONTENT_TYPE], "application/json");
        let bob_bytes = to_bytes(bob_resp.into_body(), usize::MAX).await.unwrap();
        assert!(std::str::from_utf8(&bob_bytes).unwrap().contains("Access denied"));
        assert!(!bob_bytes.windows(5).any(|w| w == b"ALICE"));
        assert_eq!(counters.stream_hits.load(Ordering::SeqCst), 2);

        // 2. Subsonic query-auth mode: Alice caches `alice-only`, Bob (`u=bob`) MUST NOT read
        // Alice's cached transcode.
        let query_cache = Arc::new(TranscodeCache::new());
        let query_app = router_with_transcode_cache(Some(base.clone()), Arc::clone(&query_cache));
        let alice_q_resp = query_app
            .clone()
            .oneshot(
                Request::get(format!(
                    "/api/navidrome-proxy/rest/stream?id=alice-only&format=mp3&maxBitRate=128&{AUTH_QS}"
                ))
                .header(RANGE, "bytes=0-4")
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(alice_q_resp.status(), StatusCode::PARTIAL_CONTENT);
        let _ = to_bytes(alice_q_resp.into_body(), usize::MAX).await.unwrap();
        assert_eq!(counters.stream_hits.load(Ordering::SeqCst), 3);

        let bob_q_resp = query_app
            .clone()
            .oneshot(
                Request::get(
                    "/api/navidrome-proxy/rest/stream?id=alice-only&format=mp3&maxBitRate=128&u=bob&t=validbob&s=salt&v=1.16.1&c=Soulbeet&f=json",
                )
                .header(RANGE, "bytes=0-4")
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bob_q_resp.status(), StatusCode::OK);
        assert_eq!(bob_q_resp.headers()[CONTENT_TYPE], "application/json");
        let bob_q_bytes = to_bytes(bob_q_resp.into_body(), usize::MAX).await.unwrap();
        assert!(std::str::from_utf8(&bob_q_bytes).unwrap().contains("Access denied"));
        assert!(!bob_q_bytes.windows(5).any(|w| w == b"ALICE"));
        assert_eq!(counters.stream_hits.load(Ordering::SeqCst), 4);

        // 3. Per-player transcode isolation: distinct `c` client names MUST NOT cross-serve.
        let web_resp = query_app
            .clone()
            .oneshot(
                Request::get(
                    "/api/navidrome-proxy/rest/stream?id=per-client&format=mp3&u=alice&t=ok&s=salt&v=1.16.1&c=WebPlayer",
                )
                .header(RANGE, "bytes=0-15")
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(web_resp.status(), StatusCode::PARTIAL_CONTENT);
        let web_bytes = to_bytes(web_resp.into_body(), usize::MAX).await.unwrap();
        assert_eq!(&web_bytes[..], b"CLIENT:WebPlayer");

        let mobile_resp = query_app
            .oneshot(
                Request::get(
                    "/api/navidrome-proxy/rest/stream?id=per-client&format=mp3&u=alice&t=ok&s=salt&v=1.16.1&c=MobileApp",
                )
                .header(RANGE, "bytes=0-15")
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(mobile_resp.status(), StatusCode::PARTIAL_CONTENT);
        let mobile_bytes = to_bytes(mobile_resp.into_body(), usize::MAX).await.unwrap();
        assert_eq!(&mobile_bytes[..], b"CLIENT:MobileApp");
        assert_eq!(counters.stream_hits.load(Ordering::SeqCst), 6);
    }

    #[tokio::test]
    async fn transcode_cache_max_inflight_fills_saturation_bypasses_cleanly() {
        use std::sync::atomic::Ordering;

        let audio = b"SATURATION-TEST-AUDIO-BYTES-0123456789".to_vec();
        let started = Arc::new(tokio::sync::Notify::new());
        let release = Arc::new(tokio::sync::Notify::new());
        let (base, counters) = start_mock_transcoding_navidrome(
            audio.clone(),
            Some((Arc::clone(&started), Arc::clone(&release))),
        )
        .await;

        // Limit concurrent in-flight fills to 1.
        let cache = Arc::new(TranscodeCache::with_limits(
            1024 * 1024,
            512 * 1024,
            16,
            Duration::from_secs(1800),
            1,
        ));
        let app = router_with_transcode_cache(Some(base), Arc::clone(&cache));

        // Start fill #1 (holds the single in-flight slot while gated).
        let app1 = app.clone();
        let fill1 = tokio::spawn(async move {
            app1.oneshot(
                Request::get(format!(
                    "/api/navidrome-proxy/rest/stream?id=gated-1&format=mp3&{AUTH_QS}"
                ))
                .header(RANGE, "bytes=0-3")
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap()
        });
        started.notified().await;

        // Fill #2 arrives for a different song while max_inflight_fills (1) is saturated:
        // MUST bypass the cache cleanly and stream 200 OK directly from upstream without error!
        let bypass_resp = app
            .clone()
            .oneshot(
                Request::get(format!(
                    "/api/navidrome-proxy/rest/stream?id=ungated&format=mp3&{AUTH_QS}"
                ))
                .header(RANGE, "bytes=0-3")
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bypass_resp.status(), StatusCode::OK);
        let bypass_body = to_bytes(bypass_resp.into_body(), usize::MAX).await.unwrap();
        assert_eq!(&bypass_body[..], &audio[..]);
        assert_eq!(cache.entry_count(), 0, "bypassed stream must not populate cache");

        // Release fill #1 and confirm it completes normally.
        release.notify_one();
        let resp1 = fill1.await.unwrap();
        assert_eq!(resp1.status(), StatusCode::PARTIAL_CONTENT);
        let body1 = to_bytes(resp1.into_body(), usize::MAX).await.unwrap();
        assert_eq!(&body1[..], &audio[0..=3]);
        assert_eq!(cache.entry_count(), 1);
        assert_eq!(counters.stream_hits.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn transcode_cache_recovers_from_deleted_temp_file_enoent_with_upstream_206() {
        use std::sync::atomic::Ordering;

        let audio = b"ENOENT-RECOVERY-AUDIO-BYTES-0123456789ABCDEF".to_vec();
        let (base, counters) = start_mock_transcoding_navidrome(audio.clone(), None).await;
        let cache = Arc::new(TranscodeCache::new());
        let app = router_with_transcode_cache(Some(base.clone()), Arc::clone(&cache));

        let uri = format!("/api/navidrome-proxy/rest/stream?id=s-enoent&format=mp3&{AUTH_QS}");
        let r1 = app
            .clone()
            .oneshot(
                Request::get(&uri)
                    .header(RANGE, "bytes=0-3")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r1.status(), StatusCode::PARTIAL_CONTENT);
        let _ = to_bytes(r1.into_body(), usize::MAX).await.unwrap();
        assert_eq!(counters.stream_hits.load(Ordering::SeqCst), 1);
        assert_eq!(cache.entry_count(), 1);

        // Simulate external /tmp cleanup deleting the cached temp file out from under the cache.
        let key = extract_transcode_key(
            "stream",
            &base,
            &[
                ("id".to_string(), "s-enoent".to_string()),
                ("format".to_string(), "mp3".to_string()),
                ("u".to_string(), "alice".to_string()),
                ("c".to_string(), "Soulbeet".to_string()),
            ],
            None,
        )
        .unwrap();
        let old_path = cache.entry_path(&key).expect("entry cached");
        assert!(old_path.exists());
        std::fs::remove_file(&old_path).unwrap();
        assert!(!old_path.exists());

        // Next Range request MUST evict the broken entry, refetch upstream, and return 206!
        let r2 = app
            .oneshot(
                Request::get(&uri)
                    .header(RANGE, "bytes=4-15")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r2.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(r2.headers()[CACHE_CONTROL], "private, no-cache");
        let b2 = to_bytes(r2.into_body(), usize::MAX).await.unwrap();
        assert_eq!(&b2[..], &audio[4..=15]);
        assert_eq!(counters.stream_hits.load(Ordering::SeqCst), 2);
        assert_eq!(cache.entry_count(), 1);
        let new_path = cache.entry_path(&key).expect("entry refilled");
        assert!(new_path.exists());
    }

    #[test]
    fn sweep_stale_temp_dirs_removes_dead_pid_dirs_and_preserves_live_and_unrelated_dirs() {
        let root = std::env::temp_dir().join(format!("soulbeet-sweep-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();

        let current_pid = std::process::id();
        // Use a PID that is guaranteed not to exist on Linux (u32::MAX - 1).
        let dead_pid = u32::MAX - 1;
        let live_dir = root.join(format!("soulbeet-transcode-v1-{current_pid}-live"));
        let dead_dir = root.join(format!("soulbeet-transcode-v1-{dead_pid}-stale"));
        let unrelated_dir = root.join("some-other-app-temp");

        std::fs::create_dir_all(&live_dir).unwrap();
        std::fs::create_dir_all(&dead_dir).unwrap();
        std::fs::create_dir_all(&unrelated_dir).unwrap();
        std::fs::write(dead_dir.join("orphan.bin"), b"stale").unwrap();

        crate::navidrome_proxy_transcode::sweep_stale_temp_dirs_in(
            &root,
            current_pid,
            Duration::from_secs(0),
        );

        assert!(live_dir.exists(), "current process cache dir must be preserved");
        assert!(unrelated_dir.exists(), "unrelated dirs must never be touched");
        assert!(!dead_dir.exists(), "stale dead-PID cache dir must be swept");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn transcode_cache_invalidate_song_evicts_all_users_and_formats_for_song_only() {
        let audio = b"INVALIDATE-TEST-AUDIO-BYTES-0123456789".to_vec();
        let (base, _counters) = start_mock_transcoding_navidrome(audio, None).await;
        let cache = Arc::new(TranscodeCache::new());
        let app = router_with_transcode_cache(Some(base.clone()), Arc::clone(&cache));

        // Populate 3 entries for `song-del` across users & formats, plus 1 entry for `song-keep`.
        let uris = [
            "/api/navidrome-proxy/rest/stream?id=song-del&format=mp3&u=alice&t=ok&s=s&v=1.16.1&c=Web",
            "/api/navidrome-proxy/rest/stream?id=song-del&format=opus&u=bob&t=ok&s=s&v=1.16.1&c=Mobile",
            "/api/navidrome-proxy/rest/stream?id=song-keep&format=mp3&u=alice&t=ok&s=s&v=1.16.1&c=Web",
        ];
        for uri in uris {
            let resp = app
                .clone()
                .oneshot(
                    Request::get(uri)
                        .header(RANGE, "bytes=0-1")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::PARTIAL_CONTENT);
            let _ = to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        }
        assert_eq!(cache.entry_count(), 3);

        let keep_key = extract_transcode_key(
            "stream",
            &base,
            &[
                ("id".to_string(), "song-keep".to_string()),
                ("format".to_string(), "mp3".to_string()),
                ("u".to_string(), "alice".to_string()),
                ("c".to_string(), "Web".to_string()),
            ],
            None,
        )
        .unwrap();
        let del_key = extract_transcode_key(
            "stream",
            &base,
            &[
                ("id".to_string(), "song-del".to_string()),
                ("format".to_string(), "mp3".to_string()),
                ("u".to_string(), "alice".to_string()),
                ("c".to_string(), "Web".to_string()),
            ],
            None,
        )
        .unwrap();
        let keep_path = cache.entry_path(&keep_key).unwrap();
        let del_path = cache.entry_path(&del_key).unwrap();
        assert!(keep_path.exists());
        assert!(del_path.exists());

        cache.invalidate_song("song-del");

        assert_eq!(cache.entry_count(), 1);
        assert!(keep_path.exists(), "other songs must remain intact");
        assert!(!del_path.exists(), "invalidated song temp file must be removed");
        assert!(cache.entry_path(&del_key).is_none());
        assert!(cache.entry_path(&keep_key).is_some());
    }

    #[tokio::test]
    async fn transcode_cache_streams_open_upstream_response_on_concurrent_passthrough_instead_of_502() {
        let audio = b"PASSTHROUGH-RECOVERY-AUDIO-BYTES-0123456789".to_vec();
        let started = Arc::new(tokio::sync::Notify::new());
        let release = Arc::new(tokio::sync::Notify::new());
        let (base, _counters) = start_mock_transcoding_navidrome(
            audio.clone(),
            Some((Arc::clone(&started), Arc::clone(&release))),
        )
        .await;
        let cache = Arc::new(TranscodeCache::new());
        let app = router_with_transcode_cache(Some(base.clone()), Arc::clone(&cache));

        let key = extract_transcode_key(
            "stream",
            &base,
            &[
                ("id".to_string(), "s-pt-race".to_string()),
                ("format".to_string(), "mp3".to_string()),
                ("u".to_string(), "alice".to_string()),
                ("c".to_string(), "Soulbeet".to_string()),
            ],
            None,
        )
        .unwrap();

        // Simulate leader #1 holding the inflight slot, then dropping as PassThrough so request A
        // wakes up with `inflight_guard = None` and proceeds to upstream.
        let leader1 = match cache.lookup_or_claim(&key, true) {
            CacheLookup::Claimed(g) => g,
            _ => panic!("expected Claimed for leader1"),
        };

        let uri = format!("/api/navidrome-proxy/rest/stream?id=s-pt-race&format=mp3&{AUTH_QS}");
        let req_task = tokio::spawn({
            let app = app.clone();
            async move {
                app.oneshot(
                    Request::get(&uri)
                        .header(RANGE, "bytes=0-3")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap()
            }
        });

        // Give req_task time to verify ping and attach as a waiter on leader1.
        tokio::time::sleep(Duration::from_millis(40)).await;
        // Leader #1 completes with PassThrough!
        drop(leader1);

        // Wait until req_task reaches upstream /rest/stream (now holding no inflight_guard).
        started.notified().await;

        // While req_task is awaiting upstream, leader #2 claims the inflight slot.
        let leader2 = match cache.lookup_or_claim(&key, true) {
            CacheLookup::Claimed(g) => g,
            _ => panic!("expected Claimed for leader2"),
        };

        // Release upstream so req_task receives a valid `upstream_resp` and enters post-upstream
        // `lookup_or_claim`, hitting `CacheLookup::Inflight(rx_leader2)`!
        release.notify_one();
        tokio::time::sleep(Duration::from_millis(40)).await;

        // Leader #2 now ends in PassThrough! req_task MUST stream its already-open `upstream_resp`
        // cleanly with 200 OK instead of returning a spurious 502 Bad Gateway!
        drop(leader2);

        let resp = req_task.await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        assert_eq!(&body[..], &audio[..]);
    }

    #[tokio::test]
    async fn transcode_cache_uses_sha256_content_etag_distinguishing_same_size_payloads() {
        let payload_a = b"CONTENT-HASH-AUDIO-PAYLOAD-AAAA-0123456789".to_vec();
        let payload_b = b"CONTENT-HASH-AUDIO-PAYLOAD-BBBB-0123456789".to_vec();
        assert_eq!(payload_a.len(), payload_b.len());

        let (base_a, _) = start_mock_transcoding_navidrome(payload_a.clone(), None).await;
        let (base_b, _) = start_mock_transcoding_navidrome(payload_b.clone(), None).await;
        let app_a = router_with_transcode_cache(Some(base_a), Arc::new(TranscodeCache::new()));
        let app_b = router_with_transcode_cache(Some(base_b), Arc::new(TranscodeCache::new()));

        let uri = format!("/api/navidrome-proxy/rest/stream?id=same-id&format=mp3&{AUTH_QS}");
        let resp_a = app_a
            .oneshot(
                Request::get(&uri)
                    .header(RANGE, "bytes=0-1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let resp_b = app_b
            .oneshot(
                Request::get(&uri)
                    .header(RANGE, "bytes=0-1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        let etag_a = resp_a.headers()[ETAG].to_str().unwrap().to_string();
        let etag_b = resp_b.headers()[ETAG].to_str().unwrap().to_string();
        assert_ne!(etag_a, etag_b, "content-hashed ETag must differ for distinct bytes of same length");

        use sha2::{Digest, Sha256};
        let expected_hex: String = Sha256::digest(&payload_a)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(etag_a, format!("\"{expected_hex}\""));
    }

    #[test]
    fn extract_auth_cache_key_validates_params_and_bounds_cache_capacity() {
        use crate::navidrome_proxy_transcode::MAX_AUTH_CACHE_ENTRIES;

        let pairs = |raw: &[(&str, &str)]| -> Vec<(String, String)> {
            raw.iter()
                .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                .collect()
        };

        // Missing/empty u or incomplete credential pair returns None.
        assert!(extract_auth_cache_key("http://navi:4533", &pairs(&[("t", "tok"), ("s", "salt")])).is_none());
        assert!(extract_auth_cache_key("http://navi:4533", &pairs(&[("u", ""), ("p", "secret")])).is_none());
        assert!(extract_auth_cache_key("http://navi:4533", &pairs(&[("u", "   "), ("p", "secret")])).is_none());
        assert!(extract_auth_cache_key("http://navi:4533", &pairs(&[("u", "alice"), ("t", "tok")])).is_none());
        assert!(extract_auth_cache_key("http://navi:4533", &pairs(&[("u", "alice"), ("s", "salt")])).is_none());
        assert!(extract_auth_cache_key("http://navi:4533", &pairs(&[("u", "alice"), ("t", ""), ("s", "salt")])).is_none());

        // Any duplicated u/t/s/p returns None.
        assert!(extract_auth_cache_key("http://navi:4533", &pairs(&[("u", "alice"), ("u", "bob"), ("p", "pw")])).is_none());
        assert!(extract_auth_cache_key("http://navi:4533", &pairs(&[("u", "alice"), ("t", "a"), ("t", "b"), ("s", "s")])).is_none());
        assert!(extract_auth_cache_key("http://navi:4533", &pairs(&[("u", "alice"), ("t", "a"), ("s", "s1"), ("s", "s2")])).is_none());
        assert!(extract_auth_cache_key("http://navi:4533", &pairs(&[("u", "alice"), ("p", "p1"), ("p", "p2")])).is_none());

        // Trailing slash normalization on upstream_base matches; non-auth params are ignored.
        let k1 = extract_auth_cache_key(
            "http://navi:4533/",
            &pairs(&[("u", "alice"), ("t", "tok"), ("s", "salt"), ("id", "s1")]),
        )
        .unwrap();
        let k2 = extract_auth_cache_key(
            "http://navi:4533",
            &pairs(&[("u", "alice"), ("t", "tok"), ("s", "salt"), ("id", "s2")]),
        )
        .unwrap();
        assert_eq!(k1, k2);

        // Distinct upstreams, credentials, and field-boundary splits never collide.
        let k_other_base = extract_auth_cache_key(
            "http://other:4533",
            &pairs(&[("u", "alice"), ("t", "tok"), ("s", "salt")]),
        )
        .unwrap();
        assert_ne!(k1, k_other_base);

        let k_split_a = extract_auth_cache_key("http://navi:4533", &pairs(&[("u", "ab"), ("p", "c")])).unwrap();
        let k_split_b = extract_auth_cache_key("http://navi:4533", &pairs(&[("u", "a"), ("p", "bc")])).unwrap();
        assert_ne!(k_split_a, k_split_b);

        // Bounded capacity evicts oldest/soonest-expiring entry when full.
        let cache = TranscodeCache::new();
        for i in 0..(MAX_AUTH_CACHE_ENTRIES + 8) {
            let user = format!("user-{i}");
            let k = extract_auth_cache_key("http://navi:4533", &pairs(&[("u", &user), ("p", "pw")])).unwrap();
            cache.record_auth_verified(k);
        }
        assert_eq!(cache.auth_cache_len(), MAX_AUTH_CACHE_ENTRIES);
    }

    #[tokio::test]
    async fn warmup_range_0_1_fills_transcode_cache_and_subsequent_playback_incurs_zero_pings() {
        use std::sync::atomic::Ordering;

        let audio = b"WARMUP-TRANSCODE-MP3-PAYLOAD-0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ".to_vec();
        let (base, counters) = start_mock_transcoding_navidrome(audio.clone(), None).await;
        let cache = Arc::new(TranscodeCache::new());
        let app = router_with_transcode_cache(Some(base), Arc::clone(&cache));

        let uri = format!(
            "/api/navidrome-proxy/rest/stream?id=s-warmup&format=mp3&maxBitRate=320&{AUTH_QS}"
        );

        // 1. Warm-up probe: Range: bytes=0-1 on cold cache fills transcode cache (1 stream hit, 0 pings).
        let warmup = app
            .clone()
            .oneshot(
                Request::get(&uri)
                    .header(RANGE, "bytes=0-1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(warmup.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(
            warmup.headers()[CONTENT_RANGE],
            format!("bytes 0-1/{}", audio.len())
        );
        assert_eq!(warmup.headers()[CONTENT_LENGTH], "2");
        let warmup_body = to_bytes(warmup.into_body(), usize::MAX).await.unwrap();
        assert_eq!(&warmup_body[..], &audio[0..=1]);
        assert_eq!(counters.stream_hits.load(Ordering::SeqCst), 1);
        assert_eq!(counters.ping_hits.load(Ordering::SeqCst), 0);
        assert_eq!(cache.entry_count(), 1);

        // 2. Playback start (Range: bytes=0-) hits cache with 0 upstream stream hits and 0 pings.
        let play_full = app
            .clone()
            .oneshot(
                Request::get(&uri)
                    .header(RANGE, "bytes=0-")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(play_full.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(
            play_full.headers()[CONTENT_RANGE],
            format!("bytes 0-{}/{}", audio.len() - 1, audio.len())
        );
        let full_body = to_bytes(play_full.into_body(), usize::MAX).await.unwrap();
        assert_eq!(&full_body[..], &audio[..]);
        assert_eq!(counters.stream_hits.load(Ordering::SeqCst), 1);
        assert_eq!(counters.ping_hits.load(Ordering::SeqCst), 0);

        // 3. Subsequent seek range (Range: bytes=2-15) hits cache with 0 upstream hits and 0 pings.
        let seek_resp = app
            .clone()
            .oneshot(
                Request::get(&uri)
                    .header(RANGE, "bytes=2-15")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(seek_resp.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(
            seek_resp.headers()[CONTENT_RANGE],
            format!("bytes 2-15/{}", audio.len())
        );
        let seek_body = to_bytes(seek_resp.into_body(), usize::MAX).await.unwrap();
        assert_eq!(&seek_body[..], &audio[2..=15]);
        assert_eq!(counters.stream_hits.load(Ordering::SeqCst), 1);
        assert_eq!(counters.ping_hits.load(Ordering::SeqCst), 0);

        // 4. HEAD probe on cached entry also skips ping within TTL.
        let head_resp = app
            .oneshot(Request::head(&uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(head_resp.status(), StatusCode::OK);
        assert_eq!(head_resp.headers()[CONTENT_LENGTH], audio.len().to_string());
        assert_eq!(counters.stream_hits.load(Ordering::SeqCst), 1);
        assert_eq!(counters.ping_hits.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn transcode_auth_cache_skips_ping_before_ttl_and_revalidates_after_expiry() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

        let audio = b"TTL-AUTH-CACHE-SECRET-AUDIO-0123456789ABCDEF".to_vec();
        let reject_auth = Arc::new(AtomicBool::new(false));
        let ping_hits = Arc::new(AtomicUsize::new(0));
        let stream_hits = Arc::new(AtomicUsize::new(0));

        let upstream_app = Router::new().route(
            "/rest/{*endpoint}",
            get({
                let audio = audio.clone();
                let reject_auth = Arc::clone(&reject_auth);
                let ping_hits = Arc::clone(&ping_hits);
                let stream_hits = Arc::clone(&stream_hits);
                move |Path(endpoint): Path<String>| {
                    let audio = audio.clone();
                    let reject_auth = Arc::clone(&reject_auth);
                    let ping_hits = Arc::clone(&ping_hits);
                    let stream_hits = Arc::clone(&stream_hits);
                    async move {
                        let canonical = endpoint.strip_suffix(".view").unwrap_or(&endpoint);
                        match canonical {
                            "ping" => {
                                ping_hits.fetch_add(1, Ordering::SeqCst);
                                if reject_auth.load(Ordering::SeqCst) {
                                    (
                                        StatusCode::OK,
                                        [(CONTENT_TYPE, "application/json")],
                                        r#"{"subsonic-response":{"status":"failed","version":"1.16.1","error":{"code":40,"message":"Token revoked"}}}"#,
                                    )
                                        .into_response()
                                } else {
                                    (
                                        StatusCode::OK,
                                        [(CONTENT_TYPE, "application/json")],
                                        r#"{"subsonic-response":{"status":"ok","version":"1.16.1"}}"#,
                                    )
                                        .into_response()
                                }
                            }
                            "stream" => {
                                stream_hits.fetch_add(1, Ordering::SeqCst);
                                let chunks = vec![Ok::<_, std::io::Error>(
                                    axum::body::Bytes::from(audio),
                                )];
                                Response::builder()
                                    .status(StatusCode::OK)
                                    .header(CONTENT_TYPE, "audio/mpeg")
                                    .header(ACCEPT_RANGES, "none")
                                    .body(Body::from_stream(futures::stream::iter(chunks)))
                                    .unwrap()
                            }
                            _ => StatusCode::NOT_FOUND.into_response(),
                        }
                    }
                }
            }),
        );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, upstream_app).await.unwrap();
        });
        let base = format!("http://{addr}");

        let cache = Arc::new(TranscodeCache::new().with_auth_cache_ttl(Duration::from_millis(40)));
        let app = router_with_transcode_cache(Some(base), Arc::clone(&cache));
        let uri = format!("/api/navidrome-proxy/rest/stream?id=s-ttl&format=mp3&{AUTH_QS}");

        // 1. Cold miss fills transcode cache and seeds auth cache.
        let r1 = app
            .clone()
            .oneshot(
                Request::get(&uri)
                    .header(RANGE, "bytes=0-1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r1.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(stream_hits.load(Ordering::SeqCst), 1);
        assert_eq!(ping_hits.load(Ordering::SeqCst), 0);

        // 2. Immediate follow-up before TTL expires skips /rest/ping.
        let r2 = app
            .clone()
            .oneshot(
                Request::get(&uri)
                    .header(RANGE, "bytes=2-5")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r2.status(), StatusCode::PARTIAL_CONTENT);
        let b2 = to_bytes(r2.into_body(), usize::MAX).await.unwrap();
        assert_eq!(&b2[..], &audio[2..=5]);
        assert_eq!(stream_hits.load(Ordering::SeqCst), 1);
        assert_eq!(ping_hits.load(Ordering::SeqCst), 0);

        // 3. Wait past auth TTL; next hit must re-ping upstream and re-seed auth cache.
        tokio::time::sleep(Duration::from_millis(60)).await;
        let r3 = app
            .clone()
            .oneshot(
                Request::get(&uri)
                    .header(RANGE, "bytes=6-9")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r3.status(), StatusCode::PARTIAL_CONTENT);
        let b3 = to_bytes(r3.into_body(), usize::MAX).await.unwrap();
        assert_eq!(&b3[..], &audio[6..=9]);
        assert_eq!(stream_hits.load(Ordering::SeqCst), 1);
        assert_eq!(ping_hits.load(Ordering::SeqCst), 1);

        // 4. Immediate follow-up after re-seeding skips ping again.
        let r4 = app
            .clone()
            .oneshot(
                Request::get(&uri)
                    .header(RANGE, "bytes=10-13")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r4.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(ping_hits.load(Ordering::SeqCst), 1);

        // 5. Revoke credentials upstream and wait past TTL; cached audio must NOT leak.
        reject_auth.store(true, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(60)).await;
        let r5 = app
            .oneshot(
                Request::get(&uri)
                    .header(RANGE, "bytes=0-15")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r5.headers()[CONTENT_TYPE], "application/json");
        let b5 = to_bytes(r5.into_body(), usize::MAX).await.unwrap();
        let body_str = std::str::from_utf8(&b5).unwrap();
        assert!(body_str.contains("\"failed\""));
        assert!(!body_str.contains("SECRET-AUDIO"));
        assert_eq!(stream_hits.load(Ordering::SeqCst), 1);
        assert_eq!(ping_hits.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn transcode_auth_cache_isolates_invalid_credentials_from_cached_valid_user() {
        use std::sync::atomic::Ordering;

        let secret_audio = b"ALICE-CACHED-AUDIO-DO-NOT-LEAK-0123456789".to_vec();
        let (base, counters) = start_mock_transcoding_navidrome(secret_audio.clone(), None).await;
        let cache = Arc::new(TranscodeCache::new());
        let app = router_with_transcode_cache(Some(base), Arc::clone(&cache));

        let valid_uri = format!(
            "/api/navidrome-proxy/rest/stream?id=s-iso&format=mp3&maxBitRate=320&{AUTH_QS}"
        );

        // 1. Alice fills the transcode cache and seeds her valid credential hash.
        let fill = app
            .clone()
            .oneshot(
                Request::get(&valid_uri)
                    .header(RANGE, "bytes=0-1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(fill.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(counters.stream_hits.load(Ordering::SeqCst), 1);
        assert_eq!(counters.ping_hits.load(Ordering::SeqCst), 0);
        assert_eq!(cache.auth_cache_len(), 1);

        // 2. Wrong token for same user/song misses auth cache, pings upstream, is rejected,
        // and is NEVER cached.
        let bad_token_uri = "/api/navidrome-proxy/rest/stream?id=s-iso&format=mp3&maxBitRate=320&u=alice&t=invalid&s=salt&v=1.16.1&c=Soulbeet";
        for expected_pings in [1usize, 2usize] {
            let resp = app
                .clone()
                .oneshot(
                    Request::get(bad_token_uri)
                        .header(RANGE, "bytes=0-10")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(resp.headers()[CONTENT_TYPE], "application/json");
            let body = to_bytes(resp.into_body(), usize::MAX).await.unwrap();
            assert!(std::str::from_utf8(&body).unwrap().contains("\"failed\""));
            assert!(!body.windows(12).any(|w| w == b"ALICE-CACHED"));
            assert_eq!(counters.ping_hits.load(Ordering::SeqCst), expected_pings);
        }

        // 3. Wrong password for same user/song also pings and is rejected.
        let bad_pass_uri = "/api/navidrome-proxy/rest/stream?id=s-iso&format=mp3&maxBitRate=320&u=alice&p=wrong&v=1.16.1&c=Soulbeet";
        let resp_pw = app
            .clone()
            .oneshot(
                Request::get(bad_pass_uri)
                    .header(RANGE, "bytes=0-10")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp_pw.headers()[CONTENT_TYPE], "application/json");
        let body_pw = to_bytes(resp_pw.into_body(), usize::MAX).await.unwrap();
        assert!(std::str::from_utf8(&body_pw).unwrap().contains("\"failed\""));
        assert!(!body_pw.windows(12).any(|w| w == b"ALICE-CACHED"));
        assert_eq!(counters.ping_hits.load(Ordering::SeqCst), 3);

        // 4. Different salt for same user/token misses Alice's cached key (pings upstream).
        let diff_salt_uri = "/api/navidrome-proxy/rest/stream?id=s-iso&format=mp3&maxBitRate=320&u=alice&t=tok&s=other-salt&v=1.16.1&c=Soulbeet";
        let _ = app
            .clone()
            .oneshot(
                Request::get(diff_salt_uri)
                    .header(RANGE, "bytes=0-3")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(counters.ping_hits.load(Ordering::SeqCst), 4);

        // 5. Alice's original valid credentials still hit the auth cache with 0 extra pings.
        let valid_again = app
            .oneshot(
                Request::get(&valid_uri)
                    .header(RANGE, "bytes=2-9")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(valid_again.status(), StatusCode::PARTIAL_CONTENT);
        let body_ok = to_bytes(valid_again.into_body(), usize::MAX).await.unwrap();
        assert_eq!(&body_ok[..], &secret_audio[2..=9]);
        assert_eq!(counters.ping_hits.load(Ordering::SeqCst), 4);
        assert_eq!(counters.stream_hits.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn warmup_range_0_1_mid_fill_client_abort_does_not_wedge_single_flight() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        // Part A: Client aborts while upstream response headers are still pending (before spawn_fill).
        let audio_a = b"ABORT-BEFORE-HEADERS-AUDIO-PAYLOAD-0123456789".to_vec();
        let started_a = Arc::new(tokio::sync::Notify::new());
        let release_a = Arc::new(tokio::sync::Notify::new());
        let (base_a, counters_a) = start_mock_transcoding_navidrome(
            audio_a.clone(),
            Some((Arc::clone(&started_a), Arc::clone(&release_a))),
        )
        .await;
        let cache_a = Arc::new(TranscodeCache::new());
        let app_a = router_with_transcode_cache(Some(base_a), Arc::clone(&cache_a));
        let uri_a = format!("/api/navidrome-proxy/rest/stream?id=s-abort-a&format=mp3&{AUTH_QS}");

        let warmup_handle_a = tokio::spawn({
            let app = app_a.clone();
            let uri = uri_a.clone();
            async move {
                app.oneshot(
                    Request::get(&uri)
                        .header(RANGE, "bytes=0-1")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
            }
        });
        started_a.notified().await;
        // Drop/abort the warm-up request while upstream is still blocked before headers.
        warmup_handle_a.abort();
        let _ = warmup_handle_a.await;
        // Release the aborted upstream handler and allow the next request through.
        release_a.notify_one();

        let play_handle_a = tokio::spawn({
            let app = app_a.clone();
            let uri = uri_a.clone();
            async move {
                app.oneshot(
                    Request::get(&uri)
                        .header(RANGE, "bytes=0-")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap()
            }
        });
        started_a.notified().await;
        release_a.notify_one();
        let play_resp_a = play_handle_a.await.unwrap();
        assert_eq!(play_resp_a.status(), StatusCode::PARTIAL_CONTENT);
        let play_body_a = to_bytes(play_resp_a.into_body(), usize::MAX).await.unwrap();
        assert_eq!(&play_body_a[..], &audio_a[..]);
        assert_eq!(counters_a.stream_hits.load(Ordering::SeqCst), 2);
        assert_eq!(cache_a.entry_count(), 1);

        // Part B: Client aborts mid-body while background spawn_fill is streaming chunks.
        let chunk1 = b"MID-BODY-CHUNK-ONE-".to_vec();
        let chunk2 = b"MID-BODY-CHUNK-TWO-0123456789".to_vec();
        let mut full_b = chunk1.clone();
        full_b.extend_from_slice(&chunk2);

        let chunk1_sent = Arc::new(tokio::sync::Notify::new());
        let release_chunk2 = Arc::new(tokio::sync::Notify::new());
        let stream_hits_b = Arc::new(AtomicUsize::new(0));

        let upstream_b = Router::new().route(
            "/rest/{*endpoint}",
            get({
                let chunk1 = chunk1.clone();
                let chunk2 = chunk2.clone();
                let chunk1_sent = Arc::clone(&chunk1_sent);
                let release_chunk2 = Arc::clone(&release_chunk2);
                let stream_hits_b = Arc::clone(&stream_hits_b);
                move |Path(endpoint): Path<String>| {
                    let chunk1 = chunk1.clone();
                    let chunk2 = chunk2.clone();
                    let chunk1_sent = Arc::clone(&chunk1_sent);
                    let release_chunk2 = Arc::clone(&release_chunk2);
                    let stream_hits_b = Arc::clone(&stream_hits_b);
                    async move {
                        let canonical = endpoint.strip_suffix(".view").unwrap_or(&endpoint);
                        if canonical == "ping" {
                            return (
                                StatusCode::OK,
                                [(CONTENT_TYPE, "application/json")],
                                r#"{"subsonic-response":{"status":"ok","version":"1.16.1"}}"#,
                            )
                                .into_response();
                        }
                        stream_hits_b.fetch_add(1, Ordering::SeqCst);
                        let body_stream = futures::stream::unfold(
                            (0u8, chunk1, chunk2, chunk1_sent, release_chunk2),
                            |(step, c1, c2, sent, rel)| async move {
                                match step {
                                    0 => {
                                        sent.notify_one();
                                        Some((
                                            Ok::<_, std::io::Error>(axum::body::Bytes::from(c1)),
                                            (1, Vec::new(), c2, sent, rel),
                                        ))
                                    }
                                    1 => {
                                        rel.notified().await;
                                        Some((
                                            Ok::<_, std::io::Error>(axum::body::Bytes::from(c2)),
                                            (2, Vec::new(), Vec::new(), sent, rel),
                                        ))
                                    }
                                    _ => None,
                                }
                            },
                        );
                        Response::builder()
                            .status(StatusCode::OK)
                            .header(CONTENT_TYPE, "audio/mpeg")
                            .header(ACCEPT_RANGES, "none")
                            .body(Body::from_stream(body_stream))
                            .unwrap()
                    }
                }
            }),
        );

        let listener_b = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr_b = listener_b.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener_b, upstream_b).await.unwrap();
        });
        let base_b = format!("http://{addr_b}");
        let cache_b = Arc::new(TranscodeCache::new());
        let app_b = router_with_transcode_cache(Some(base_b), Arc::clone(&cache_b));
        let uri_b = format!("/api/navidrome-proxy/rest/stream?id=s-abort-b&format=mp3&{AUTH_QS}");

        let warmup_handle_b = tokio::spawn({
            let app = app_b.clone();
            let uri = uri_b.clone();
            async move {
                app.oneshot(
                    Request::get(&uri)
                        .header(RANGE, "bytes=0-1")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
            }
        });
        // Wait until upstream headers + chunk 1 have been consumed by spawn_fill.
        chunk1_sent.notified().await;
        tokio::time::sleep(Duration::from_millis(20)).await;
        // Abort the warm-up client while spawn_fill is still streaming chunk 2.
        warmup_handle_b.abort();
        let _ = warmup_handle_b.await;

        // Start playback request while fill is in-flight, then release chunk 2.
        let play_handle_b = tokio::spawn({
            let app = app_b.clone();
            let uri = uri_b.clone();
            async move {
                app.oneshot(
                    Request::get(&uri)
                        .header(RANGE, "bytes=0-")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap()
            }
        });
        tokio::time::sleep(Duration::from_millis(20)).await;
        release_chunk2.notify_one();

        let play_resp_b = tokio::time::timeout(Duration::from_secs(5), play_handle_b)
            .await
            .expect("playback must not wedge after mid-fill warm-up abort")
            .unwrap();
        assert_eq!(play_resp_b.status(), StatusCode::PARTIAL_CONTENT);
        let play_body_b = to_bytes(play_resp_b.into_body(), usize::MAX).await.unwrap();
        assert_eq!(&play_body_b[..], &full_b[..]);
        assert_eq!(stream_hits_b.load(Ordering::SeqCst), 1);
        assert_eq!(cache_b.entry_count(), 1);
    }

    #[tokio::test]
    async fn warmup_range_0_1_raw_seekable_stream_passes_through_without_caching_or_ping() {
        use std::sync::atomic::Ordering;

        let audio = b"RAW-SEEKABLE-FLAC-PAYLOAD-0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ".to_vec();
        let (base, counters) = start_mock_transcoding_navidrome(audio.clone(), None).await;
        let cache = Arc::new(TranscodeCache::new());
        let app = router_with_transcode_cache(Some(base), Arc::clone(&cache));

        // Omitted format= (raw seekable stream) with upstream 206 support.
        let raw_uri = format!("/api/navidrome-proxy/rest/stream?id=navidrome-hit&{AUTH_QS}");
        let warmup = app
            .clone()
            .oneshot(
                Request::get(&raw_uri)
                    .header(RANGE, "bytes=0-1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(warmup.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(
            warmup.headers()[CONTENT_RANGE],
            format!("bytes 0-1/{}", audio.len())
        );
        assert_eq!(warmup.headers()[CONTENT_LENGTH], "2");
        let warmup_body = to_bytes(warmup.into_body(), usize::MAX).await.unwrap();
        assert_eq!(&warmup_body[..], &audio[0..=1]);
        assert_eq!(cache.entry_count(), 0);
        assert_eq!(cache.auth_cache_len(), 0);
        assert_eq!(counters.stream_hits.load(Ordering::SeqCst), 1);
        assert_eq!(counters.ping_hits.load(Ordering::SeqCst), 0);

        // Follow-up playback request also streams directly from upstream without transcode cache or ping.
        let play = app
            .oneshot(
                Request::get(&raw_uri)
                    .header(RANGE, "bytes=0-")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(play.status(), StatusCode::PARTIAL_CONTENT);
        let play_body = to_bytes(play.into_body(), usize::MAX).await.unwrap();
        assert_eq!(&play_body[..], &audio[..]);
        assert_eq!(cache.entry_count(), 0);
        assert_eq!(cache.auth_cache_len(), 0);
        assert_eq!(counters.stream_hits.load(Ordering::SeqCst), 2);
        assert_eq!(counters.ping_hits.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn omitted_format_player_level_transcode_caches_non_seekable_and_passes_through_seekable() {
        use std::sync::atomic::Ordering;

        let audio = b"PLAYER-LEVEL-TRANSCODE-AUDIO-PAYLOAD-0123456789ABCDEF".to_vec();
        let (base, counters) = start_mock_transcoding_navidrome(audio.clone(), None).await;
        let cache = Arc::new(TranscodeCache::new());
        let app = router_with_transcode_cache(Some(base), Arc::clone(&cache));

        // 1. Omitted `format` with non-seekable player-level transcode (200 OK + Accept-Ranges: none)
        //    MUST be cached and answered with exact 206 Partial Content.
        let omitted_uri = format!("/api/navidrome-proxy/rest/stream?id=s-player-tx&{AUTH_QS}");
        let probe = app
            .clone()
            .oneshot(
                Request::get(&omitted_uri)
                    .header(RANGE, "bytes=0-1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(probe.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(probe.headers()[ACCEPT_RANGES], "bytes");
        assert_eq!(
            probe.headers()[CONTENT_RANGE],
            format!("bytes 0-1/{}", audio.len())
        );
        let probe_body = to_bytes(probe.into_body(), usize::MAX).await.unwrap();
        assert_eq!(&probe_body[..], &audio[0..=1]);
        assert_eq!(counters.stream_hits.load(Ordering::SeqCst), 1);
        assert_eq!(cache.entry_count(), 1);

        // 2. Subsequent seek with empty `format=` hits the same `_default` cached entry (0 extra upstream hits).
        let empty_fmt_uri =
            format!("/api/navidrome-proxy/rest/stream?id=s-player-tx&format=&{AUTH_QS}");
        let seek = app
            .clone()
            .oneshot(
                Request::get(&empty_fmt_uri)
                    .header(RANGE, "bytes=7-19")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(seek.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(
            seek.headers()[CONTENT_RANGE],
            format!("bytes 7-19/{}", audio.len())
        );
        let seek_body = to_bytes(seek.into_body(), usize::MAX).await.unwrap();
        assert_eq!(&seek_body[..], &audio[7..=19]);
        assert_eq!(counters.stream_hits.load(Ordering::SeqCst), 1);
        assert_eq!(counters.ping_hits.load(Ordering::SeqCst), 0);

        // 3. Omitted `format` on a seekable raw file (200 OK with Accept-Ranges: bytes + Content-Length,
        //    no Range header) passes straight through without populating the cache.
        let raw_uri = format!("/api/navidrome-proxy/rest/stream?id=navidrome-hit&{AUTH_QS}");
        let raw_200 = app
            .clone()
            .oneshot(Request::get(&raw_uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(raw_200.status(), StatusCode::OK);
        assert_eq!(raw_200.headers()[ACCEPT_RANGES], "bytes");
        assert_eq!(raw_200.headers()[CONTENT_LENGTH], audio.len().to_string());
        let raw_200_body = to_bytes(raw_200.into_body(), usize::MAX).await.unwrap();
        assert_eq!(&raw_200_body[..], &audio[..]);
        assert_eq!(cache.entry_count(), 1, "seekable raw 200 must not be cached");
        assert_eq!(counters.stream_hits.load(Ordering::SeqCst), 2);
        assert_eq!(counters.ping_hits.load(Ordering::SeqCst), 0);

        // 4. Omitted `format` on a seekable raw file with Range returns upstream 206 directly without caching.
        let raw_206 = app
            .oneshot(
                Request::get(&raw_uri)
                    .header(RANGE, "bytes=2-9")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(raw_206.status(), StatusCode::PARTIAL_CONTENT);
        let raw_206_body = to_bytes(raw_206.into_body(), usize::MAX).await.unwrap();
        assert_eq!(&raw_206_body[..], &audio[2..=9]);
        assert_eq!(cache.entry_count(), 1, "seekable raw 206 must not be cached");
        assert_eq!(counters.stream_hits.load(Ordering::SeqCst), 3);
        assert_eq!(counters.ping_hits.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn head_during_inflight_fill_waits_and_serves_cached_entry_without_duplicate_upstream() {
        use std::sync::atomic::Ordering;

        let audio = b"HEAD-INFLIGHT-COALESCED-AUDIO-PAYLOAD-0123456789".to_vec();

        // Part 1: Proxy-header auth mode.
        let started_p = Arc::new(tokio::sync::Notify::new());
        let release_p = Arc::new(tokio::sync::Notify::new());
        let (base_p, counters_p) = start_mock_transcoding_navidrome(
            audio.clone(),
            Some((Arc::clone(&started_p), Arc::clone(&release_p))),
        )
        .await;

        let db = crate::db::test_db::migrated().await;
        let alice = crate::models::user::User::create_in(&db, "alice", "pw")
            .await
            .unwrap();
        let key = Arc::new(crate::secret_key::SecretKey::new("k".repeat(32)));
        let token = crate::auth::create_token(&key, &alice.id, alice.credentials_version).unwrap();
        let proxy_app = router_with_proxy_auth(
            Some(base_p),
            Some("Remote-User".to_string()),
            db,
            key,
        );
        let proxy_uri = "/api/navidrome-proxy/rest/stream?id=s-head-proxy&v=1.16.1&c=Soulbeet";

        let get_task_p = tokio::spawn({
            let app = proxy_app.clone();
            let tok = token.clone();
            async move {
                app.oneshot(
                    Request::get(proxy_uri)
                        .header("authorization", format!("Bearer {tok}"))
                        .header(RANGE, "bytes=0-3")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap()
            }
        });
        started_p.notified().await;
        assert_eq!(counters_p.stream_hits.load(Ordering::SeqCst), 1);

        let head_task_p = tokio::spawn({
            let app = proxy_app.clone();
            let tok = token.clone();
            async move {
                app.oneshot(
                    Request::head(proxy_uri)
                        .header("authorization", format!("Bearer {tok}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap()
            }
        });
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert_eq!(
            counters_p.stream_hits.load(Ordering::SeqCst),
            1,
            "HEAD during inflight fill in proxy-auth mode must wait instead of hitting upstream"
        );
        release_p.notify_one();

        let (get_resp_p, head_resp_p) = tokio::join!(get_task_p, head_task_p);
        let get_resp_p = get_resp_p.unwrap();
        let head_resp_p = head_resp_p.unwrap();
        assert_eq!(get_resp_p.status(), StatusCode::PARTIAL_CONTENT);
        let get_body_p = to_bytes(get_resp_p.into_body(), usize::MAX).await.unwrap();
        assert_eq!(&get_body_p[..], &audio[0..=3]);

        assert_eq!(head_resp_p.status(), StatusCode::OK);
        assert_eq!(head_resp_p.headers()[ACCEPT_RANGES], "bytes");
        assert_eq!(
            head_resp_p.headers()[CONTENT_LENGTH],
            audio.len().to_string()
        );
        assert_eq!(head_resp_p.headers()[VARY], "Cookie, Authorization");
        assert!(head_resp_p.headers().contains_key(ETAG));
        let head_body_p = to_bytes(head_resp_p.into_body(), usize::MAX).await.unwrap();
        assert!(head_body_p.is_empty());
        assert_eq!(counters_p.stream_hits.load(Ordering::SeqCst), 1);
        assert_eq!(counters_p.ping_hits.load(Ordering::SeqCst), 0);

        // Part 2: Query-auth mode (including bad-auth isolation while inflight).
        let started_q = Arc::new(tokio::sync::Notify::new());
        let release_q = Arc::new(tokio::sync::Notify::new());
        let (base_q, counters_q) = start_mock_transcoding_navidrome(
            audio.clone(),
            Some((Arc::clone(&started_q), Arc::clone(&release_q))),
        )
        .await;
        let cache_q = Arc::new(TranscodeCache::new());
        let query_app = router_with_transcode_cache(Some(base_q), Arc::clone(&cache_q));
        let valid_uri = format!("/api/navidrome-proxy/rest/stream?id=s-head-query&{AUTH_QS}");
        let bad_uri = "/api/navidrome-proxy/rest/stream?id=s-head-query&u=alice&t=invalid&s=salt&v=1.16.1&c=Soulbeet";

        let get_task_q = tokio::spawn({
            let app = query_app.clone();
            let uri = valid_uri.clone();
            async move {
                app.oneshot(
                    Request::get(&uri)
                        .header(RANGE, "bytes=0-3")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap()
            }
        });
        started_q.notified().await;
        assert_eq!(counters_q.stream_hits.load(Ordering::SeqCst), 1);

        // Bad-auth HEAD while inflight must be rejected via /rest/ping without hitting /rest/stream.
        let bad_head = query_app
            .clone()
            .oneshot(Request::head(bad_uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(bad_head.status(), StatusCode::OK);
        assert_eq!(bad_head.headers()[CONTENT_TYPE], "application/json");
        assert!(to_bytes(bad_head.into_body(), usize::MAX).await.unwrap().is_empty());
        assert_eq!(counters_q.stream_hits.load(Ordering::SeqCst), 1);
        assert_eq!(counters_q.ping_hits.load(Ordering::SeqCst), 1);

        // Valid-auth HEAD while inflight verifies via /rest/ping, then waits on inflight fill.
        let head_task_q = tokio::spawn({
            let app = query_app.clone();
            let uri = valid_uri.clone();
            async move {
                app.oneshot(Request::head(&uri).body(Body::empty()).unwrap())
                    .await
                    .unwrap()
            }
        });
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert_eq!(
            counters_q.stream_hits.load(Ordering::SeqCst),
            1,
            "HEAD during inflight fill in query-auth mode must wait instead of hitting upstream"
        );
        release_q.notify_one();

        let (get_resp_q, head_resp_q) = tokio::join!(get_task_q, head_task_q);
        let get_resp_q = get_resp_q.unwrap();
        let head_resp_q = head_resp_q.unwrap();
        assert_eq!(get_resp_q.status(), StatusCode::PARTIAL_CONTENT);
        let get_body_q = to_bytes(get_resp_q.into_body(), usize::MAX).await.unwrap();
        assert_eq!(&get_body_q[..], &audio[0..=3]);

        assert_eq!(head_resp_q.status(), StatusCode::OK);
        assert_eq!(head_resp_q.headers()[ACCEPT_RANGES], "bytes");
        assert_eq!(
            head_resp_q.headers()[CONTENT_LENGTH],
            audio.len().to_string()
        );
        assert!(head_resp_q.headers().contains_key(ETAG));
        assert!(to_bytes(head_resp_q.into_body(), usize::MAX).await.unwrap().is_empty());
        assert_eq!(counters_q.stream_hits.load(Ordering::SeqCst), 1);
        assert_eq!(counters_q.ping_hits.load(Ordering::SeqCst), 2);
        assert_eq!(cache_q.entry_count(), 1);
    }
}
