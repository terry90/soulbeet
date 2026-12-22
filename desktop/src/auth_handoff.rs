//! Desktop native browser sign-in (loopback callback) and QR/manual pairing-code
//! redemption helpers.
//!
//! Uses `127.0.0.1:0` IPv4 loopback exclusively, S256 verifier/challenge binding,
//! and single-round-trip `NativeAuthExchangeResponse` redemption so Desktop signs
//! in and receives Navidrome bootstrap coordinates in one step.

use std::time::Duration;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use shared::client::ClientBootstrap;
use shared::handoff::{
    normalize_manual_code, parse_pairing_uri, NativeAuthExchangeResponse, NativeExchangeRequest,
    RedeemPairingRequest,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use ui::SignInFailure;

use crate::desktop_state::{try_build_desktop_http_client, DesktopAuthKind, DesktopConfig};

const LOOPBACK_CALLBACK_PATH: &str = "/callback";
const LOOPBACK_TIMEOUT: Duration = Duration::from_secs(300);
const MAX_CALLBACK_REQUEST_BYTES: usize = 8 * 1024;

/// Public login options returned by `GET /api/auth/options`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
pub struct DesktopLoginOptions {
    #[serde(default)]
    pub sso_provider: Option<String>,
    #[serde(default)]
    pub proxy_auth_enabled: bool,
}

/// Generated S256 verifier, challenge, and opaque state for a browser sign-in attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowserAuthParams {
    pub code_verifier: String,
    pub code_challenge: String,
    pub client_state: String,
}

/// Generates a random 32-byte verifier (43 chars base64url), its S256 challenge
/// (43 chars base64url), and a random 24-byte opaque state (32 chars base64url).
pub fn generate_browser_auth_params() -> BrowserAuthParams {
    let mut verifier_bytes = [0u8; 32];
    rand::fill(&mut verifier_bytes);
    let code_verifier = URL_SAFE_NO_PAD.encode(verifier_bytes);

    let digest = Sha256::digest(code_verifier.as_bytes());
    let code_challenge = URL_SAFE_NO_PAD.encode(digest);

    let mut state_bytes = [0u8; 24];
    rand::fill(&mut state_bytes);
    let client_state = URL_SAFE_NO_PAD.encode(state_bytes);

    BrowserAuthParams {
        code_verifier,
        code_challenge,
        client_state,
    }
}

/// Returns `true` when `raw_url` uses cleartext `http://` to a non-local host.
pub fn is_cleartext_non_local_http(raw_url: &str) -> bool {
    let Ok(parsed) = url::Url::parse(raw_url.trim()) else {
        return false;
    };
    if parsed.scheme() != "http" {
        return false;
    }
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let lower = host.trim_matches(['[', ']']).to_ascii_lowercase();
    if lower == "localhost"
        || lower.ends_with(".localhost")
        || lower.ends_with(".local")
        || lower.ends_with(".home.arpa")
        || lower.ends_with(".lan")
        || lower.ends_with(".internal")
    {
        return false;
    }
    if let Ok(ip) = lower.parse::<std::net::IpAddr>() {
        return match ip {
            std::net::IpAddr::V4(v4) => {
                let oct = v4.octets();
                let is_tailscale = oct[0] == 100 && (64..=127).contains(&oct[1]);
                !(v4.is_loopback() || v4.is_private() || v4.is_link_local() || is_tailscale)
            }
            std::net::IpAddr::V6(v6) => {
                !(v6.is_loopback() || (v6.segments()[0] & 0xfe00) == 0xfc00)
            }
        };
    }
    true
}

/// Normalizes a server base URL entered by the user.
pub fn normalize_server_url(raw: &str) -> Result<String, SignInFailure> {
    let trimmed = raw.trim().trim_end_matches('/');
    let parsed = url::Url::parse(trimmed).map_err(|_| SignInFailure::Address)?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err(SignInFailure::Address);
    }
    Ok(trimmed.to_string())
}

/// The HTTP client of a sign-in request.
pub(crate) fn sign_in_client() -> Result<reqwest::Client, SignInFailure> {
    try_build_desktop_http_client().map_err(|e| {
        tracing::warn!("Cannot build the HTTP client: {e}");
        SignInFailure::Unavailable
    })
}

/// A sign-in request that got no answer. The log leaves out its address.
pub(crate) fn unanswered(e: reqwest::Error) -> SignInFailure {
    let failure = if e.is_connect() || e.is_timeout() {
        SignInFailure::NoAnswer
    } else {
        SignInFailure::Unavailable
    };
    tracing::warn!("Sign-in request failed: {}", e.without_url());
    failure
}

