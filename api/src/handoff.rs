//! Unified single-use device handoff core for QR device pairing (`qr_pair`)
//! and native OIDC sign-in callback exchange (`oidc_native`).
//!
//! Raw tokens and manual fallback codes are never persisted or logged; only
//! hex-encoded SHA-256 digests are stored in `device_handoff_codes`.

use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use shared::handoff::{
    format_manual_code, normalize_manual_code, CreatePairingResponse, PairingState,
    PairingStatusResponse, CROCKFORD_ALPHABET, MANUAL_CODE_LEN,
};
use sqlx::{SqliteConnection, SqlitePool};
use url::{Host, Url};
use uuid::Uuid;

use crate::auth::{Role, UserCtx};
use crate::base_url::BaseUrl;
use crate::oauth::codes::{still_signed_in, SessionCheck};
use crate::oauth::limits::{retry_after_seconds, try_again_in, WindowLimiter};
use crate::oauth::secrets::{hash, s256, valid_verifier};

/// How long a QR pairing code remains redeemable (seconds).
pub const QR_PAIR_TTL_SECS: i64 = 90;
/// How long a native OIDC handoff code remains redeemable (seconds).
pub const OIDC_NATIVE_TTL_SECS: i64 = 60;
/// Maximum consecutive wrong manual code guesses before active pairing codes auto-revoke.
pub const MAX_MANUAL_CODE_ATTEMPTS: i64 = 5;
/// Retention window after expiry before `prune_in` deletes rows so an open modal
/// can still observe terminal `expired`/`redeemed`/`revoked` status.
pub const PRUNE_GRACE_SECS: i64 = 3600;
/// Maximum characters kept from a client-supplied device name.
const MAX_DEVICE_NAME_CHARS: usize = 80;

/// Maximum failed redemptions accepted server-wide per 60-second window.
pub const HANDOFF_FAILURES_PER_MINUTE: u32 = 15;
/// Free consecutive failures before exponential backoff kicks in.
pub const HANDOFF_FREE_FAILURES: u32 = 5;
/// Maximum backoff duration after repeated failed redemptions.
const HANDOFF_MAX_BACKOFF: Duration = Duration::from_secs(60);
const HANDOFF_WINDOW: Duration = Duration::from_secs(60);

/// Per-user rate limit on creating new QR pairing codes (15 per minute).
pub(crate) static PAIRING_CREATE_LIMITER: LazyLock<WindowLimiter> =
    LazyLock::new(|| WindowLimiter::new(15, Duration::from_secs(60)));

/// Server-wide failure cap + exponential backoff for unauthenticated
/// redemptions by manual code (`/api/auth/pairing/redeem`).
pub(crate) static HANDOFF_LIMITER: LazyLock<HandoffLimiter> = LazyLock::new(HandoffLimiter::new);

/// Whether a pairing redemption is one `HANDOFF_LIMITER` counts: one by the
/// 8-character manual code alone, which 40 bits make worth guessing. A QR
/// token or a native sign-in code is 256 random bits, so it is never
/// counted, and whoever spends the server's budget on wrong manual codes
/// cannot keep a phone from scanning a QR code or a native app from
/// finishing its single sign-on.
pub(crate) fn redeems_by_manual_code(token: Option<&str>, manual_code: Option<&str>) -> bool {
    let given = |value: Option<&str>| value.is_some_and(|v| !v.trim().is_empty());
    given(manual_code) && !given(token)
}

#[derive(Default)]
struct HandoffLimiterState {
    window_start: Option<Instant>,
    window_failures: u32,
    consecutive_failures: u32,
    blocked_until: Option<Instant>,
}

/// Server-wide brute-force limiter for pairing redemptions by manual code.
pub struct HandoffLimiter {
    state: Mutex<HandoffLimiterState>,
}

impl Default for HandoffLimiter {
    fn default() -> Self {
        Self::new()
    }
}

impl HandoffLimiter {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(HandoffLimiterState::default()),
        }
    }

    /// Checks whether a redemption attempt is admitted at `now`.
    /// Returns `Err(wait)` when the server-wide failure budget is spent or backoff is active.
    pub fn admit(&self, now: Instant) -> Result<(), Duration> {
        let mut s = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(until) = s.blocked_until {
            if now < until {
                return Err(until - now);
            }
            s.blocked_until = None;
        }
        if let Some(start) = s.window_start {
            if now < start + HANDOFF_WINDOW {
                if s.window_failures >= HANDOFF_FAILURES_PER_MINUTE {
                    return Err(start + HANDOFF_WINDOW - now);
                }
            } else {
                s.window_start = None;
                s.window_failures = 0;
            }
        }
        Ok(())
    }

    /// Records a failed redemption attempt at `now`.
    pub fn record_failure(&self, now: Instant) {
        let mut s = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        match s.window_start {
            Some(start) if now < start + HANDOFF_WINDOW => {
                s.window_failures = s.window_failures.saturating_add(1);
            }
            _ => {
                s.window_start = Some(now);
                s.window_failures = 1;
            }
        }
        s.consecutive_failures = s.consecutive_failures.saturating_add(1);
        if s.consecutive_failures > HANDOFF_FREE_FAILURES {
            let shift = (s.consecutive_failures - HANDOFF_FREE_FAILURES - 1).min(6);
            let secs = (1u64 << shift).min(HANDOFF_MAX_BACKOFF.as_secs());
            let until = now + Duration::from_secs(secs);
            s.blocked_until = Some(match s.blocked_until {
                Some(prev) if prev > until => prev,
                _ => until,
            });
        }
    }

    /// Resets consecutive failure backoff after a valid redemption.
    pub fn record_success(&self) {
        let mut s = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        s.consecutive_failures = 0;
        s.blocked_until = None;
    }

    /// Formats a user-facing 429 message for `wait`.
    pub fn rate_limit_message(wait: Duration) -> String {
        format!(
            "Too many failed pairing attempts. {}",
            try_again_in(retry_after_seconds(wait))
        )
    }
}

