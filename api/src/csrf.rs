//! Refuses a write that a page on another origin makes a signed-in browser
//! send.
//!
//! The session cookie is `SameSite=Lax`. A page on another site cannot send
//! it with a write, but a page on another host of the same site can
//! (`evil.example.com` to `music.example.com`), and a server function reads
//! its JSON arguments from a body of any content type, so such a page needs
//! no preflight. Every route is behind this check, so a new server function
//! is covered without a line of its own.
//!
//! Only a request that carries the session cookie is checked: a native
//! client, an MCP client or an OAuth client signs with a bearer token or
//! with its own credentials, which no page can make a browser add.

use axum::{
    extract::Request,
    http::{header, HeaderMap, Method, StatusCode, Uri},
    middleware::Next,
    response::{IntoResponse, Response},
};
use dioxus::logger::tracing::warn;

use crate::base_url::BaseUrl;
use crate::server_fns::download::origin_allowed_with_proxy;

/// What a refused request is told.
pub const REFUSAL: &str = "Cross-origin requests are not allowed.";

/// The methods that change nothing (RFC 9110 section 9.2.1).
fn is_safe(method: &Method) -> bool {
    matches!(
        *method,
        Method::GET | Method::HEAD | Method::OPTIONS | Method::TRACE
    )
}

/// Whether the browser added the session cookie to the request.
fn carries_session_cookie(headers: &HeaderMap) -> bool {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|pair| pair.split_once('='))
        .any(|(name, value)| name.trim() == crate::AUTH_COOKIE_NAME && !value.trim().is_empty())
}

/// Why the page that sent the request is not one of Soulbeet's own, or
/// `Ok` when it is, or when no page sent it.
///
/// A browser on https or on localhost says so itself in `Sec-Fetch-Site`:
/// `same-origin` for Soulbeet's own page and `none` for the user's own
/// action. Without that header (plain http on a LAN, an older browser) the
/// `Origin` is compared by the rule of the sockets. A request with neither
/// is not from a page.
pub(crate) fn sent_by_own_page(
    headers: &HeaderMap,
    uri: &Uri,
    public_url: Option<&BaseUrl>,
    trust_proxy: bool,
) -> Result<(), String> {
    if let Some(site) = headers.get("sec-fetch-site") {
        let site = site.to_str().unwrap_or_default().trim();
        return if site.eq_ignore_ascii_case("same-origin") || site.eq_ignore_ascii_case("none") {
            Ok(())
        } else {
            Err(format!(
                "its page is on another origin (Sec-Fetch-Site: {site})"
            ))
        };
    }
    origin_allowed_with_proxy(headers, uri, public_url, trust_proxy)
        .map_err(|e| format!("cannot tell this request's address: {e}"))?
}

/// `sent_by_own_page` for a write that carries the session cookie; every
/// other request passes.
fn check(
    method: &Method,
    headers: &HeaderMap,
    uri: &Uri,
    public_url: Option<&BaseUrl>,
    trust_proxy: bool,
) -> Result<(), String> {
    if is_safe(method) || !carries_session_cookie(headers) {
        return Ok(());
    }
    sent_by_own_page(headers, uri, public_url, trust_proxy)
}