/// An answer that is not the one a Soulbeet server gives.
pub(crate) fn unreadable(e: reqwest::Error) -> SignInFailure {
    tracing::warn!("Sign-in answer cannot be read: {}", e.without_url());
    SignInFailure::Unavailable
}

/// Why the server turned a sign-in request down.
pub(crate) async fn turned_down(resp: reqwest::Response) -> SignInFailure {
    let status = resp.status().as_u16();
    tracing::warn!("Sign-in request answered with HTTP {status}");
    // No Soulbeet server lacks these addresses.
    if matches!(status, 404 | 405) {
        return SignInFailure::NoAnswer;
    }
    let body = resp.json::<serde_json::Value>().await.ok();
    let details = body
        .as_ref()
        .and_then(|b| b.pointer("/data/ServerError/details"));
    SignInFailure::of_status(status, details)
}

/// The same for a request that sent a one-time code and no password.
async fn code_turned_down(
    resp: reqwest::Response,
    used_up: SignInFailure,
    default_password: SignInFailure,
) -> SignInFailure {
    match resp.status().as_u16() {
        401 => SignInFailure::Unavailable,
        403 => default_password,
        409 => used_up,
        _ => turned_down(resp).await,
    }
}

/// Fetches public sign-in options (`GET {base}/api/auth/options`) to detect whether
/// browser sign-in is configured on the server.
pub async fn fetch_login_options(base_url: &str) -> Result<DesktopLoginOptions, SignInFailure> {
    let base = normalize_server_url(base_url)?;
    let url = format!("{base}/api/auth/options");
    let resp = sign_in_client()?
        .get(&url)
        .send()
        .await
        .map_err(unanswered)?;
    if !resp.status().is_success() {
        return Err(turned_down(resp).await);
    }
    resp.json().await.map_err(unreadable)
}

/// Builds the browser login URL pointing at Soulbeet's existing server sign-in endpoint.
pub fn build_native_browser_login_url(
    base_url: &str,
    loopback_port: u16,
    code_challenge: &str,
    client_state: &str,
) -> Result<String, SignInFailure> {
    let base = normalize_server_url(base_url)?;
    let mut url = url::Url::parse(&format!("{base}/api/auth/oidc/login"))
        .map_err(|_| SignInFailure::Address)?;
    let native_redirect = format!("http://127.0.0.1:{loopback_port}{LOOPBACK_CALLBACK_PATH}");
    url.query_pairs_mut()
        .append_pair("native_redirect", &native_redirect)
        .append_pair("code_challenge", code_challenge)
        .append_pair("client_state", client_state);
    Ok(url.to_string())
}

/// Opens an `http://` or `https://` URL in the user's default system browser without
/// passing arguments through a shell.
pub fn open_system_browser(raw_url: &str) -> Result<(), String> {
    let parsed = url::Url::parse(raw_url).map_err(|_| "Invalid sign-in URL.".to_string())?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("Refusing to open non-HTTP URL in browser.".to_string());
    }
    let url_str = parsed.as_str();

    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(url_str)
            .spawn()
            .map_err(|e| format!("Could not open your browser: {e}"))?;
        Ok(())
    }

    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("rundll32.exe")
            .arg("url.dll,FileProtocolHandler")
            .arg(url_str)
            .spawn()
            .map_err(|e| format!("Could not open your browser: {e}"))?;
        Ok(())
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let launched = std::process::Command::new("xdg-open")
            .arg(url_str)
            .spawn()
            .or_else(|_| {
                std::process::Command::new("gio")
                    .args(["open", url_str])
                    .spawn()
            });
        launched.map_err(|e| format!("Could not open your browser: {e}"))?;
        Ok(())
    }
}

/// Binds an ephemeral IPv4 loopback TCP listener (`127.0.0.1:0`) for browser sign-in return.
pub async fn bind_loopback_listener() -> Result<(TcpListener, u16), String> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| format!("Could not start local sign-in callback listener: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("Could not inspect local callback port: {e}"))?
        .port();
    Ok((listener, port))
}

