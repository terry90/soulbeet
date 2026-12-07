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

use std::collections::HashSet;
use std::sync::LazyLock;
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
    Static(std::sync::Arc<HashSet<String>>),
    #[cfg(test)]
    Failing,
}

impl DiscoverySongLookup {
    async fn find_non_promoted(
        &self,
        song_ids: &[String],
        navidrome_username: Option<&str>,
    ) -> Result<HashSet<String>, String> {
        if song_ids.is_empty() {
            return Ok(HashSet::new());
        }
        match self {
            Self::Database => {
                crate::models::discovery_playlist::DiscoveryTrackRow::non_promoted_song_ids_in(
                    &crate::db::DB,
                    song_ids,
                    navidrome_username,
                )
                .await
            }
            #[cfg(test)]
            Self::Sqlite(pool) => {
                crate::models::discovery_playlist::DiscoveryTrackRow::non_promoted_song_ids_in(
                    pool,
                    song_ids,
                    navidrome_username,
                )
                .await
            }
            #[cfg(test)]
            Self::Static(ids) => Ok(song_ids
                .iter()
                .filter(|id| ids.contains(id.as_str()))
                .cloned()
                .collect()),
            #[cfg(test)]
            Self::Failing => Err("simulated database lookup error".into()),
        }
    }