/// The middleware: answers 403 to a write with the session cookie that a
/// page on another origin sent, and passes every other request on.
pub async fn refuse_cross_origin_writes(request: Request, next: Next) -> Response {
    let public_url = crate::config::CONFIG
        .public_url()
        .and_then(|url| url.as_ref().ok());
    let checked = check(
        request.method(),
        request.headers(),
        request.uri(),
        public_url,
        crate::config::trust_proxy_headers(),
    );
    if let Err(why) = checked {
        warn!(
            "Refused {} {}: {why}",
            request.method(),
            request.uri().path()
        );
        return (StatusCode::FORBIDDEN, REFUSAL).into_response();
    }
    next.run(request).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::{HeaderName, HeaderValue};

    const SESSION: (&str, &str) = ("cookie", "theme=dark; auth_token=abc.def.ghi");
    const HOST: (&str, &str) = ("host", "music.example.com");

    fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
        pairs
            .iter()
            .map(|(k, v)| {
                (
                    HeaderName::from_bytes(k.as_bytes()).unwrap(),
                    HeaderValue::from_str(v).unwrap(),
                )
            })
            .collect()
    }

    fn passes(method: Method, pairs: &[(&str, &str)]) -> bool {
        check(
            &method,
            &headers(pairs),
            &Uri::from_static("/api/config"),
            None,
            true,
        )
        .is_ok()
    }

    #[test]
    fn a_write_from_another_host_of_the_same_site_is_refused() {
        // The cookie is SameSite=Lax, so the browser sends it from here.
        assert!(!passes(
            Method::POST,
            &[SESSION, HOST, ("sec-fetch-site", "same-site")]
        ));
        assert!(!passes(
            Method::POST,
            &[SESSION, HOST, ("sec-fetch-site", "cross-site")]
        ));
        assert!(!passes(
            Method::POST,
            &[SESSION, HOST, ("sec-fetch-site", "Same-Site ")]
        ));
        for method in [Method::PUT, Method::PATCH, Method::DELETE] {
            assert!(!passes(
                method,
                &[SESSION, HOST, ("sec-fetch-site", "same-site")]
            ));
        }
    }

    #[test]
    fn a_write_from_soulbeets_own_page_passes() {
        assert!(passes(
            Method::POST,
            &[SESSION, HOST, ("sec-fetch-site", "same-origin")]
        ));
        assert!(passes(
            Method::POST,
            &[SESSION, HOST, ("sec-fetch-site", "none")]
        ));
        // The browser's own word needs no address: a proxy that passes its
        // upstream name for Soulbeet changes nothing.
        assert!(passes(
            Method::POST,
            &[
                SESSION,
                ("host", "soulbeet:9765"),
                ("origin", "https://music.example.com"),
                ("sec-fetch-site", "same-origin"),
            ]
        ));
    }

    #[test]
    fn without_fetch_metadata_the_origin_decides() {
        // Plain http on a LAN: the browser sends no Sec-Fetch-Site.
        let lan = ("host", "192.168.1.5:9765");
        assert!(passes(
            Method::POST,
            &[SESSION, lan, ("origin", "http://192.168.1.5:9765")]
        ));
        assert!(!passes(
            Method::POST,
            &[SESSION, lan, ("origin", "http://192.168.1.9:8080")]
        ));
        assert!(!passes(Method::POST, &[SESSION, lan, ("origin", "null")]));
        assert!(passes(
            Method::POST,
            &[
                SESSION,
                ("host", "soulbeet:9765"),
                ("x-forwarded-host", "music.example.com"),
                ("origin", "https://music.example.com"),
            ]
        ));
        // An Origin and no address to compare it to.
        assert!(!passes(
            Method::POST,
            &[SESSION, ("origin", "https://music.example.com")]
        ));
    }

    #[test]
    fn the_public_url_names_soulbeets_own_page_behind_a_proxy_that_drops_the_name() {
        let pin = BaseUrl::parse("https://music.example.com").unwrap();
        let proxied = headers(&[
            SESSION,
            ("host", "soulbeet:9765"),
            ("origin", "https://music.example.com"),
        ]);
        let uri = Uri::from_static("/api/config");
        assert!(check(&Method::POST, &proxied, &uri, Some(&pin), true).is_ok());
        assert!(check(&Method::POST, &proxied, &uri, None, true).is_err());
    }

    #[test]
    fn a_forwarded_host_counts_only_when_proxy_headers_are_trusted() {
        let spoofed = headers(&[
            SESSION,
            ("host", "192.168.1.5:9765"),
            ("x-forwarded-host", "evil.example.com"),
            ("origin", "https://evil.example.com"),
        ]);
        let uri = Uri::from_static("/api/config");
        assert!(check(&Method::POST, &spoofed, &uri, None, false).is_err());
    }

    #[test]
    fn a_request_no_page_sent_passes() {
        // A script or a native client that kept the cookie.
        assert!(passes(Method::POST, &[SESSION, HOST]));
    }

    #[test]
    fn a_request_without_the_session_cookie_is_not_checked() {
        // A bearer client, an OAuth client, a sign-in: no ambient session.
        assert!(passes(
            Method::POST,
            &[
                HOST,
                ("authorization", "Bearer abc"),
                ("sec-fetch-site", "cross-site")
            ]
        ));
        assert!(passes(
            Method::POST,
            &[HOST, ("origin", "https://claude.ai")]
        ));
        assert!(passes(
            Method::POST,
            &[
                HOST,
                ("cookie", "theme=dark; auth_token="),
                ("sec-fetch-site", "cross-site")
            ]
        ));
        assert!(passes(
            Method::POST,
            &[
                HOST,
                ("cookie", "xauth_token=abc"),
                ("sec-fetch-site", "cross-site")
            ]
        ));
    }

    #[test]
    fn a_read_is_not_checked() {
        for method in [Method::GET, Method::HEAD, Method::OPTIONS] {
            assert!(passes(
                method,
                &[SESSION, HOST, ("sec-fetch-site", "cross-site")]
            ));
        }
    }

    #[tokio::test]
    async fn the_middleware_answers_403_and_never_runs_the_handler() {
        use axum::{body::Body, routing::post, Router};
        use std::sync::atomic::{AtomicU32, Ordering};
        use std::sync::Arc;
        use tower::ServiceExt;

        let runs = Arc::new(AtomicU32::new(0));
        let counted = runs.clone();
        let app = Router::new()
            .route(
                "/api/config",
                post(move || {
                    counted.fetch_add(1, Ordering::SeqCst);
                    async { "saved" }
                }),
            )
            .layer(axum::middleware::from_fn(refuse_cross_origin_writes));
        let send = |site: &'static str| {
            let app = app.clone();
            async move {
                let request = Request::builder()
                    .method(Method::POST)
                    .uri("/api/config")
                    .header("host", "music.example.com")
                    .header("cookie", "auth_token=abc.def.ghi")
                    // What a form on another host sends.
                    .header("content-type", "text/plain")
                    .header("sec-fetch-site", site)
                    .body(Body::from(r#"{"key":"value"}"#))
                    .unwrap();
                app.oneshot(request).await.unwrap()
            }
        };

        let refused = send("same-site").await;
        assert_eq!(refused.status(), StatusCode::FORBIDDEN);
        let body = axum::body::to_bytes(refused.into_body(), 1024)
            .await
            .unwrap();
        assert_eq!(body, REFUSAL.as_bytes());
        assert_eq!(runs.load(Ordering::SeqCst), 0);

        assert_eq!(send("same-origin").await.status(), StatusCode::OK);
        assert_eq!(runs.load(Ordering::SeqCst), 1);
    }
}