fn callback_html_page(locale: ui::Locale, success: bool, heading: &str, detail: &str) -> String {
    let t = ui::Translator(locale);
    let lang = locale.bcp47();
    let dir = locale.dir().as_str();
    let title = t.setup_handoff_title();
    let accent = if success { "#00E58D" } else { "#FF668C" };
    let badge = if success {
        t.setup_handoff_badge_connected()
    } else {
        t.setup_handoff_badge_cancelled()
    };
    format!(
        r#"<!DOCTYPE html>
<html lang="{lang}" dir="{dir}">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{title}</title>
<style>
  body {{
    margin: 0;
    min-height: 100vh;
    display: flex;
    align-items: center;
    justify-content: center;
    background: #0F0518;
    color: #F6F2FB;
    font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
    padding: 24px;
    box-sizing: border-box;
  }}
  .card {{
    width: min(440px, 100%);
    background: #1C0D2E;
    border: 1px solid rgba(216, 194, 245, 0.16);
    border-radius: 18px;
    padding: 28px;
    text-align: center;
    box-shadow: 0 24px 64px rgba(0, 0, 0, 0.55);
  }}
  .pill {{
    display: inline-block;
    font-size: 11px;
    font-weight: 700;
    letter-spacing: 0.08em;
    padding: 4px 10px;
    border-radius: 999px;
    color: {accent};
    border: 1px solid {accent};
    margin-bottom: 14px;
  }}
  h1 {{
    margin: 0 0 10px;
    font-size: 20px;
    line-height: 1.3;
  }}
  p {{
    margin: 0;
    font-size: 14px;
    line-height: 1.5;
    color: #C7B9DC;
  }}
</style>
</head>
<body>
  <div class="card">
    <div class="pill">{badge}</div>
    <h1>{heading}</h1>
    <p>{detail}</p>
  </div>
</body>
</html>"#
    )
}

async fn write_http_response(
    stream: &mut tokio::net::TcpStream,
    status_line: &str,
    content_type: &str,
    body: &str,
) {
    let resp = format!(
        "HTTP/1.1 {status_line}\r\n\
         Content-Type: {content_type}\r\n\
         Content-Length: {}\r\n\
         Cache-Control: no-store\r\n\
         Referrer-Policy: no-referrer\r\n\
         Connection: close\r\n\r\n\
         {body}",
        body.len()
    );
    let _ = stream.write_all(resp.as_bytes()).await;
    let _ = stream.flush().await;
    let _ = stream.shutdown().await;
}

async fn read_callback_request_head(stream: &mut tokio::net::TcpStream) -> Option<String> {
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];
    let read_deadline = tokio::time::Instant::now() + Duration::from_secs(5);

    while buf.len() < MAX_CALLBACK_REQUEST_BYTES {
        let remaining = MAX_CALLBACK_REQUEST_BYTES - buf.len();
        let limit = remaining.min(chunk.len());
        match tokio::time::timeout_at(read_deadline, stream.read(&mut chunk[..limit])).await {
            Ok(Ok(0)) => break,
            Ok(Ok(n)) => {
                buf.extend_from_slice(&chunk[..n]);
                if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            Ok(Err(_)) => return None,
            Err(_) => break,
        }
    }

    if !buf.windows(2).any(|w| w == b"\r\n") {
        return None;
    }
    Some(String::from_utf8_lossy(&buf).into_owned())
}