/// Errors produced by device handoff creation or redemption.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HandoffError {
    BadRequest(String),
    SessionEnded,
    PasswordChangeRequired,
    InvalidOrExpired,
    Expired,
    AlreadyUsed,
    PkceMismatch,
    Database(String),
}

impl HandoffError {
    /// Warm, human-readable error message safe to display directly in clients.
    pub fn user_message(&self) -> String {
        match self {
            HandoffError::BadRequest(msg) => msg.clone(),
            HandoffError::SessionEnded => {
                "Your session has ended. Sign in again to link a device.".to_string()
            }
            HandoffError::PasswordChangeRequired => {
                "Choose a new password on the web app before linking a device.".to_string()
            }
            HandoffError::InvalidOrExpired => {
                "This pairing code is no longer valid. Generate a new one and try again."
                    .to_string()
            }
            HandoffError::Expired => {
                "This pairing code has expired. Generate a new one and try again.".to_string()
            }
            HandoffError::AlreadyUsed => "This pairing code has already been used.".to_string(),
            HandoffError::PkceMismatch => {
                "Sign-in verification failed. Start sign-in again from the app.".to_string()
            }
            HandoffError::Database(_) => {
                "Could not complete device sign-in right now. Try again in a moment.".to_string()
            }
        }
    }
}

impl From<sqlx::Error> for HandoffError {
    fn from(e: sqlx::Error) -> Self {
        HandoffError::Database(e.to_string())
    }
}

/// Account identity verified during atomic handoff redemption.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RedeemedUser {
    pub user_id: String,
    pub username: String,
    pub role: Role,
    pub credentials_version: i64,
}

impl RedeemedUser {
    pub fn into_user_ctx(self) -> UserCtx {
        UserCtx {
            user_id: self.user_id,
            username: self.username,
            role: self.role,
        }
    }
}

