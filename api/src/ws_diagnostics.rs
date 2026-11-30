//! Diagnostics for failed WebSocket upgrade requests.
//!
//! Dioxus/Axum validates WebSocket upgrade headers (`Upgrade: websocket`,
//! `Connection: upgrade`, `Sec-WebSocket-Key`, `Sec-WebSocket-Version: 13`,
//! HTTP/1.1 `GET`) inside `WebSocketOptions::from_request` before our server
//! function handlers run. When a reverse proxy (such as Synology DSM Reverse
//! Proxy or Nginx Proxy Manager with WebSockets disabled) strips those headers,
//! Axum returns `400 Bad Request` (or `426 Upgrade Required` if `OnUpgrade` is
//! unavailable) silently and nothing appears in `docker logs`.
//!
//! This middleware watches `/api/ws/connect` and `/api/downloads/updates` for
//! upgrade rejections and logs a concise, rate-limited warning naming the
//! missing or malformed headers so admins can pinpoint reverse proxy issues.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use axum::extract::Request;
use axum::http::{header, HeaderMap, Method, StatusCode, Version};
use axum::middleware::Next;
use axum::response::Response;
use tracing::warn;

const WS_CONNECT_PATH: &str = "/api/ws/connect";
const WS_DOWNLOADS_PATH: &str = "/api/downloads/updates";
const WARN_COOLDOWN: Duration = Duration::from_secs(30);

static LAST_WARNED: LazyLock<Mutex<HashMap<&'static str, (Instant, u64)>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WsRequestDiag {
    pub path: &'static str,
    pub method: Method,
    pub version: Version,
    /// Mirrors `axum::extract::ws::WebSocketUpgrade`: first `Upgrade` header equals `"websocket"` (ASCII case-insensitive).
    pub upgrade_ws_ok: bool,
    /// True when `Upgrade` contains `"websocket"` in a secondary header or multi-value list that Axum rejects.
    pub upgrade_ws_elsewhere: bool,
    /// Mirrors `axum::extract::ws::WebSocketUpgrade`: first `Connection` header contains `"upgrade"` (ASCII case-insensitive).
    pub connection_upgrade_ok: bool,
    /// True when `Connection` contains `"upgrade"` only in a later duplicate header that Axum ignores.
    pub connection_upgrade_duplicate: bool,
    pub has_ws_key: bool,
    /// Mirrors `axum::extract::ws::WebSocketUpgrade`: first `Sec-WebSocket-Version` header equals `"13"`.
    pub ws_version_ok: bool,
    pub host: Option<String>,
}

fn ws_endpoint(path: &str) -> Option<&'static str> {
    match path.trim_end_matches('/') {
        WS_CONNECT_PATH => Some(WS_CONNECT_PATH),
        WS_DOWNLOADS_PATH => Some(WS_DOWNLOADS_PATH),
        _ => None,
    }
}

fn any_header_has_token(headers: &HeaderMap, name: header::HeaderName, expected: &str) -> bool {
    headers
        .get_all(name)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|s| s.split(','))
        .any(|token| token.trim().eq_ignore_ascii_case(expected))
}

fn sanitize_header_snippet(value: &str) -> String {
    value
        .chars()
        .filter(|c| !c.is_control())
        .take(128)
        .collect()
}

pub(crate) fn inspect_request(
    path: &str,
    method: &Method,
    version: Version,
    headers: &HeaderMap,
    trust_proxy_headers: bool,
) -> Option<WsRequestDiag> {
    let endpoint = ws_endpoint(path)?;

    // Match axum-0.8's exact WebSocketUpgrade extractor rules (first header value via `headers.get`).
    let upgrade_ws_ok = headers
        .get(header::UPGRADE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.eq_ignore_ascii_case("websocket"));
    let upgrade_ws_elsewhere =
        !upgrade_ws_ok && any_header_has_token(headers, header::UPGRADE, "websocket");

    let connection_upgrade_ok = headers
        .get(header::CONNECTION)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.to_ascii_lowercase().contains("upgrade"));
    let connection_upgrade_duplicate =
        !connection_upgrade_ok && any_header_has_token(headers, header::CONNECTION, "upgrade");

    let has_ws_key = headers.contains_key("sec-websocket-key");
    let ws_version_ok = headers
        .get("sec-websocket-version")
        .is_some_and(|v| v.as_bytes() == b"13");

    let host_header = if trust_proxy_headers {
        headers
            .get("x-forwarded-host")
            .or_else(|| headers.get(header::HOST))
    } else {
        headers.get(header::HOST)
    };
    let host = host_header
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(sanitize_header_snippet);

    Some(WsRequestDiag {
        path: endpoint,
        method: method.clone(),
        version,
        upgrade_ws_ok,
        upgrade_ws_elsewhere,
        connection_upgrade_ok,
        connection_upgrade_duplicate,
        has_ws_key,
        ws_version_ok,
        host,
    })
}