    async fn resolve_user_id(&self, username: &str) -> Option<crate::auth::UserId> {
        let trimmed = username.trim();
        if trimmed.is_empty() {
            return None;
        }
        let pool: &sqlx::SqlitePool = match self {
            Self::Database => &crate::db::DB,
            #[cfg(test)]
            Self::Sqlite(pool) => pool,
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
}

/// Builds the Subsonic proxy router using `CONFIG.navidrome_url()`.
pub fn router() -> Router {
    router_with_state(ProxyState {
        upstream: UpstreamSource::Config,
        discovery: DiscoverySongLookup::Database,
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
        discovery: DiscoverySongLookup::Static(std::sync::Arc::new(HashSet::new())),
    })
}

/// Builds the Subsonic proxy router pinned to an explicit upstream URL, proxy user header,
/// and test session store (for tests).
#[cfg(test)]
pub(crate) fn router_with_proxy_auth(
    upstream_url: Option<String>,
    proxy_user_header: Option<String>,
    db: sqlx::SqlitePool,
    key: std::sync::Arc<crate::secret_key::SecretKey>,
) -> Router {
    router_with_state(ProxyState {
        upstream: UpstreamSource::Fixed {
            base_url: upstream_url,
            proxy_user_header,
            session_store: Some((db.clone(), key)),
        },
        discovery: DiscoverySongLookup::Sqlite(db),
    })
    .layer(tower_cookies::CookieManagerLayer::new())
}

#[cfg(test)]
fn router_with_discovery_ids(upstream_url: Option<String>, ids: HashSet<String>) -> Router {
    router_with_state(ProxyState {
        upstream: fixed_upstream(upstream_url),
        discovery: DiscoverySongLookup::Static(std::sync::Arc::new(ids)),
    })
}

#[cfg(test)]
fn router_with_db(upstream_url: Option<String>, db: sqlx::SqlitePool) -> Router {
    router_with_state(ProxyState {
        upstream: fixed_upstream(upstream_url),
        discovery: DiscoverySongLookup::Sqlite(db),
    })
}

#[cfg(test)]
fn router_with_failing_discovery_lookup(upstream_url: Option<String>) -> Router {
    router_with_state(ProxyState {
        upstream: fixed_upstream(upstream_url),
        discovery: DiscoverySongLookup::Failing,
    })
}

fn router_with_state(state: ProxyState) -> Router {
    Router::new()
        .route(ROUTE_PATH, get(proxy_subsonic).head(proxy_subsonic))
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

fn is_cross_site_fetch(headers: &HeaderMap) -> bool {
    headers
        .get("sec-fetch-site")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .is_some_and(|v| v.eq_ignore_ascii_case("cross-site"))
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

enum ScrobbleDecision {
    /// Every `id` in the scrobble request belongs to a non-promoted discovery track:
    /// return a synthetic HTTP 200 OpenSubsonic `ok` response without contacting Navidrome.
    ShortCircuit,
    /// Forward the (possibly stripped) query pairs to upstream Navidrome.
    Forward(Vec<(String, String)>),
}

fn filter_scrobble_query_pairs(
    query_pairs: Vec<(String, String)>,
    excluded_ids: &HashSet<String>,
) -> ScrobbleDecision {
    if excluded_ids.is_empty() {
        return ScrobbleDecision::Forward(query_pairs);
    }

    let mut total_ids = 0usize;
    let mut excluded_indices = HashSet::new();
    for (k, v) in &query_pairs {
        if k == "id" {
            if excluded_ids.contains(v.as_str()) {
                excluded_indices.insert(total_ids);
            }
            total_ids += 1;
        }
    }

    if total_ids == 0 || excluded_indices.is_empty() {
        return ScrobbleDecision::Forward(query_pairs);
    }
    if excluded_indices.len() == total_ids {
        return ScrobbleDecision::ShortCircuit;
    }

    let mut id_idx = 0usize;
    let mut time_idx = 0usize;
    let filtered = query_pairs
        .into_iter()
        .filter(|(k, _)| match k.as_str() {
            "id" => {
                let keep = !excluded_indices.contains(&id_idx);
                id_idx += 1;
                keep
            }
            "time" => {
                let keep = !excluded_indices.contains(&time_idx);
                time_idx += 1;
                keep
            }
            _ => true,
        })
        .collect();
    ScrobbleDecision::Forward(filtered)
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

    let configured_proxy_header = state
        .upstream
        .proxy_user_header()
        .map(str::trim)
        .filter(|h| !h.is_empty());

    let mut injected_proxy_header: Option<(HeaderName, HeaderValue)> = None;
    let mut authed_user_id: Option<crate::auth::UserId> = None;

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
        let auth_user = match state.upstream.verify_session(token.as_deref()).await {
            Ok(user) => user,
            Err((status, _)) => return error_response(status),
        };
        authed_user_id = Some(auth_user.id());

        // Block cross-site CSRF on state-mutating GET endpoints authenticated via ambient cookies.
        if auth_via_cookie && is_mutating_endpoint(canonical) && is_cross_site_fetch(&req_headers) {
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

    // Intercept `/rest/scrobble` (both NowPlaying `submission=false` and permanent scrobbles
    // `submission=true`) for non-promoted discovery tracks so preview plays never inflate
    // Navidrome play counts or leak out to ListenBrainz.
    //
    // On transient SQLite lookup errors we intentionally fail-open (log a warning and forward
    // upstream) so normal owned-library scrobbling is never dropped during a DB hiccup;
    // `CoreTasteExclusions` still filters discovery tracks server-side as defense in depth.
    if canonical == "scrobble" {
        let scrobble_ids: Vec<String> = query_pairs
            .iter()
            .filter(|(k, v)| k == "id" && !v.is_empty())
            .map(|(_, v)| v.clone())
            .collect();
        if !scrobble_ids.is_empty() {
            let username = subsonic_username(&query_pairs).map(str::to_string);
            match state
                .discovery
                .find_non_promoted(&scrobble_ids, username.as_deref())
                .await
            {
                Ok(excluded_ids) if !excluded_ids.is_empty() => {
                    let format_ref = query_pairs.clone();
                    match filter_scrobble_query_pairs(query_pairs, &excluded_ids) {
                        ScrobbleDecision::ShortCircuit => {
                            if let Err(err_resp) = verify_subsonic_auth_via_ping(
                                upstream_base,
                                &format_ref,
                                injected_proxy_header.as_ref(),
                                &method,
                            )
                            .await
                            {
                                return err_resp;
                            }
                            return subsonic_scrobble_ok_response(
                                &format_ref,
                                &method,
                                injected_proxy_header.is_some(),
                            );
                        }
                        ScrobbleDecision::Forward(filtered) => {
                            query_pairs = filtered;
                        }
                    }
                }
                Ok(_) => {}
                Err(err) => {
                    tracing::warn!(
                        "Discovery scrobble guard DB lookup failed, failing open: {err}"
                    );
                }
            }
        }
    }

    let upstream_url = match build_upstream_url(upstream_base, raw_endpoint, &query_pairs) {
        Ok(url) => url,
        Err(status) => return error_response(status),
    };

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

    let is_now_playing_only = canonical == "scrobble"
        && query_pairs
            .iter()
            .any(|(k, v)| k == "submission" && v.eq_ignore_ascii_case("false"));
    let should_verify_mutation = method == Method::GET
        && status.is_success()
        && matches!(canonical, "scrobble" | "star" | "unstar" | "setRating")
        && !is_now_playing_only;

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
    async fn scrobble_fails_open_when_discovery_db_lookup_errors() {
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
        assert_eq!(resp.status(), StatusCode::OK);
        let log = recorded.lock().await;
        assert_eq!(log.len(), 1);
        assert!(log[0].query.as_deref().unwrap().contains("id=lib-1"));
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
    async fn cookie_auth_mutating_endpoints_reject_cross_site_requests() {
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

        // Cross-site cookie-authenticated mutations are rejected with 403 before touching upstream.
        for endpoint in ["setRating", "star", "unstar", "scrobble"] {
            let uri = format!(
                "/api/navidrome-proxy/rest/{endpoint}?id=s-1&rating=5&v=1.16.1&c=Soulbeet&f=json"
            );
            let resp = app
                .clone()
                .oneshot(
                    Request::get(&uri)
                        .header("cookie", format!("auth_token={token}"))
                        .header("sec-fetch-site", "cross-site")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(
                resp.status(),
                StatusCode::FORBIDDEN,
                "expected 403 for cross-site cookie auth on {endpoint}"
            );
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
}
