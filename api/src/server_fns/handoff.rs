//! Server functions for QR device pairing and native OIDC handoff exchange.

use dioxus::prelude::*;
use shared::handoff::{
    CreatePairingResponse, NativeAuthExchangeResponse, PairingStatusResponse,
};

#[cfg(feature = "server")]
use axum::http::{HeaderMap, Uri};
#[cfg(feature = "server")]
use tower_cookies::Cookies;

#[cfg(feature = "server")]
use crate::{
    base_url::request_base_with_proxy,
    config::CONFIG,
    db::DB,
    handoff::{
        create_qr_pairing_in, exchange_native_oidc_code_in, get_pairing_status_in,
        redeem_qr_pairing_in, revoke_pairing_in, HandoffError, HandoffLimiter, RedeemedUser,
        HANDOFF_LIMITER, PAIRING_CREATE_LIMITER,
    },
    oauth::codes::SessionCheck,
    oauth::limits::{retry_after_seconds, try_again_in},
    server_fns::{
        check_account,
        client::build_client_bootstrap_for_user,
        forbidden_error,
        guard::{
            extract_session_token, load_session_claims, AuthSession, PasswordChangeSession,
            PASSWORD_CHANGE_REQUIRED,
        },
        rate_limited_error, refusal_error, server_error, sign_in_wait_error, unauthorized_error,
    },
};
#[cfg(feature = "server")]
use shared::handoff::PairingRefusal;

#[cfg(feature = "server")]
fn is_cross_site_fetch(headers: &HeaderMap) -> bool {
    headers
        .get("sec-fetch-site")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .is_some_and(|v| v.eq_ignore_ascii_case("cross-site"))
}

#[cfg(feature = "server")]
fn map_handoff_error(err: HandoffError) -> ServerFnError {
    match err {
        HandoffError::SessionEnded => unauthorized_error(err.user_message()),
        HandoffError::PasswordChangeRequired => forbidden_error(err.user_message()),
        HandoffError::BadRequest(_)
        | HandoffError::InvalidOrExpired
        | HandoffError::Expired
        | HandoffError::AlreadyUsed
        | HandoffError::PkceMismatch => refusal_error(err.user_message()),
        HandoffError::Database(ref detail) => {
            tracing::error!("Device handoff database error: {detail}");
            server_error(err.user_message())
        }
    }
}

/// The refusal with what a client needs to say it in its own words.
#[cfg(feature = "server")]
fn because(refusal: PairingRefusal, error: ServerFnError) -> ServerFnError {
    match error {
        ServerFnError::ServerError { message, code, .. } => ServerFnError::ServerError {
            message,
            code,
            details: Some(serde_json::json!(refusal)),
        },
        other => other,
    }
}

#[cfg(feature = "server")]
fn too_many_codes_error(wait: std::time::Duration) -> ServerFnError {
    let seconds = retry_after_seconds(wait);
    because(
        PairingRefusal::Wait { seconds },
        rate_limited_error(format!(
            "Too many pairing codes created. {}",
            try_again_in(seconds)
        )),
    )
}

#[cfg(feature = "server")]
async fn finish_native_exchange(
    redeemed: RedeemedUser,
) -> Result<NativeAuthExchangeResponse, ServerFnError> {
    let key = crate::secret_key::current();
    let auth_token =
        crate::auth::create_token(key, &redeemed.user_id, redeemed.credentials_version)
            .map_err(|e| {
                tracing::error!("Could not mint bearer token for handoff: {e}");
                server_error("Could not start a device session. Try again in a moment.")
            })?;
    let role_str = if redeemed.role.is_admin() {
        "admin".to_string()
    } else {
        "user".to_string()
    };
    let user_ctx = redeemed.into_user_ctx();
    let bootstrap = build_client_bootstrap_for_user(&user_ctx).await?;

    Ok(NativeAuthExchangeResponse {
        auth_token,
        auth_kind: "bearer".to_string(),
        user_id: user_ctx.user_id,
        username: user_ctx.username,
        role: role_str,
        password_change_required: false,
        bootstrap,
    })
}

/// Mints a short-lived (90s), single-use QR device pairing code and 8-character
/// Crockford Base32 manual fallback code for the currently signed-in user, who
/// must be `expected_user_id` where a client names one and must have a password
/// of their own.
#[post("/api/auth/pairing/create", auth: PasswordChangeSession, cookies: Cookies, headers: HeaderMap, uri: Uri)]
pub async fn create_pairing_code(
    expected_user_id: Option<String>,
) -> Result<CreatePairingResponse, ServerFnError> {
    if is_cross_site_fetch(&headers) {
        return Err(forbidden_error("Cross-site requests are not allowed."));
    }
    check_account(&auth.0.user_id, expected_user_id.as_deref())
        .map_err(|error| because(PairingRefusal::OtherAccount, error))?;
    if crate::security::password_change_required(&auth.0.user_id) {
        let error = forbidden_error(PASSWORD_CHANGE_REQUIRED);
        return Err(because(PairingRefusal::ChoosePassword, error));
    }

    if let Err(wait) = PAIRING_CREATE_LIMITER.admit(&auth.0.user_id, std::time::Instant::now()) {
        return Err(too_many_codes_error(wait));
    }

    let token = extract_session_token(Some(&cookies), &headers);
    let (_ctx, claims) = load_session_claims(token.as_deref(), &DB, crate::secret_key::current())
        .await
        .map_err(|(_, msg)| unauthorized_error(msg))?;

    let base_url = request_base_with_proxy(
        &headers,
        &uri,
        CONFIG.public_url(),
        crate::config::trust_proxy_headers(),
    )
    .map_err(|e| {
        tracing::error!("Could not determine server URL for QR pairing: {e}");
        server_error("Could not determine this server's web address.")
    })?;

    let check = SessionCheck {
        credentials_version: claims.ver,
        session_id: claims.jti,
    };
    let now = chrono::Utc::now().timestamp();
    create_qr_pairing_in(
        &DB,
        &auth.0.user_id,
        &check,
        &base_url,
        crate::security::password_change_required(&auth.0.user_id),
        now,
    )
    .await
    .map_err(map_handoff_error)
}