/// Builds a human-readable warning when a WebSocket endpoint responds with an
/// upgrade-level rejection (`400`, `405`, or `426`). Returns `None` for normal
/// upgrades (`101`), auth failures (`401`), origin refusals (`403`, already
/// logged by `origin_allowed_with_proxy`), or server errors (`5xx`).
pub(crate) fn diagnose_ws_rejection(diag: &WsRequestDiag, status: StatusCode) -> Option<String> {
    if !matches!(
        status,
        StatusCode::BAD_REQUEST | StatusCode::METHOD_NOT_ALLOWED | StatusCode::UPGRADE_REQUIRED
    ) {
        return None;
    }

    let mut reasons: Vec<String> = Vec::new();
    if diag.method != Method::GET {
        reasons.push(format!("method was {} instead of GET", diag.method));
    }
    if diag.version != Version::HTTP_11 {
        reasons.push(format!(
            "HTTP version was {:?} instead of HTTP/1.1",
            diag.version
        ));
    }
    if !diag.upgrade_ws_ok {
        if diag.upgrade_ws_elsewhere {
            reasons.push(
                "first `Upgrade` header was not `websocket` (duplicate or multi-value `Upgrade` header)"
                    .to_string(),
            );
        } else {
            reasons.push("missing `Upgrade: websocket` header".to_string());
        }
    }
    if !diag.connection_upgrade_ok {
        if diag.connection_upgrade_duplicate {
            reasons.push(
                "first `Connection` header did not include `upgrade` (sent only in a duplicate `Connection` header)"
                    .to_string(),
            );
        } else {
            reasons.push("missing `Connection: upgrade` header".to_string());
        }
    }
    if !diag.has_ws_key {
        reasons.push("missing `Sec-WebSocket-Key` header".to_string());
    }
    if !diag.ws_version_ok {
        reasons.push("missing or unsupported `Sec-WebSocket-Version: 13` header".to_string());
    }

    let host_note = diag
        .host
        .as_deref()
        .map(|h| format!(" (host: {h})"))
        .unwrap_or_default();

    if !reasons.is_empty() {
        return Some(format!(
            "WebSocket upgrade rejected on {}{} with {}: {}. If Soulbeet is behind a reverse proxy \
             (Synology DSM, Nginx Proxy Manager, nginx), enable WebSocket support so Upgrade and \
             Connection headers are forwarded.",
            diag.path,
            host_note,
            status.as_u16(),
            reasons.join(", "),
        ));
    }

    if status == StatusCode::UPGRADE_REQUIRED {
        return Some(format!(
            "WebSocket upgrade rejected on {}{} with 426: the connection was not upgradeable \
             (reverse proxy may be downgrading the upgrade or terminating HTTP/2). If Soulbeet is \
             behind a reverse proxy (Synology DSM, Nginx Proxy Manager, nginx), enable HTTP/1.1 \
             WebSocket support.",
            diag.path, host_note,
        ));
    }

    Some(format!(
        "WebSocket request rejected on {}{} with {} despite valid WebSocket headers (check query \
         parameters or reverse proxy header rewriting).",
        diag.path,
        host_note,
        status.as_u16(),
    ))
}