/// Generates a 256-bit cryptographically random base64url token (43 chars).
pub fn generate_token() -> String {
    let mut bytes = [0u8; 32];
    rand::fill(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

/// Generates an 8-character Crockford Base32 manual code (40 bits of entropy, normalized).
pub fn generate_manual_code() -> String {
    let mut bytes = [0u8; MANUAL_CODE_LEN];
    rand::fill(&mut bytes);
    bytes
        .iter()
        .map(|b| CROCKFORD_ALPHABET[(b & 0x1F) as usize] as char)
        .collect()
}

/// Renders a crisp inline SVG QR code with a light quiet-zone background so phone cameras
/// lock on reliably against dark UI surfaces.
pub fn render_qr_svg(payload: &str) -> Result<String, String> {
    let code = qrcode::QrCode::with_error_correction_level(payload.as_bytes(), qrcode::EcLevel::M)
        .map_err(|e| format!("Could not generate QR code: {e}"))?;
    let raw = code
        .render::<qrcode::render::svg::Color>()
        .min_dimensions(220, 220)
        .quiet_zone(true)
        .dark_color(qrcode::render::svg::Color("#0F0518"))
        .light_color(qrcode::render::svg::Color("#FFFFFF"))
        .build();
    // Strip the optional XML declaration so the SVG embeds cleanly inline in HTML/Dioxus.
    let svg = match raw.find("<svg") {
        Some(idx) => &raw[idx..],
        None => raw.as_str(),
    };
    Ok(svg.trim().to_string())
}

/// Returns true when `base` uses cleartext `http://` on a non-local, non-private host
/// (such as a public domain or public IP address).
pub fn is_cleartext_public_http(base: &BaseUrl) -> bool {
    if base.is_https() || base.is_loopback() {
        return false;
    }
    let Ok(parsed) = Url::parse(&base.to_string()) else {
        return true;
    };
    let Some(host) = parsed.host() else {
        return true;
    };
    match host {
        Host::Ipv4(ip) => {
            let [a, b, _, _] = ip.octets();
            let is_private = ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                // Tailscale / CGNAT 100.64.0.0/10
                || (a == 100 && (64..=127).contains(&b));
            !is_private
        }
        Host::Ipv6(ip) => {
            let seg0 = ip.segments()[0];
            let is_unique_local = (seg0 & 0xfe00) == 0xfc00;
            let is_link_local = (seg0 & 0xffc0) == 0xfe80;
            !(ip.is_loopback() || is_unique_local || is_link_local)
        }
        Host::Domain(domain) => {
            let lower = domain.to_ascii_lowercase();
            let is_local_name = lower == "localhost"
                || !lower.contains('.')
                || lower.ends_with(".local")
                || lower.ends_with(".lan")
                || lower.ends_with(".home")
                || lower.ends_with(".internal")
                || lower.ends_with(".ts.net");
            !is_local_name
        }
    }
}

/// Sanitizes an optional client device name and falls back to a friendly platform label.
pub fn sanitize_device_name(device_name: Option<&str>, platform: Option<&str>) -> String {
    let cleaned: String = device_name
        .unwrap_or("")
        .chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let truncated: String = cleaned.chars().take(MAX_DEVICE_NAME_CHARS).collect();
    if !truncated.is_empty() {
        return truncated;
    }
    match platform.map(|p| p.trim().to_ascii_lowercase()).as_deref() {
        Some("android") => "Android device".to_string(),
        Some("desktop") => "Desktop app".to_string(),
        Some("ios") => "iOS device".to_string(),
        _ => "Linked device".to_string(),
    }
}

/// Builds the `soulbeet://pair?v=1&s=<encoded_server_url>&t=<token>` QR payload URI.
pub fn build_pairing_uri(server_url: &str, token: &str) -> String {
    let encoded_server: String =
        url::form_urlencoded::byte_serialize(server_url.trim_end_matches('/').as_bytes()).collect();
    format!("soulbeet://pair?v=1&s={encoded_server}&t={token}")
}

/// Creates a new single-use QR pairing code for `user_id`, auto-revoking any prior
/// unredeemed QR codes for that user.
pub(crate) async fn create_qr_pairing_in(
    db: &SqlitePool,
    user_id: &str,
    check: &SessionCheck,
    base_url: &BaseUrl,
    password_change_required: bool,
    now: i64,
) -> Result<CreatePairingResponse, HandoffError> {
    if password_change_required {
        return Err(HandoffError::PasswordChangeRequired);
    }

    let pairing_id = Uuid::new_v4().to_string();
    let token = generate_token();
    let manual_raw = generate_manual_code();
    let manual_display = format_manual_code(&manual_raw);
    let expires_at = now + QR_PAIR_TTL_SECS;

    let server_url = base_url.to_string();
    let qr_uri = build_pairing_uri(&server_url, &token);
    let qr_svg = render_qr_svg(&qr_uri).map_err(HandoffError::Database)?;

    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    if !still_signed_in(&mut tx, user_id, check).await? {
        return Err(HandoffError::SessionEnded);
    }

    // Cap at 1 active unredeemed QR pairing code per user so stale codes cannot linger.
    sqlx::query(
        "UPDATE device_handoff_codes \
         SET revoked_at = ? \
         WHERE user_id = ? AND kind = 'qr_pair' AND redeemed_at IS NULL AND revoked_at IS NULL",
    )
    .bind(now)
    .bind(user_id)
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        "INSERT INTO device_handoff_codes \
         (id, kind, user_id, credentials_version, creator_session_jti, token_hash, \
          manual_code_hash, code_challenge, failed_attempts, expires_at, created_at) \
         VALUES (?, 'qr_pair', ?, ?, ?, ?, ?, NULL, 0, ?, ?)",
    )
    .bind(&pairing_id)
    .bind(user_id)
    .bind(check.credentials_version)
    .bind(&check.session_id)
    .bind(hash(&token))
    .bind(hash(&manual_raw))
    .bind(expires_at)
    .bind(now)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;
    tracing::info!(pairing_id = %pairing_id, user_id = %user_id, "Created QR device pairing code");

    Ok(CreatePairingResponse {
        pairing_id,
        server_url,
        qr_uri,
        qr_svg,
        manual_code: manual_display,
        expires_at,
        ttl_secs: QR_PAIR_TTL_SECS as u64,
        is_cleartext_public_http: is_cleartext_public_http(base_url),
    })
}

type PairingStatusRow = (Option<i64>, Option<String>, Option<i64>, i64);

/// Polls the status of a QR pairing code owned by `user_id`.
/// Returns `Ok(None)` when the ID does not exist or belongs to another user.
pub async fn get_pairing_status_in(
    db: &SqlitePool,
    pairing_id: &str,
    user_id: &str,
    now: i64,
) -> Result<Option<PairingStatusResponse>, HandoffError> {
    let row: Option<PairingStatusRow> = sqlx::query_as(
        "SELECT redeemed_at, redeemed_device_name, revoked_at, expires_at \
         FROM device_handoff_codes \
         WHERE id = ? AND user_id = ? AND kind = 'qr_pair'",
    )
    .bind(pairing_id)
    .bind(user_id)
    .fetch_optional(db)
    .await?;

    let Some((redeemed_at, redeemed_device_name, revoked_at, expires_at)) = row else {
        return Ok(None);
    };

    let state = if redeemed_at.is_some() {
        PairingState::Redeemed
    } else if revoked_at.is_some() {
        PairingState::Revoked
    } else if expires_at <= now {
        PairingState::Expired
    } else {
        PairingState::Pending
    };

    Ok(Some(PairingStatusResponse {
        state,
        redeemed_device_name: if state == PairingState::Redeemed {
            redeemed_device_name
        } else {
            None
        },
    }))
}

/// Explicitly revokes an unredeemed QR pairing code owned by `user_id`.
pub async fn revoke_pairing_in(
    db: &SqlitePool,
    pairing_id: &str,
    user_id: &str,
    now: i64,
) -> Result<bool, HandoffError> {
    let res = sqlx::query(
        "UPDATE device_handoff_codes \
         SET revoked_at = ? \
         WHERE id = ? AND user_id = ? AND kind = 'qr_pair' \
           AND redeemed_at IS NULL AND revoked_at IS NULL",
    )
    .bind(now)
    .bind(pairing_id)
    .bind(user_id)
    .execute(db)
    .await?;

    if res.rows_affected() > 0 {
        tracing::info!(pairing_id = %pairing_id, user_id = %user_id, "Revoked QR device pairing code");
    }
    Ok(res.rows_affected() > 0)
}

async fn load_user_in(
    conn: &mut SqliteConnection,
    user_id: &str,
) -> Result<Option<RedeemedUser>, sqlx::Error> {
    let row: Option<(String, String, Role, i64)> =
        sqlx::query_as("SELECT id, username, role, credentials_version FROM users WHERE id = ?")
            .bind(user_id)
            .fetch_optional(conn)
            .await?;
    Ok(row.map(|(user_id, username, role, credentials_version)| RedeemedUser {
        user_id,
        username,
        role,
        credentials_version,
    }))
}

type QrHandoffRow = (
    String,
    String,
    i64,
    Option<String>,
    i64,
    Option<i64>,
    Option<i64>,
);

/// Atomically redeems a single-use QR pairing code via either its 256-bit `token`
/// or its 8-character Crockford Base32 `manual_code`.
pub async fn redeem_qr_pairing_in(
    db: &SqlitePool,
    token: Option<&str>,
    manual_code: Option<&str>,
    device_name: Option<&str>,
    platform: Option<&str>,
    now: i64,
    password_change_required: impl Fn(&str) -> bool,
) -> Result<RedeemedUser, HandoffError> {
    let clean_token = token.map(str::trim).filter(|s| !s.is_empty());
    let clean_manual = manual_code.map(str::trim).filter(|s| !s.is_empty());

    let (is_manual, lookup_hash) = match (clean_token, clean_manual) {
        (Some(tok), None) => (false, hash(tok)),
        (None, Some(raw_code)) => {
            let Some(normalized) = normalize_manual_code(raw_code) else {
                // Count malformed manual guesses against active codes too.
                let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
                record_failed_manual_guess_in(&mut tx, now).await?;
                tx.commit().await?;
                return Err(HandoffError::InvalidOrExpired);
            };
            (true, hash(&normalized))
        }
        (Some(_), Some(_)) => {
            return Err(HandoffError::BadRequest(
                "Provide either a QR token or a manual code, not both.".to_string(),
            ));
        }
        (None, None) => {
            return Err(HandoffError::BadRequest(
                "Enter a pairing code or scan a QR code to continue.".to_string(),
            ));
        }
    };

    let display_device = sanitize_device_name(device_name, platform);
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;

    let row: Option<QrHandoffRow> = if is_manual {
        sqlx::query_as(
            "SELECT id, user_id, credentials_version, creator_session_jti, \
                    expires_at, redeemed_at, revoked_at \
             FROM device_handoff_codes \
             WHERE manual_code_hash = ? AND kind = 'qr_pair'",
        )
        .bind(&lookup_hash)
        .fetch_optional(&mut *tx)
        .await?
    } else {
        sqlx::query_as(
            "SELECT id, user_id, credentials_version, creator_session_jti, \
                    expires_at, redeemed_at, revoked_at \
             FROM device_handoff_codes \
             WHERE token_hash = ? AND kind = 'qr_pair'",
        )
        .bind(&lookup_hash)
        .fetch_optional(&mut *tx)
        .await?
    };

    let Some((
        pairing_id,
        user_id,
        credentials_version,
        creator_session_jti,
        expires_at,
        redeemed_at,
        revoked_at,
    )) = row
    else {
        if is_manual {
            record_failed_manual_guess_in(&mut tx, now).await?;
            tx.commit().await?;
        }
        return Err(HandoffError::InvalidOrExpired);
    };

    if redeemed_at.is_some() {
        return Err(HandoffError::AlreadyUsed);
    }
    if revoked_at.is_some() {
        return Err(HandoffError::InvalidOrExpired);
    }
    if expires_at <= now {
        return Err(HandoffError::Expired);
    }

    let session_ok = match creator_session_jti {
        Some(ref jti) => {
            still_signed_in(
                &mut tx,
                &user_id,
                &SessionCheck {
                    credentials_version,
                    session_id: jti.clone(),
                },
            )
            .await?
        }
        None => false,
    };

    if !session_ok {
        sqlx::query("UPDATE device_handoff_codes SET revoked_at = ? WHERE id = ?")
            .bind(now)
            .bind(&pairing_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        tracing::info!(pairing_id = %pairing_id, "Rejected QR pairing code because creator session ended");
        return Err(HandoffError::InvalidOrExpired);
    }

    if password_change_required(&user_id) {
        return Err(HandoffError::PasswordChangeRequired);
    }

    let Some(user) = load_user_in(&mut tx, &user_id).await? else {
        return Err(HandoffError::InvalidOrExpired);
    };

    let updated = sqlx::query(
        "UPDATE device_handoff_codes \
         SET redeemed_at = ?, redeemed_device_name = ? \
         WHERE id = ? AND redeemed_at IS NULL AND revoked_at IS NULL AND expires_at > ?",
    )
    .bind(now)
    .bind(&display_device)
    .bind(&pairing_id)
    .bind(now)
    .execute(&mut *tx)
    .await?;

    if updated.rows_affected() != 1 {
        return Err(HandoffError::AlreadyUsed);
    }

    tx.commit().await?;
    tracing::info!(
        pairing_id = %pairing_id,
        user_id = %user.user_id,
        device = %display_device,
        "Redeemed QR device pairing code"
    );
    Ok(user)
}

async fn record_failed_manual_guess_in(
    conn: &mut SqliteConnection,
    now: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE device_handoff_codes \
         SET failed_attempts = failed_attempts + 1, \
             revoked_at = CASE WHEN failed_attempts + 1 >= ? THEN ? ELSE revoked_at END \
         WHERE kind = 'qr_pair' AND redeemed_at IS NULL AND revoked_at IS NULL AND expires_at > ?",
    )
    .bind(MAX_MANUAL_CODE_ATTEMPTS)
    .bind(now)
    .bind(now)
    .execute(conn)
    .await?;
    Ok(())
}

/// Issues a 60-second, single-use, PKCE-bound handoff code after the server completes
/// an OIDC callback for a native Android or Desktop app.
pub async fn create_native_oidc_code_in(
    db: &SqlitePool,
    user_id: &str,
    credentials_version: i64,
    code_challenge: &str,
    now: i64,
) -> Result<String, HandoffError> {
    let handoff_id = Uuid::new_v4().to_string();
    let code = generate_token();
    let expires_at = now + OIDC_NATIVE_TTL_SECS;

    sqlx::query(
        "INSERT INTO device_handoff_codes \
         (id, kind, user_id, credentials_version, creator_session_jti, token_hash, \
          manual_code_hash, code_challenge, failed_attempts, expires_at, created_at) \
         VALUES (?, 'oidc_native', ?, ?, NULL, ?, NULL, ?, 0, ?, ?)",
    )
    .bind(&handoff_id)
    .bind(user_id)
    .bind(credentials_version)
    .bind(hash(&code))
    .bind(code_challenge)
    .bind(expires_at)
    .bind(now)
    .execute(db)
    .await?;

    tracing::info!(handoff_id = %handoff_id, user_id = %user_id, "Issued native OIDC handoff code");
    Ok(code)
}

type OidcHandoffRow = (
    String,
    String,
    i64,
    Option<String>,
    i64,
    Option<i64>,
    Option<i64>,
);

/// Atomically exchanges a native OIDC handoff code + PKCE `code_verifier` for the
/// signed-in user identity. Any PKCE mismatch revokes the code immediately.
pub async fn exchange_native_oidc_code_in(
    db: &SqlitePool,
    code: &str,
    code_verifier: &str,
    device_name: Option<&str>,
    platform: Option<&str>,
    now: i64,
    password_change_required: impl Fn(&str) -> bool,
) -> Result<RedeemedUser, HandoffError> {
    let code = code.trim();
    if code.is_empty() {
        return Err(HandoffError::BadRequest(
            "Sign-in code is missing.".to_string(),
        ));
    }
    if !valid_verifier(code_verifier) {
        return Err(HandoffError::PkceMismatch);
    }

    let computed_challenge = s256(code_verifier);
    let display_device = sanitize_device_name(device_name, platform);

    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let row: Option<OidcHandoffRow> = sqlx::query_as(
        "SELECT id, user_id, credentials_version, code_challenge, \
                expires_at, redeemed_at, revoked_at \
         FROM device_handoff_codes \
         WHERE token_hash = ? AND kind = 'oidc_native'",
    )
    .bind(hash(code))
    .fetch_optional(&mut *tx)
    .await?;

    let Some((
        handoff_id,
        user_id,
        credentials_version,
        expected_challenge,
        expires_at,
        redeemed_at,
        revoked_at,
    )) = row
    else {
        return Err(HandoffError::InvalidOrExpired);
    };

    if redeemed_at.is_some() {
        return Err(HandoffError::AlreadyUsed);
    }
    if revoked_at.is_some() {
        return Err(HandoffError::InvalidOrExpired);
    }
    if expires_at <= now {
        return Err(HandoffError::Expired);
    }

    let challenge_matches = expected_challenge
        .as_deref()
        .is_some_and(|expected| constant_time_eq(expected.as_bytes(), computed_challenge.as_bytes()));
    if !challenge_matches {
        // Immediately burn the code so an intercepted code cannot be retried.
        sqlx::query("UPDATE device_handoff_codes SET revoked_at = ? WHERE id = ?")
            .bind(now)
            .bind(&handoff_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        tracing::warn!(handoff_id = %handoff_id, "Revoked native OIDC handoff code after PKCE mismatch");
        return Err(HandoffError::PkceMismatch);
    }

    if password_change_required(&user_id) {
        return Err(HandoffError::PasswordChangeRequired);
    }

    let Some(user) = load_user_in(&mut tx, &user_id).await? else {
        return Err(HandoffError::InvalidOrExpired);
    };
    if user.credentials_version != credentials_version {
        sqlx::query("UPDATE device_handoff_codes SET revoked_at = ? WHERE id = ?")
            .bind(now)
            .bind(&handoff_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        return Err(HandoffError::InvalidOrExpired);
    }

    let updated = sqlx::query(
        "UPDATE device_handoff_codes \
         SET redeemed_at = ?, redeemed_device_name = ? \
         WHERE id = ? AND redeemed_at IS NULL AND revoked_at IS NULL AND expires_at > ?",
    )
    .bind(now)
    .bind(&display_device)
    .bind(&handoff_id)
    .bind(now)
    .execute(&mut *tx)
    .await?;

    if updated.rows_affected() != 1 {
        return Err(HandoffError::AlreadyUsed);
    }

    tx.commit().await?;
    tracing::info!(
        handoff_id = %handoff_id,
        user_id = %user.user_id,
        device = %display_device,
        "Exchanged native OIDC handoff code"
    );
    Ok(user)
}

/// Deletes expired handoff rows past the grace window so `device_handoff_codes` stays bounded.
pub async fn prune_in(db: &SqlitePool, now: i64) -> Result<u64, sqlx::Error> {
    let cutoff = now - PRUNE_GRACE_SECS;
    let res = sqlx::query("DELETE FROM device_handoff_codes WHERE expires_at <= ?")
        .bind(cutoff)
        .execute(db)
        .await?;
    Ok(res.rows_affected())
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connection::test_util::{add_user, fresh_session};
    use crate::db::test_db;
    use shared::handoff::parse_pairing_uri;

    fn https_base() -> BaseUrl {
        BaseUrl::parse("https://music.example.com").unwrap()
    }

    #[test]
    fn cleartext_public_http_classification_allows_lan_and_tailscale() {
        for safe in [
            "https://music.example.com",
            "http://localhost:9765",
            "http://127.0.0.1:9765",
            "http://192.168.1.50:9765",
            "http://10.0.0.5:9765",
            "http://172.16.4.2:9765",
            "http://100.88.12.4:9765",
            "http://soulbeet.local:9765",
            "http://nas:9765",
            "http://home.ts.net:9765",
        ] {
            assert!(
                !is_cleartext_public_http(&BaseUrl::parse(safe).unwrap()),
                "expected safe: {safe}"
            );
        }
        for unsafe_http in [
            "http://music.example.com",
            "http://music.example.com:9765",
            "http://203.0.113.10:9765",
        ] {
            assert!(
                is_cleartext_public_http(&BaseUrl::parse(unsafe_http).unwrap()),
                "expected cleartext warning: {unsafe_http}"
            );
        }
    }

    #[test]
    fn qr_svg_renders_valid_svg_markup_for_pairing_uri() {
        let tok = generate_token();
        assert_eq!(tok.len(), 43);
        let uri = build_pairing_uri("https://music.example.com", &tok);
        let parsed = parse_pairing_uri(&uri).unwrap();
        assert_eq!(parsed.server_url, "https://music.example.com");
        assert_eq!(parsed.token, tok);

        let svg = render_qr_svg(&uri).unwrap();
        assert!(svg.starts_with("<svg"));
        assert!(svg.contains("</svg>"));
        assert!(svg.contains("#0F0518"));
    }

    #[test]
    fn only_a_redemption_by_manual_code_alone_is_counted() {
        assert!(redeems_by_manual_code(None, Some("ABCD-EFGH")));
        assert!(redeems_by_manual_code(Some("  "), Some("ABCD-EFGH")));
        // Malformed or not, a manual code is a guess.
        assert!(redeems_by_manual_code(None, Some("x")));
        assert!(!redeems_by_manual_code(Some("qr-token"), None));
        assert!(!redeems_by_manual_code(Some("qr-token"), Some(" ")));
        // Both or neither is a bad request, refused before any code is read.
        assert!(!redeems_by_manual_code(Some("qr-token"), Some("ABCD-EFGH")));
        assert!(!redeems_by_manual_code(None, None));
    }

    #[test]
    fn handoff_limiter_enforces_backoff_and_window_cap() {
        let limiter = HandoffLimiter::new();
        let t0 = Instant::now();

        // First 5 failures stay within free attempts.
        for _ in 0..HANDOFF_FREE_FAILURES {
            assert!(limiter.admit(t0).is_ok());
            limiter.record_failure(t0);
        }
        assert!(limiter.admit(t0).is_ok());
        // 6th failure triggers 1s backoff.
        limiter.record_failure(t0);
        assert!(limiter.admit(t0).is_err());
        assert!(limiter.admit(t0 + Duration::from_secs(2)).is_ok());

        // Reaching 15 failures in a 60s window blocks for the rest of the window.
        let t1 = t0 + Duration::from_secs(2);
        for _ in 0..(HANDOFF_FAILURES_PER_MINUTE - HANDOFF_FREE_FAILURES - 1) {
            limiter.record_failure(t1);
        }
        // Reset backoff via success does not erase the window budget? Actually success resets
        // consecutive backoff only, window still blocks after 15 failures.
        assert!(limiter.admit(t1).is_err());
        // After 61s window resets cleanly.
        assert!(limiter.admit(t0 + Duration::from_secs(62)).is_ok());
    }

    #[tokio::test]
    async fn qr_pairing_lifecycle_status_isolation_and_replay_rejection() {
        let db = test_db::migrated().await;
        add_user(&db, "u1", "alice").await;
        add_user(&db, "u2", "bob").await;

        let created = create_qr_pairing_in(
            &db,
            "u1",
            &fresh_session(),
            &https_base(),
            false,
            1_000,
        )
        .await
        .unwrap();

        assert_eq!(created.ttl_secs, 90);
        assert_eq!(created.expires_at, 1_090);
        assert!(!created.is_cleartext_public_http);
        assert!(created.qr_svg.contains("<svg"));
        assert_eq!(created.manual_code.len(), 9); // XXXX-XXXX

        // Owner sees Pending; another user gets None (ownership enforced).
        let st = get_pairing_status_in(&db, &created.pairing_id, "u1", 1_010)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(st.state, PairingState::Pending);
        assert_eq!(st.redeemed_device_name, None);
        assert_eq!(
            get_pairing_status_in(&db, &created.pairing_id, "u2", 1_010)
                .await
                .unwrap(),
            None
        );

        // Token is stored hashed, never in plaintext.
        let parsed = parse_pairing_uri(&created.qr_uri).unwrap();
        let raw_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM device_handoff_codes WHERE token_hash = ? OR manual_code_hash = ?",
        )
        .bind(&parsed.token)
        .bind(&created.manual_code)
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(raw_count, 0);

        // Redeem via QR token succeeds once.
        let redeemed = redeem_qr_pairing_in(
            &db,
            Some(&parsed.token),
            None,
            Some("Pixel 8"),
            Some("android"),
            1_020,
            |_| false,
        )
        .await
        .unwrap();
        assert_eq!(redeemed.user_id, "u1");
        assert_eq!(redeemed.username, "alice");

        // Owner status immediately reflects Redeemed + device name.
        let st = get_pairing_status_in(&db, &created.pairing_id, "u1", 1_021)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(st.state, PairingState::Redeemed);
        assert_eq!(st.redeemed_device_name.as_deref(), Some("Pixel 8"));

        // Replaying either token or manual code is rejected with AlreadyUsed.
        assert_eq!(
            redeem_qr_pairing_in(
                &db,
                Some(&parsed.token),
                None,
                Some("Evil"),
                None,
                1_022,
                |_| false
            )
            .await
            .unwrap_err(),
            HandoffError::AlreadyUsed
        );
        assert_eq!(
            redeem_qr_pairing_in(
                &db,
                None,
                Some(&created.manual_code),
                Some("Evil"),
                None,
                1_022,
                |_| false
            )
            .await
            .unwrap_err(),
            HandoffError::AlreadyUsed
        );
    }

    #[tokio::test]
    async fn qr_pairing_expires_revokes_and_honors_creator_session_and_brute_force_cap() {
        let db = test_db::migrated().await;
        add_user(&db, "u1", "alice").await;

        // 1. Expiry
        let first = create_qr_pairing_in(&db, "u1", &fresh_session(), &https_base(), false, 1_000)
            .await
            .unwrap();
        assert_eq!(
            get_pairing_status_in(&db, &first.pairing_id, "u1", 1_090)
                .await
                .unwrap()
                .unwrap()
                .state,
            PairingState::Expired
        );
        assert_eq!(
            redeem_qr_pairing_in(&db, None, Some(&first.manual_code), None, None, 1_090, |_| false)
                .await
                .unwrap_err(),
            HandoffError::Expired
        );

        // 2. Creating a second code auto-revokes an active first code.
        let a = create_qr_pairing_in(&db, "u1", &fresh_session(), &https_base(), false, 2_000)
            .await
            .unwrap();
        let b = create_qr_pairing_in(&db, "u1", &fresh_session(), &https_base(), false, 2_005)
            .await
            .unwrap();
        assert_eq!(
            get_pairing_status_in(&db, &a.pairing_id, "u1", 2_006)
                .await
                .unwrap()
                .unwrap()
                .state,
            PairingState::Revoked
        );
        assert_eq!(
            get_pairing_status_in(&db, &b.pairing_id, "u1", 2_006)
                .await
                .unwrap()
                .unwrap()
                .state,
            PairingState::Pending
        );

        // 3. 5 wrong manual guesses auto-revoke the active code.
        for _ in 0..MAX_MANUAL_CODE_ATTEMPTS {
            let err = redeem_qr_pairing_in(&db, None, Some("0000-0000"), None, None, 2_010, |_| {
                false
            })
            .await
            .unwrap_err();
            assert_eq!(err, HandoffError::InvalidOrExpired);
        }
        assert_eq!(
            get_pairing_status_in(&db, &b.pairing_id, "u1", 2_011)
                .await
                .unwrap()
                .unwrap()
                .state,
            PairingState::Revoked
        );
        // Even the real manual code is now rejected.
        assert_eq!(
            redeem_qr_pairing_in(&db, None, Some(&b.manual_code), None, None, 2_012, |_| false)
                .await
                .unwrap_err(),
            HandoffError::InvalidOrExpired
        );

        // 4. Creator signs out (revoked_sessions) or changes password -> QR dies instantly.
        let c = create_qr_pairing_in(&db, "u1", &fresh_session(), &https_base(), false, 3_000)
            .await
            .unwrap();
        sqlx::query("INSERT INTO revoked_sessions (jti, expires_at) VALUES ('fresh-session', 9999999)")
            .execute(&db)
            .await
            .unwrap();
        assert_eq!(
            redeem_qr_pairing_in(&db, None, Some(&c.manual_code), None, None, 3_010, |_| false)
                .await
                .unwrap_err(),
            HandoffError::InvalidOrExpired
        );

        // 5. Password change required blocks both creation and redemption.
        let check2 = SessionCheck {
            credentials_version: 0,
            session_id: "active-session-2".to_string(),
        };
        assert_eq!(
            create_qr_pairing_in(&db, "u1", &check2, &https_base(), true, 4_000)
                .await
                .unwrap_err(),
            HandoffError::PasswordChangeRequired
        );
        let d = create_qr_pairing_in(&db, "u1", &check2, &https_base(), false, 4_000)
            .await
            .unwrap();
        assert_eq!(
            redeem_qr_pairing_in(&db, None, Some(&d.manual_code), None, None, 4_010, |uid| {
                uid == "u1"
            })
            .await
            .unwrap_err(),
            HandoffError::PasswordChangeRequired
        );

        // 6. Explicit revoke works for owner and ignores other users.
        assert!(!revoke_pairing_in(&db, &d.pairing_id, "u2", 4_020).await.unwrap());
        assert!(revoke_pairing_in(&db, &d.pairing_id, "u1", 4_020).await.unwrap());
        assert_eq!(
            get_pairing_status_in(&db, &d.pairing_id, "u1", 4_021)
                .await
                .unwrap()
                .unwrap()
                .state,
            PairingState::Revoked
        );

        // 7. Pruning removes old expired rows.
        let pruned = prune_in(&db, 10_000).await.unwrap();
        assert!(pruned >= 4);
    }

    #[tokio::test]
    async fn native_oidc_code_enforces_pkce_s256_single_use_and_revokes_on_mismatch() {
        let db = test_db::migrated().await;
        add_user(&db, "u1", "alice").await;

        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        let challenge = s256(verifier);

        // Wrong verifier immediately burns the code so even the right verifier fails afterwards.
        let code1 = create_native_oidc_code_in(&db, "u1", 0, &challenge, 1_000)
            .await
            .unwrap();
        let wrong_verifier = "xBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        assert_eq!(
            exchange_native_oidc_code_in(
                &db,
                &code1,
                wrong_verifier,
                Some("Desktop"),
                Some("desktop"),
                1_010,
                |_| false
            )
            .await
            .unwrap_err(),
            HandoffError::PkceMismatch
        );
        assert_eq!(
            exchange_native_oidc_code_in(
                &db,
                &code1,
                verifier,
                Some("Desktop"),
                Some("desktop"),
                1_011,
                |_| false
            )
            .await
            .unwrap_err(),
            HandoffError::InvalidOrExpired
        );

        // Valid verifier succeeds once, replay fails with AlreadyUsed.
        let code2 = create_native_oidc_code_in(&db, "u1", 0, &challenge, 2_000)
            .await
            .unwrap();
        let user = exchange_native_oidc_code_in(
            &db,
            &code2,
            verifier,
            Some("Linux Laptop"),
            Some("desktop"),
            2_015,
            |_| false,
        )
        .await
        .unwrap();
        assert_eq!(user.user_id, "u1");
        assert_eq!(user.username, "alice");
        assert_eq!(
            exchange_native_oidc_code_in(
                &db,
                &code2,
                verifier,
                Some("Linux Laptop"),
                Some("desktop"),
                2_016,
                |_| false
            )
            .await
            .unwrap_err(),
            HandoffError::AlreadyUsed
        );

        // Expired code fails.
        let code3 = create_native_oidc_code_in(&db, "u1", 0, &challenge, 3_000)
            .await
            .unwrap();
        assert_eq!(
            exchange_native_oidc_code_in(&db, &code3, verifier, None, None, 3_060, |_| false)
                .await
                .unwrap_err(),
            HandoffError::Expired
        );
    }

    #[tokio::test]
    async fn password_change_and_user_deletion_invalidate_unredeemed_codes_and_minted_jwts() {
        use crate::models::user::User;
        use crate::secret_key::SecretKey;
        use crate::server_fns::guard::load_session;

        let db = test_db::migrated().await;
        let user = User::create_in(&db, "carol", "initial-pw").await.unwrap();
        let key = SecretKey::new("k".repeat(32));

        let session_check = SessionCheck {
            credentials_version: user.credentials_version,
            session_id: "carol-web-session".to_string(),
        };

        // 1. Create + redeem QR code -> mint Bearer JWT -> verify load_session accepts it.
        let first = create_qr_pairing_in(
            &db,
            &user.id,
            &session_check,
            &https_base(),
            false,
            1_000,
        )
        .await
        .unwrap();
        let parsed = parse_pairing_uri(&first.qr_uri).unwrap();
        let redeemed = redeem_qr_pairing_in(
            &db,
            Some(&parsed.token),
            None,
            Some("Carol Phone"),
            Some("android"),
            1_010,
            |_| false,
        )
        .await
        .unwrap();
        let jwt = crate::auth::create_token(&key, &redeemed.user_id, redeemed.credentials_version)
            .unwrap();
        let ctx = load_session(Some(&jwt), &db, &key).await.unwrap();
        assert_eq!(ctx.user_id, user.id);

        // 2. Create a second unredeemed QR code, then change password -> BOTH the unredeemed QR
        //    and the previously minted Bearer JWT are immediately rejected.
        let second = create_qr_pairing_in(
            &db,
            &user.id,
            &session_check,
            &https_base(),
            false,
            1_020,
        )
        .await
        .unwrap();
        User::update_password_in(&db, &user.id, "rotated-pw")
            .await
            .unwrap();

        assert!(load_session(Some(&jwt), &db, &key).await.is_err());
        assert_eq!(
            redeem_qr_pairing_in(
                &db,
                None,
                Some(&second.manual_code),
                Some("Stale Scan"),
                None,
                1_025,
                |_| false
            )
            .await
            .unwrap_err(),
            HandoffError::InvalidOrExpired
        );

        // 3. Deleting the user cascades to device_handoff_codes (no orphaned rows).
        sqlx::query("DELETE FROM users WHERE id = ?")
            .bind(&user.id)
            .execute(&db)
            .await
            .unwrap();
        let remaining: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM device_handoff_codes WHERE user_id = ?",
        )
        .bind(&user.id)
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(remaining, 0);
    }
}