/// Polls the status of a QR device pairing code created by the signed-in user.
#[get("/api/auth/pairing/status?id", auth: AuthSession)]
pub async fn get_pairing_status(id: String) -> Result<PairingStatusResponse, ServerFnError> {
    let trimmed = id.trim();
    if trimmed.is_empty() {
        return Err(refusal_error("Pairing code ID is required."));
    }
    let now = chrono::Utc::now().timestamp();
    match get_pairing_status_in(&DB, trimmed, &auth.0.user_id, now)
        .await
        .map_err(map_handoff_error)?
    {
        Some(status) => Ok(status),
        None => Err(refusal_error("Pairing code not found.")),
    }
}

/// Revokes an active QR device pairing code owned by the signed-in user.
#[post("/api/auth/pairing/revoke", auth: AuthSession, headers: HeaderMap)]
pub async fn revoke_pairing_code(pairing_id: String) -> Result<(), ServerFnError> {
    if is_cross_site_fetch(&headers) {
        return Err(forbidden_error("Cross-site requests are not allowed."));
    }
    let trimmed = pairing_id.trim();
    if trimmed.is_empty() {
        return Err(refusal_error("Pairing code ID is required."));
    }
    let now = chrono::Utc::now().timestamp();
    revoke_pairing_in(&DB, trimmed, &auth.0.user_id, now)
        .await
        .map_err(map_handoff_error)?;
    Ok(())
}

/// Redeems a single-use QR token or 8-character manual pairing code in exchange for a
/// 30-day Bearer JWT and full `ClientBootstrap` coordinates.
#[post("/api/auth/pairing/redeem")]
pub async fn redeem_pairing_code(
    token: Option<String>,
    manual_code: Option<String>,
    device_name: Option<String>,
    platform: Option<String>,
) -> Result<NativeAuthExchangeResponse, ServerFnError> {
    let instant = std::time::Instant::now();
    if let Err(wait) = HANDOFF_LIMITER.admit(instant) {
        return Err(sign_in_wait_error(HandoffLimiter::rate_limit_message(wait), wait));
    }

    let now = chrono::Utc::now().timestamp();
    let redeemed = match redeem_qr_pairing_in(
        &DB,
        token.as_deref(),
        manual_code.as_deref(),
        device_name.as_deref(),
        platform.as_deref(),
        now,
        crate::security::password_change_required,
    )
    .await
    {
        Ok(user) => {
            HANDOFF_LIMITER.record_success();
            user
        }
        Err(err) => {
            HANDOFF_LIMITER.record_failure(std::time::Instant::now());
            return Err(map_handoff_error(err));
        }
    };

    finish_native_exchange(redeemed).await
}

/// Exchanges a 60-second single-use native OIDC handoff code + PKCE S256 verifier
/// for a 30-day Bearer JWT and full `ClientBootstrap` coordinates.
#[post("/api/auth/handoff/exchange")]
pub async fn exchange_native_handoff(
    code: String,
    code_verifier: String,
    device_name: Option<String>,
    platform: Option<String>,
) -> Result<NativeAuthExchangeResponse, ServerFnError> {
    let instant = std::time::Instant::now();
    if let Err(wait) = HANDOFF_LIMITER.admit(instant) {
        return Err(sign_in_wait_error(HandoffLimiter::rate_limit_message(wait), wait));
    }

    let now = chrono::Utc::now().timestamp();
    let redeemed = match exchange_native_oidc_code_in(
        &DB,
        &code,
        &code_verifier,
        device_name.as_deref(),
        platform.as_deref(),
        now,
        crate::security::password_change_required,
    )
    .await
    {
        Ok(user) => {
            HANDOFF_LIMITER.record_success();
            user
        }
        Err(err) => {
            HANDOFF_LIMITER.record_failure(std::time::Instant::now());
            return Err(map_handoff_error(err));
        }
    };

    finish_native_exchange(redeemed).await
}

#[cfg(all(test, feature = "server"))]
mod tests {
    use super::*;

    #[test]
    fn too_many_codes_name_the_wait_beside_the_text() {
        let error = too_many_codes_error(std::time::Duration::from_millis(41_200));
        let ServerFnError::ServerError {
            message,
            code,
            details,
        } = error
        else {
            panic!("not a server error");
        };
        assert_eq!(code, 429);
        assert_eq!(
            message,
            "Too many pairing codes created. Try again in 42 seconds."
        );
        assert_eq!(
            details,
            Some(serde_json::json!({"reason": "wait", "seconds": 42}))
        );
    }
}