/// Waits for the single-use browser callback on `http://127.0.0.1:<port>/callback`,
/// ignoring unrelated probes such as `/favicon.ico` and stray mismatched-state requests,
/// validating `state == expected_state`, and returning the one-time handoff `code`.
pub async fn await_loopback_callback(
    listener: TcpListener,
    expected_state: &str,
    cancel_rx: oneshot::Receiver<()>,
    locale: ui::Locale,
) -> Result<String, SignInFailure> {
    let t = ui::Translator(locale);
    let deadline = tokio::time::Instant::now() + LOOPBACK_TIMEOUT;
    tokio::pin!(cancel_rx);

    loop {
        let now = tokio::time::Instant::now();
        if now >= deadline {
            return Err(SignInFailure::BrowserStopped);
        }

        let accept_res = tokio::select! {
            _ = &mut cancel_rx => {
                return Err(SignInFailure::BrowserStopped);
            }
            _ = tokio::time::sleep_until(deadline) => {
                return Err(SignInFailure::BrowserStopped);
            }
            accepted = listener.accept() => accepted,
        };

        let (mut stream, _) = accept_res.map_err(|e| {
            tracing::warn!("Local sign-in listener error: {e}");
            SignInFailure::BrowserStopped
        })?;

        let Some(req_text) = read_callback_request_head(&mut stream).await else {
            continue;
        };
        let first_line = req_text.lines().next().unwrap_or("");
        let mut parts = first_line.split_whitespace();
        let method = parts.next().unwrap_or("");
        let target = parts.next().unwrap_or("");

        if method != "GET" {
            write_http_response(
                &mut stream,
                "405 Method Not Allowed",
                "text/plain",
                "Method Not Allowed",
            )
            .await;
            continue;
        }

        let Ok(parsed_target) = url::Url::parse(&format!("http://127.0.0.1{target}")) else {
            write_http_response(&mut stream, "400 Bad Request", "text/plain", "Bad Request").await;
            continue;
        };

        if parsed_target.path() != LOOPBACK_CALLBACK_PATH {
            write_http_response(&mut stream, "404 Not Found", "text/plain", "Not Found").await;
            continue;
        }

        let mut code: Option<String> = None;
        let mut error: Option<String> = None;
        let mut state: Option<String> = None;
        for (k, v) in parsed_target.query_pairs() {
            match k.as_ref() {
                "code" => code = Some(v.into_owned()),
                "error" => error = Some(v.into_owned()),
                "state" => state = Some(v.into_owned()),
                _ => {}
            }
        }

        if state.as_deref() != Some(expected_state) {
            let html = callback_html_page(
                locale,
                false,
                t.setup_handoff_state_mismatch_heading(),
                t.setup_handoff_state_mismatch_detail(),
            );
            write_http_response(
                &mut stream,
                "400 Bad Request",
                "text/html; charset=utf-8",
                &html,
            )
            .await;
            continue;
        }

        if let Some(err_code) = error {
            let html = callback_html_page(
                locale,
                false,
                t.setup_handoff_error_heading(),
                t.setup_handoff_close_tab_detail(),
            );
            write_http_response(&mut stream, "200 OK", "text/html; charset=utf-8", &html).await;
            return Err(SignInFailure::of_sso_code(&err_code));
        }

        if let Some(handoff_code) = code.filter(|c| !c.trim().is_empty()) {
            let html = callback_html_page(
                locale,
                true,
                t.setup_handoff_success_heading(),
                t.setup_handoff_close_tab_detail(),
            );
            write_http_response(&mut stream, "200 OK", "text/html; charset=utf-8", &html).await;
            return Ok(handoff_code);
        }

        let html = callback_html_page(
            locale,
            false,
            t.setup_handoff_incomplete_heading(),
            t.setup_handoff_incomplete_detail(),
        );
        write_http_response(
            &mut stream,
            "400 Bad Request",
            "text/html; charset=utf-8",
            &html,
        )
        .await;
        return Err(SignInFailure::BrowserStopped);
    }
}

fn resolve_exchange_bootstrap(
    base_url: &str,
    mut resp: NativeAuthExchangeResponse,
) -> NativeAuthExchangeResponse {
    if let Some(ref mut nav) = resp.bootstrap.navidrome {
        nav.base_url =
            client_core::models::resolve_navidrome_base_url(&nav.base_url, Some(base_url));
    }
    resp
}

/// Exchanges a single-use browser sign-in code and verifier for a Desktop session and bootstrap.
pub async fn exchange_native_handoff_code(
    base_url: &str,
    code: &str,
    code_verifier: &str,
    device_name: &str,
) -> Result<NativeAuthExchangeResponse, SignInFailure> {
    let base = normalize_server_url(base_url)?;
    let client = sign_in_client()?;
    let payload = NativeExchangeRequest {
        code: code.to_string(),
        code_verifier: code_verifier.to_string(),
        device_name: Some(device_name.to_string()),
        platform: Some("desktop".to_string()),
    };
    let resp = client
        .post(format!("{base}/api/auth/handoff/exchange"))
        .json(&payload)
        .send()
        .await
        .map_err(unanswered)?;
    if !resp.status().is_success() {
        return Err(code_turned_down(
            resp,
            SignInFailure::BrowserStopped,
            SignInFailure::DefaultPassword,
        )
        .await);
    }
    let exchanged: NativeAuthExchangeResponse = resp.json().await.map_err(unreadable)?;
    if exchanged.password_change_required {
        return Err(SignInFailure::DefaultPassword);
    }
    Ok(resolve_exchange_bootstrap(&base, exchanged))
}

fn browser_unopened(detail: String) -> SignInFailure {
    tracing::warn!("{detail}");
    SignInFailure::BrowserStopped
}

/// Runs the full Desktop browser sign-in flow: binds loopback listener, opens system
/// browser, waits for callback (cancelable via `cancel_rx`), and exchanges the handoff code.
pub async fn run_desktop_browser_sign_in(
    base_url: &str,
    device_name: &str,
    cancel_rx: oneshot::Receiver<()>,
    locale: ui::Locale,
) -> Result<(String, NativeAuthExchangeResponse), SignInFailure> {
    let base = normalize_server_url(base_url)?;
    let params = generate_browser_auth_params();
    let (listener, port) = bind_loopback_listener().await.map_err(browser_unopened)?;
    let login_url =
        build_native_browser_login_url(&base, port, &params.code_challenge, &params.client_state)?;
    open_system_browser(&login_url).map_err(browser_unopened)?;

    let code = await_loopback_callback(listener, &params.client_state, cancel_rx, locale).await?;
    let exchanged =
        exchange_native_handoff_code(&base, &code, &params.code_verifier, device_name).await?;
    Ok((base, exchanged))
}

