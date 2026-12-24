//! Protect cookie-authenticated writes, including Navidrome mutations sent as GET.

use axum::{
    extract::Request,
    http::{HeaderMap, Method, StatusCode, Uri},
    middleware::Next,
    response::{IntoResponse, Response},
};
use dioxus::logger::tracing::warn;
use tower_cookies::Cookies;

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

pub(crate) fn check_origin(headers: &HeaderMap, uri: &Uri) -> Result<(), String> {
    let public_url = crate::config::CONFIG
        .public_url()
        .and_then(|url| url.as_ref().ok());
    sent_by_own_page(
        headers,
        uri,
        public_url,
        crate::config::trust_proxy_headers(),
    )
}

// Plain HTTP on a LAN may omit Fetch Metadata. Use the same Origin check as WebSockets.
fn sent_by_own_page(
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

pub async fn refuse_cross_origin_writes(
    cookies: Cookies,
    request: Request,
    next: Next,
) -> Response {
    if !is_safe(request.method())
        && cookies
            .get(crate::AUTH_COOKIE_NAME)
            .is_some_and(|c| !c.value().trim().is_empty())
    {
        if let Err(why) = check_origin(request.headers(), request.uri()) {
            warn!(
                "Refused {} {}: {why}",
                request.method(),
                request.uri().path()
            );
            return (StatusCode::FORBIDDEN, REFUSAL).into_response();
        }
    }
    next.run(request).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::Body,
        http::{HeaderName, HeaderValue},
        routing::{any, post},
        Router,
    };
    use tower::ServiceExt;
    use tower_cookies::CookieManagerLayer;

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

    async fn passes(method: Method, pairs: &[(&str, &str)]) -> bool {
        let app = Router::new()
            .route("/api/config", any(|| async { StatusCode::OK }))
            .layer(axum::middleware::from_fn(refuse_cross_origin_writes))
            .layer(CookieManagerLayer::new());
        let mut request = Request::builder()
            .method(method)
            .uri("/api/config")
            .body(Body::empty())
            .unwrap();
        *request.headers_mut() = headers(pairs);
        app.oneshot(request).await.unwrap().status() == StatusCode::OK
    }

    #[tokio::test]
    async fn a_write_from_another_host_of_the_same_site_is_refused() {
        // The cookie is SameSite=Lax, so the browser sends it from here.
        assert!(
            !passes(
                Method::POST,
                &[SESSION, HOST, ("sec-fetch-site", "same-site")]
            )
            .await
        );
        assert!(
            !passes(
                Method::POST,
                &[SESSION, HOST, ("sec-fetch-site", "cross-site")]
            )
            .await
        );
        assert!(
            !passes(
                Method::POST,
                &[SESSION, HOST, ("sec-fetch-site", "Same-Site ")]
            )
            .await
        );
        for method in [Method::PUT, Method::PATCH, Method::DELETE] {
            assert!(!passes(method, &[SESSION, HOST, ("sec-fetch-site", "same-site")]).await);
        }
    }

    #[tokio::test]
    async fn a_write_from_soulbeets_own_page_passes() {
        assert!(
            passes(
                Method::POST,
                &[SESSION, HOST, ("sec-fetch-site", "same-origin")]
            )
            .await
        );
        assert!(passes(Method::POST, &[SESSION, HOST, ("sec-fetch-site", "none")]).await);
        // The browser's own word needs no address: a proxy that passes its
        // upstream name for Soulbeet changes nothing.
        assert!(
            passes(
                Method::POST,
                &[
                    SESSION,
                    ("host", "soulbeet:9765"),
                    ("origin", "https://music.example.com"),
                    ("sec-fetch-site", "same-origin"),
                ]
            )
            .await
        );
    }

    #[tokio::test]
    async fn without_fetch_metadata_the_origin_decides() {
        // Plain http on a LAN: the browser sends no Sec-Fetch-Site.
        let lan = ("host", "192.168.1.5:9765");
        assert!(
            passes(
                Method::POST,
                &[SESSION, lan, ("origin", "http://192.168.1.5:9765")]
            )
            .await
        );
        assert!(
            !passes(
                Method::POST,
                &[SESSION, lan, ("origin", "http://192.168.1.9:8080")]
            )
            .await
        );
        assert!(!passes(Method::POST, &[SESSION, lan, ("origin", "null")]).await);
        assert!(
            passes(
                Method::POST,
                &[
                    SESSION,
                    ("host", "soulbeet:9765"),
                    ("x-forwarded-host", "music.example.com"),
                    ("origin", "https://music.example.com"),
                ]
            )
            .await
        );
        // An Origin and no address to compare it to.
        assert!(
            !passes(
                Method::POST,
                &[SESSION, ("origin", "https://music.example.com")]
            )
            .await
        );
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
        assert!(sent_by_own_page(&proxied, &uri, Some(&pin), true).is_ok());
        assert!(sent_by_own_page(&proxied, &uri, None, true).is_err());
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
        assert!(sent_by_own_page(&spoofed, &uri, None, false).is_err());
    }

    #[tokio::test]
    async fn a_request_no_page_sent_passes() {
        // A script or a native client that kept the cookie.
        assert!(passes(Method::POST, &[SESSION, HOST]).await);
    }

    #[tokio::test]
    async fn a_request_without_the_session_cookie_is_not_checked() {
        // A bearer client, an OAuth client, a sign-in: no ambient session.
        assert!(
            passes(
                Method::POST,
                &[
                    HOST,
                    ("authorization", "Bearer abc"),
                    ("sec-fetch-site", "cross-site")
                ]
            )
            .await
        );
        assert!(passes(Method::POST, &[HOST, ("origin", "https://claude.ai")]).await);
        assert!(
            passes(
                Method::POST,
                &[
                    HOST,
                    ("cookie", "theme=dark; auth_token="),
                    ("sec-fetch-site", "cross-site")
                ]
            )
            .await
        );
        assert!(
            passes(
                Method::POST,
                &[
                    HOST,
                    ("cookie", "xauth_token=abc"),
                    ("sec-fetch-site", "cross-site")
                ]
            )
            .await
        );
    }

    #[tokio::test]
    async fn a_read_is_not_checked() {
        for method in [Method::GET, Method::HEAD, Method::OPTIONS] {
            assert!(passes(method, &[SESSION, HOST, ("sec-fetch-site", "cross-site")]).await);
        }
    }

    #[tokio::test]
    async fn the_middleware_answers_403_and_never_runs_the_handler() {
        use std::sync::atomic::{AtomicU32, Ordering};
        use std::sync::Arc;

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
            .layer(axum::middleware::from_fn(refuse_cross_origin_writes))
            .layer(CookieManagerLayer::new());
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