fn should_log_now(
    map: &mut HashMap<&'static str, (Instant, u64)>,
    endpoint: &'static str,
    now: Instant,
) -> Option<u64> {
    match map.get_mut(endpoint) {
        Some((last, suppressed)) => {
            if now.duration_since(*last) >= WARN_COOLDOWN {
                let prev_suppressed = *suppressed;
                *last = now;
                *suppressed = 0;
                Some(prev_suppressed)
            } else {
                *suppressed = suppressed.saturating_add(1);
                None
            }
        }
        None => {
            map.insert(endpoint, (now, 0));
            Some(0)
        }
    }
}

/// Axum middleware that logs actionable diagnostics when WebSocket upgrades to
/// `/api/ws/connect` or `/api/downloads/updates` are rejected before reaching
/// the server function body.
pub async fn log_ws_upgrade_rejection(req: Request, next: Next) -> Response {
    let diag = inspect_request(
        req.uri().path(),
        req.method(),
        req.version(),
        req.headers(),
        crate::config::trust_proxy_headers(),
    );

    let response = next.run(req).await;

    if let Some(diag) = diag {
        if let Some(msg) = diagnose_ws_rejection(&diag, response.status()) {
            let mut guard = LAST_WARNED.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(suppressed) = should_log_now(&mut guard, diag.path, Instant::now()) {
                drop(guard);
                if suppressed > 0 {
                    warn!("{msg} ({suppressed} similar rejections suppressed in the last 30s)");
                } else {
                    warn!("{msg}");
                }
            }
        }
    }

    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::HeaderValue;
    use axum::routing::get;
    use axum::Router;
    use tower::ServiceExt;

    #[test]
    fn diagnoses_missing_upgrade_and_connection_headers_on_connect() {
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, HeaderValue::from_static("soulbeet.example.com"));
        let diag = inspect_request(
            "/api/ws/connect",
            &Method::GET,
            Version::HTTP_11,
            &headers,
            true,
        )
        .expect("connect path should be inspected");

        let msg = diagnose_ws_rejection(&diag, StatusCode::BAD_REQUEST)
            .expect("400 rejection should produce diagnostic");
        assert!(msg.contains("/api/ws/connect"));
        assert!(msg.contains("soulbeet.example.com"));
        assert!(msg.contains("missing `Upgrade: websocket` header"));
        assert!(msg.contains("missing `Connection: upgrade` header"));
        assert!(msg.contains("Synology DSM"));
    }

    #[test]
    fn distinguishes_426_not_upgradeable_from_400_with_valid_ws_headers() {
        let mut headers = HeaderMap::new();
        headers.insert(header::UPGRADE, HeaderValue::from_static("WebSocket"));
        headers.insert(
            header::CONNECTION,
            HeaderValue::from_static("keep-alive, Upgrade"),
        );
        headers.insert(
            "sec-websocket-key",
            HeaderValue::from_static("dGhlIHNhbXBsZSBub25jZQ=="),
        );
        headers.insert("sec-websocket-version", HeaderValue::from_static("13"));

        let diag = inspect_request(
            "/api/downloads/updates",
            &Method::GET,
            Version::HTTP_11,
            &headers,
            true,
        )
        .expect("downloads updates path should be inspected");

        assert!(diag.upgrade_ws_ok);
        assert!(diag.connection_upgrade_ok);
        assert!(diag.has_ws_key);
        assert!(diag.ws_version_ok);

        let msg_426 = diagnose_ws_rejection(&diag, StatusCode::UPGRADE_REQUIRED)
            .expect("426 should report connection not upgradeable");
        assert!(msg_426.contains("not upgradeable"), "{msg_426}");

        let msg_400 = diagnose_ws_rejection(&diag, StatusCode::BAD_REQUEST)
            .expect("400 with valid headers should report non-header rejection");
        assert!(msg_400.contains("despite valid WebSocket headers"), "{msg_400}");
        assert!(!msg_400.contains("not upgradeable"), "{msg_400}");
    }

    #[test]
    fn flags_duplicate_connection_header_rejected_by_axum() {
        let mut headers = HeaderMap::new();
        headers.insert(header::UPGRADE, HeaderValue::from_static("websocket"));
        headers.append(header::CONNECTION, HeaderValue::from_static("keep-alive"));
        headers.append(header::CONNECTION, HeaderValue::from_static("upgrade"));
        headers.insert(
            "sec-websocket-key",
            HeaderValue::from_static("dGhlIHNhbXBsZSBub25jZQ=="),
        );
        headers.insert("sec-websocket-version", HeaderValue::from_static("13"));

        let diag = inspect_request(
            "/api/ws/connect",
            &Method::GET,
            Version::HTTP_11,
            &headers,
            true,
        )
        .unwrap();

        assert!(!diag.connection_upgrade_ok);
        assert!(diag.connection_upgrade_duplicate);
        let msg = diagnose_ws_rejection(&diag, StatusCode::BAD_REQUEST).unwrap();
        assert!(msg.contains("duplicate `Connection` header"), "{msg}");
    }

    #[test]
    fn respects_trust_proxy_headers_when_reading_host() {
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, HeaderValue::from_static("direct.local:9765"));
        headers.insert(
            "x-forwarded-host",
            HeaderValue::from_static("spoofed.example.com"),
        );

        let untrusted = inspect_request(
            "/api/ws/connect",
            &Method::GET,
            Version::HTTP_11,
            &headers,
            false,
        )
        .unwrap();
        assert_eq!(untrusted.host.as_deref(), Some("direct.local:9765"));

        let trusted = inspect_request(
            "/api/ws/connect",
            &Method::GET,
            Version::HTTP_11,
            &headers,
            true,
        )
        .unwrap();
        assert_eq!(trusted.host.as_deref(), Some("spoofed.example.com"));
    }

    #[test]
    fn skips_auth_origin_and_success_statuses() {
        let headers = HeaderMap::new();
        let diag = inspect_request(
            "/api/ws/connect",
            &Method::GET,
            Version::HTTP_11,
            &headers,
            true,
        )
        .unwrap();

        assert!(diagnose_ws_rejection(&diag, StatusCode::SWITCHING_PROTOCOLS).is_none());
        assert!(diagnose_ws_rejection(&diag, StatusCode::UNAUTHORIZED).is_none());
        assert!(diagnose_ws_rejection(&diag, StatusCode::FORBIDDEN).is_none());
        assert!(diagnose_ws_rejection(&diag, StatusCode::INTERNAL_SERVER_ERROR).is_none());
    }

    #[test]
    fn ignores_non_websocket_paths() {
        let headers = HeaderMap::new();
        assert!(
            inspect_request("/api/healthz", &Method::GET, Version::HTTP_11, &headers, true)
                .is_none()
        );
        assert!(
            inspect_request("/api/ws/other", &Method::GET, Version::HTTP_11, &headers, true)
                .is_none()
        );
    }

    #[test]
    fn rate_limiter_allows_first_suppresses_within_window_then_reports_count() {
        let mut map = HashMap::new();
        let t0 = Instant::now();
        assert_eq!(should_log_now(&mut map, WS_CONNECT_PATH, t0), Some(0));
        assert_eq!(
            should_log_now(&mut map, WS_CONNECT_PATH, t0 + Duration::from_secs(5)),
            None
        );
        assert_eq!(
            should_log_now(&mut map, WS_CONNECT_PATH, t0 + Duration::from_secs(10)),
            None
        );
        assert_eq!(
            should_log_now(&mut map, WS_CONNECT_PATH, t0 + WARN_COOLDOWN),
            Some(2)
        );
    }

    #[tokio::test]
    async fn middleware_preserves_rejection_response_status_and_body() {
        let app = Router::new()
            .route(
                "/api/ws/connect",
                get(|| async { (StatusCode::BAD_REQUEST, "missing upgrade") }),
            )
            .layer(axum::middleware::from_fn(log_ws_upgrade_rejection));

        let req = Request::builder()
            .uri("/api/ws/connect?device_id=web-1")
            .body(Body::empty())
            .unwrap();
        let resp = app.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
        let body = axum::body::to_bytes(resp.into_body(), 1024).await.unwrap();
        assert_eq!(body.as_ref(), b"missing upgrade");
    }
}