/// Redeems either a full `soulbeet://pair?...` link or an 8-character pairing code
/// (`XXXX-XXXX`) in one round-trip for a Desktop session and bootstrap.
pub async fn redeem_pairing_input(
    server_url_hint: &str,
    raw_code_or_uri: &str,
    device_name: &str,
) -> Result<(String, NativeAuthExchangeResponse), SignInFailure> {
    let trimmed_input = raw_code_or_uri.trim();
    let (server_url, payload) = if let Some(parsed) = parse_pairing_uri(trimmed_input) {
        (
            parsed.server_url,
            RedeemPairingRequest {
                token: Some(parsed.token),
                manual_code: None,
                device_name: Some(device_name.to_string()),
                platform: Some("desktop".to_string()),
            },
        )
    } else if trimmed_input.starts_with("soulbeet://") {
        return Err(SignInFailure::CodeUnreadable);
    } else {
        let base = normalize_server_url(server_url_hint)?;
        let normalized =
            normalize_manual_code(trimmed_input).ok_or(SignInFailure::CodeIncomplete)?;
        (
            base,
            RedeemPairingRequest {
                token: None,
                manual_code: Some(normalized),
                device_name: Some(device_name.to_string()),
                platform: Some("desktop".to_string()),
            },
        )
    };

    let resp = sign_in_client()?
        .post(format!("{server_url}/api/auth/pairing/redeem"))
        .json(&payload)
        .send()
        .await
        .map_err(unanswered)?;
    if !resp.status().is_success() {
        return Err(code_turned_down(
            resp,
            SignInFailure::CodeRefused,
            SignInFailure::DefaultPasswordToPair,
        )
        .await);
    }
    let exchanged: NativeAuthExchangeResponse = resp.json().await.map_err(unreadable)?;
    if exchanged.password_change_required {
        return Err(SignInFailure::DefaultPasswordToPair);
    }
    let resolved = resolve_exchange_bootstrap(&server_url, exchanged);
    Ok((server_url, resolved))
}

