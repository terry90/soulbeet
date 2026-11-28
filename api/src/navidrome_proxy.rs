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
//! - Callers must supply non-empty Subsonic auth query parameters (`u` + (`t` & `s` or `p`)),
//!   which are forwarded so Navidrome enforces per-user and per-library authorization.
//! - Media responses stream zero-buffer via `Body::from_stream` with `Range` support and no
//!   overall request timeout so lossless FLAC streams never truncate.

use std::sync::LazyLock;
use std::time::Duration;

use axum::{
    body::Body,
    extract::State,
    http::{
        header::{
            ACCEPT, ACCEPT_ENCODING, ACCEPT_RANGES, CACHE_CONTROL, CONTENT_DISPOSITION,
            CONTENT_LENGTH, CONTENT_RANGE, CONTENT_SECURITY_POLICY, CONTENT_TYPE, ETAG,
            IF_MODIFIED_SINCE, IF_NONE_MATCH, IF_RANGE, LAST_MODIFIED, RANGE,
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

#[derive(Clone)]
enum UpstreamSource {
    Config,
    #[cfg(test)]
    Fixed(Option<String>),
}

impl UpstreamSource {
    fn base_url(&self) -> Option<&str> {
        match self {
            Self::Config => crate::config::CONFIG.navidrome_url(),
            #[cfg(test)]
            Self::Fixed(url) => url.as_deref(),
        }
    }
}

/// Builds the Subsonic proxy router using `CONFIG.navidrome_url()`.
pub fn router() -> Router {
    router_with_source(UpstreamSource::Config)
}

/// Builds the Subsonic proxy router pinned to an explicit upstream URL (for tests).
#[cfg(test)]
pub(crate) fn router_with_upstream(upstream_url: Option<String>) -> Router {
    router_with_source(UpstreamSource::Fixed(upstream_url))
}

fn router_with_source(source: UpstreamSource) -> Router {
    Router::new()
        .route(ROUTE_PATH, get(proxy_subsonic).head(proxy_subsonic))
        .with_state(source)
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

fn is_streaming_endpoint(canonical: &str) -> bool {
    matches!(canonical, "stream" | "download")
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

fn error_response(status: StatusCode) -> Response {
    (
        status,
        [(CACHE_CONTROL, HeaderValue::from_static("no-store"))],
    )
        .into_response()
}

async fn proxy_subsonic(
    State(source): State<UpstreamSource>,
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
    let query_pairs: Vec<(String, String)> = url::form_urlencoded::parse(raw_query.as_bytes())
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();

    if !has_subsonic_auth(&query_pairs) {
        return error_response(StatusCode::UNAUTHORIZED);
    }

    let Some(upstream_base) = source.base_url().map(str::trim).filter(|u| !u.is_empty()) else {
        return error_response(StatusCode::SERVICE_UNAVAILABLE);
    };

    let upstream_url = match build_upstream_url(upstream_base, raw_endpoint, &query_pairs) {
        Ok(url) => url,
        Err(status) => return error_response(status),
    };

    let upstream_method = match method {
        Method::HEAD => reqwest::Method::HEAD,
        Method::GET => reqwest::Method::GET,
        _ => return error_response(StatusCode::METHOD_NOT_ALLOWED),
    };

    // Request identity encoding from upstream so Navidrome preserves exact Content-Length and
    // byte ranges for audio/artwork; Soulbeet's own compression layer compresses JSON responses.
    let mut upstream_req = PROXY_CLIENT
        .request(upstream_method, upstream_url)
        .header(ACCEPT_ENCODING, "identity");

    for header_name in FORWARDED_REQUEST_HEADERS {
        if let Some(value) = req_headers.get(header_name) {
            upstream_req = upstream_req.header(header_name.clone(), value.clone());
        }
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
        if is_streaming_endpoint(canonical) {
            headers.insert(X_ACCEL_BUFFERING, HeaderValue::from_static("no"));
        }
    }

    let body = if method == Method::HEAD {
        Body::empty()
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
                          Query(_q): Query<Vec<(String, String)>>| {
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
                            });

                            let canonical = endpoint.strip_suffix(".view").unwrap_or(&endpoint);
                            match canonical {
                                "ping" => (
                                    StatusCode::OK,
                                    [(CONTENT_TYPE, "application/json")],
                                    r#"{"subsonic-response":{"status":"ok","version":"1.16.1"}}"#,
                                )
                                    .into_response(),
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
}