/// Applies a verified `NativeAuthExchangeResponse` onto `DesktopConfig` cleanly.
pub fn apply_native_exchange_to_config(
    mut base_cfg: DesktopConfig,
    server_url: String,
    resp: NativeAuthExchangeResponse,
) -> (DesktopConfig, ClientBootstrap) {
    base_cfg.soulbeet_base_url = Some(server_url);
    base_cfg.auth_kind = DesktopAuthKind::Bearer;
    base_cfg.auth_token = Some(resp.auth_token);
    base_cfg.navidrome = None;
    (base_cfg, resp.bootstrap)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_browser_auth_params_match_server_validators() {
        let p = generate_browser_auth_params();
        assert_eq!(p.code_verifier.len(), 43);
        assert_eq!(p.code_challenge.len(), 43);
        assert_eq!(p.client_state.len(), 32);

        // S256(code_verifier) == code_challenge
        let expected_challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(p.code_verifier.as_bytes()));
        assert_eq!(p.code_challenge, expected_challenge);

        let url = build_native_browser_login_url(
            "https://music.example.com/",
            43123,
            &p.code_challenge,
            &p.client_state,
        )
        .unwrap();
        assert!(url.starts_with("https://music.example.com/api/auth/oidc/login?"));
        assert!(url.contains("native_redirect=http%3A%2F%2F127.0.0.1%3A43123%2Fcallback"));
        assert!(url.contains(&format!("code_challenge={}", p.code_challenge)));
        assert!(url.contains(&format!("client_state={}", p.client_state)));
    }

    #[test]
    fn cleartext_http_detector_distinguishes_local_and_public_hosts() {
        assert!(!is_cleartext_non_local_http("https://music.example.com"));
        assert!(!is_cleartext_non_local_http("http://localhost:8080"));
        assert!(!is_cleartext_non_local_http("http://127.0.0.1:8080"));
        assert!(!is_cleartext_non_local_http("http://192.168.1.42:8080"));
        assert!(!is_cleartext_non_local_http("http://100.88.1.5:8080"));
        assert!(!is_cleartext_non_local_http("http://music.home.arpa"));
        assert!(is_cleartext_non_local_http("http://music.example.com"));
        assert!(is_cleartext_non_local_http("http://203.0.113.10:8080"));
    }

    #[tokio::test]
    async fn loopback_callback_ignores_favicon_verifies_state_and_returns_code() {
        let (listener, port) = bind_loopback_listener().await.unwrap();
        let (_cancel_tx, cancel_rx) = oneshot::channel::<()>();

        let server_task = tokio::spawn(async move {
            await_loopback_callback(
                listener,
                "expected-state-1234567890",
                cancel_rx,
                ui::Locale::En,
            )
            .await
        });

        let client = reqwest::Client::new();
        // Browser favicon probe must return 404 without terminating the callback listener.
        let fav = client
            .get(format!("http://127.0.0.1:{port}/favicon.ico"))
            .send()
            .await
            .unwrap();
        assert_eq!(fav.status(), reqwest::StatusCode::NOT_FOUND);

        let cb = client
            .get(format!(
                "http://127.0.0.1:{port}/callback?code=handoff-xyz&state=expected-state-1234567890"
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(cb.status(), reqwest::StatusCode::OK);
        assert_eq!(
            cb.headers()
                .get("cache-control")
                .and_then(|v| v.to_str().ok()),
            Some("no-store")
        );
        assert_eq!(
            cb.headers()
                .get("referrer-policy")
                .and_then(|v| v.to_str().ok()),
            Some("no-referrer")
        );
        let html = cb.text().await.unwrap();
        assert!(html.contains(r#"<html lang="en" dir="ltr">"#), "{html}");
        assert!(html.contains("You're signed in to Soulbeet"));

        let code = server_task.await.unwrap().unwrap();
        assert_eq!(code, "handoff-xyz");
    }

    #[test]
    fn callback_html_page_renders_localized_lang_dir_and_copy() {
        let t_fr = ui::Translator(ui::Locale::Fr);
        let html = callback_html_page(
            ui::Locale::Fr,
            true,
            t_fr.setup_handoff_success_heading(),
            t_fr.setup_handoff_close_tab_detail(),
        );
        assert!(html.contains(r#"<html lang="fr" dir="ltr">"#), "{html}");
        assert!(html.contains("CONNECTÉ"), "{html}");
        assert!(html.contains("Vous êtes connecté à Soulbeet"), "{html}");
    }

    #[tokio::test]
    async fn loopback_callback_rejects_state_mismatch_and_handles_errors_and_cancel() {
        // Stray state mismatch or missing state gets 400 without killing the listener,
        // and the real callback that arrives afterward still succeeds.
        let (listener, port) = bind_loopback_listener().await.unwrap();
        let (_tx, rx) = oneshot::channel::<()>();
        let task = tokio::spawn(async move {
            await_loopback_callback(listener, "good-state-1234567890", rx, ui::Locale::En).await
        });
        let wrong_state = reqwest::get(format!(
            "http://127.0.0.1:{port}/callback?code=abc&state=wrong-state"
        ))
        .await
        .unwrap();
        assert_eq!(wrong_state.status(), reqwest::StatusCode::BAD_REQUEST);

        let missing_state = reqwest::get(format!("http://127.0.0.1:{port}/callback?code=abc"))
            .await
            .unwrap();
        assert_eq!(missing_state.status(), reqwest::StatusCode::BAD_REQUEST);

        let real_cb = reqwest::get(format!(
            "http://127.0.0.1:{port}/callback?code=real-code&state=good-state-1234567890"
        ))
        .await
        .unwrap();
        assert_eq!(real_cb.status(), reqwest::StatusCode::OK);
        assert_eq!(task.await.unwrap().unwrap(), "real-code");

        // Fragmented TCP segments across the request line and headers are reassembled cleanly.
        let (listener, port) = bind_loopback_listener().await.unwrap();
        let (_tx, rx) = oneshot::channel::<()>();
        let task = tokio::spawn(async move {
            await_loopback_callback(listener, "frag-state-1234567890", rx, ui::Locale::En).await
        });
        let mut raw = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        raw.write_all(b"GET /callback?code=split-").await.unwrap();
        raw.flush().await.unwrap();
        tokio::time::sleep(Duration::from_millis(25)).await;
        raw.write_all(b"code&state=frag-state-1234567890 HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
            .await
            .unwrap();
        raw.flush().await.unwrap();
        let mut resp_bytes = Vec::new();
        raw.read_to_end(&mut resp_bytes).await.unwrap();
        let resp_text = String::from_utf8_lossy(&resp_bytes);
        assert!(resp_text.starts_with("HTTP/1.1 200 OK"), "{resp_text}");
        assert_eq!(task.await.unwrap().unwrap(), "split-code");

        // Provider denial error
        let (listener, port) = bind_loopback_listener().await.unwrap();
        let (_tx, rx) = oneshot::channel::<()>();
        let task = tokio::spawn(async move {
            await_loopback_callback(listener, "good-state-1234567890", rx, ui::Locale::En).await
        });
        let resp = reqwest::get(format!(
            "http://127.0.0.1:{port}/callback?error=denied&state=good-state-1234567890"
        ))
        .await
        .unwrap();
        assert_eq!(resp.status(), reqwest::StatusCode::OK);
        assert_eq!(
            task.await.unwrap(),
            Err(SignInFailure::of_sso_code("denied"))
        );

        // Explicit cancellation
        let (listener, _port) = bind_loopback_listener().await.unwrap();
        let (tx, rx) = oneshot::channel::<()>();
        let task = tokio::spawn(async move {
            await_loopback_callback(listener, "good-state-1234567890", rx, ui::Locale::En).await
        });
        let _ = tx.send(());
        assert_eq!(task.await.unwrap(), Err(SignInFailure::BrowserStopped));
    }

    #[tokio::test]
    async fn pairing_redeem_and_handoff_exchange_parse_mock_server_responses() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let base = format!("http://127.0.0.1:{port}");

        let mock_resp = NativeAuthExchangeResponse {
            auth_token: "jwt-token-abc".to_string(),
            auth_kind: "bearer".to_string(),
            user_id: "u-1".to_string(),
            username: "alice".to_string(),
            role: "user".to_string(),
            password_change_required: false,
            bootstrap: ClientBootstrap {
                user_id: "u-1".to_string(),
                username: "alice".to_string(),
                is_admin: false,
                navidrome: Some(shared::client::NavidromeSessionInfo {
                    base_url: "/api/navidrome-proxy".to_string(),
                    username: "alice".to_string(),
                    subsonic_salt: "salt1".to_string(),
                    subsonic_token: "tok1".to_string(),
                    api_version: "1.16.1".to_string(),
                    client_name: "Soulbeet".to_string(),
                    server_version: None,
                }),
                capabilities: shared::client::ServerCapabilities {
                    acquire_and_play: true,
                    connect_ws: true,
                    lyrics_fetch: true,
                    discovery: true,
                    multi_listener_guard: true,
                    sonic_analysis: false,
                },
                promote_threshold: 4,
                auto_delete_enabled: false,
                discovery_enabled: true,
                scrobble_discovery_previews: None,
                scrobble_discovery_generation: None,
                active_culture_profile: None,
                active_seasonal_packs: Vec::new(),
                locale: None,
            },
        };
        let mock_body = serde_json::to_string(&mock_resp).unwrap();

        let body_clone = mock_body.clone();
        let mock_server = tokio::spawn(async move {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut req_buf = [0u8; 4096];
                let _ = stream.read(&mut req_buf).await;
                write_http_response(&mut stream, "200 OK", "application/json", &body_clone).await;
            }
        });

        // 1. Pairing code redemption resolves root-relative Navidrome proxy URL.
        let (resolved_base, redeemed) = redeem_pairing_input(&base, "k7p4-m9x2", "Linux Box")
            .await
            .unwrap();
        assert_eq!(resolved_base, base);
        assert_eq!(redeemed.auth_token, "jwt-token-abc");
        assert_eq!(
            redeemed.bootstrap.navidrome.as_ref().unwrap().base_url,
            format!("{base}/api/navidrome-proxy")
        );

        // 2. Native OIDC handoff exchange resolves similarly.
        let exchanged = exchange_native_handoff_code(&base, "code-1", "verifier-1", "Linux Box")
            .await
            .unwrap();
        assert_eq!(exchanged.username, "alice");
        let (cfg, boot) =
            apply_native_exchange_to_config(DesktopConfig::default(), resolved_base, exchanged);
        assert_eq!(cfg.auth_kind, DesktopAuthKind::Bearer);
        assert_eq!(cfg.auth_token.as_deref(), Some("jwt-token-abc"));
        assert!(boot.navidrome.is_some());

        mock_server.await.unwrap();
    }

    /// Answers `answers` in turn, whatever is asked, and returns the address.
    async fn server(answers: &[(&'static str, &'static str)]) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let answers = answers.to_vec();
        tokio::spawn(async move {
            for (status, body) in answers {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut request = [0u8; 4096];
                let _ = stream.read(&mut request).await;
                write_http_response(&mut stream, status, "application/json", body).await;
            }
        });
        base
    }

    /// The address of a server that is not there.
    async fn nobody() -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        format!("http://{}", listener.local_addr().unwrap())
    }

    const REFUSED: &str = r#"{"message":"There is no Soulbeet account named 'x'.","code":409}"#;

    #[tokio::test]
    async fn a_refused_password_is_told_from_every_other_failure() {
        for (status, body, failure) in [
            (
                "401 Unauthorized",
                r#"{"message":"Invalid username or password","code":401}"#,
                SignInFailure::Credentials,
            ),
            (
                "429 Too Many Requests",
                r#"{"message":"error running server function: Too many (details: Some(..))","code":429,"data":{"ServerError":{"message":"Too many","code":429,"details":{"reason":"wait","seconds":30}}}}"#,
                SignInFailure::Wait(Some(30)),
            ),
            (
                "429 Too Many Requests",
                "slow down",
                SignInFailure::Wait(None),
            ),
            ("409 Conflict", REFUSED, SignInFailure::Refused),
            (
                "409 Conflict",
                r#"{"message":"x","code":409,"data":{"ServerError":{"message":"x","code":409,"details":{"reason":"https_required"}}}}"#,
                SignInFailure::NeedsHttps,
            ),
            ("404 Not Found", "<html>", SignInFailure::NoAnswer),
            (
                "500 Internal Server Error",
                "{}",
                SignInFailure::Unavailable,
            ),
            (
                "503 Service Unavailable",
                "<html>",
                SignInFailure::Unavailable,
            ),
            (
                "503 Service Unavailable",
                r#"{"message":"x","code":503,"data":{"ServerError":{"message":"x","code":503}}}"#,
                SignInFailure::Unavailable,
            ),
            // Something else answers there: no session comes back.
            ("200 OK", "<html>", SignInFailure::Unavailable),
        ] {
            let base = server(&[(status, body)]).await;
            let signed_in = crate::desktop_state::login_with_password(&base, "ann", "pw").await;
            assert_eq!(signed_in, Err(failure), "{status} {body}");
        }
        let signed_in = |base: String| async move {
            crate::desktop_state::login_with_password(&base, "ann", "pw").await
        };
        assert_eq!(
            signed_in(nobody().await).await,
            Err(SignInFailure::NoAnswer)
        );
        assert_eq!(
            signed_in("music.example.com".into()).await,
            Err(SignInFailure::Address)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_sign_in_is_taken_back_at_its_limit() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let taken_back = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = [0u8; 4096];
            assert!(stream.read(&mut request).await.unwrap() > 0);
            // A late answer would have nobody left to go to.
            let end = stream.read(&mut request);
            tokio::time::timeout(std::time::Duration::from_secs(60), end).await
        });
        let asked = tokio::time::Instant::now();
        let signed_in = crate::desktop_state::login_with_password(&base, "ann", "pw").await;
        assert_eq!(signed_in, Err(SignInFailure::NoAnswer));
        assert_eq!(asked.elapsed().as_secs(), 20);
        assert!(matches!(taken_back.await.unwrap(), Ok(Ok(0) | Err(_))));
    }

    #[tokio::test]
    async fn a_refused_code_is_told_from_every_other_failure() {
        for (status, body, pairing, browser) in [
            (
                "409 Conflict",
                REFUSED,
                SignInFailure::CodeRefused,
                SignInFailure::BrowserStopped,
            ),
            (
                "403 Forbidden",
                "{}",
                SignInFailure::DefaultPasswordToPair,
                SignInFailure::DefaultPassword,
            ),
            (
                "429 Too Many Requests",
                r#"{"message":"x","code":429,"data":{"ServerError":{"message":"x","code":429,"details":{"reason":"wait","seconds":4}}}}"#,
                SignInFailure::Wait(Some(4)),
                SignInFailure::Wait(Some(4)),
            ),
            // No password was sent, so none is blamed.
            (
                "401 Unauthorized",
                "{}",
                SignInFailure::Unavailable,
                SignInFailure::Unavailable,
            ),
            (
                "200 OK",
                "<html>",
                SignInFailure::Unavailable,
                SignInFailure::Unavailable,
            ),
        ] {
            let base = server(&[(status, body), (status, body)]).await;
            let paired = redeem_pairing_input(&base, "K7P4-M9X2", "Linux Box").await;
            assert_eq!(paired.unwrap_err(), pairing, "{status}");
            let exchanged = exchange_native_handoff_code(&base, "c", "v", "Linux Box").await;
            assert_eq!(exchanged.unwrap_err(), browser, "{status}");
        }
        let https = "https://music.example.com";
        for (address, code, failure) in [
            (https, "K7P4", SignInFailure::CodeIncomplete),
            (https, "soulbeet://pair?x=1", SignInFailure::CodeUnreadable),
            ("", "K7P4-M9X2", SignInFailure::Address),
        ] {
            let paired = redeem_pairing_input(address, code, "Linux Box").await;
            assert_eq!(paired.unwrap_err(), failure, "{code}");
        }
    }
}
