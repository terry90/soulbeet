//! Shared WASM-safe DTOs and URI/code helpers for QR device pairing and
//! native OIDC sign-in handoff.

use percent_encoding::percent_decode_str;
use serde::{Deserialize, Serialize};

use crate::client::ClientBootstrap;

/// Crockford Base32 alphabet (32 characters, excluding I, L, O, U).
pub const CROCKFORD_ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// Length of an unformatted manual pairing code (8 Crockford Base32 chars = 40 bits).
pub const MANUAL_CODE_LEN: usize = 8;

/// Lifecycle state of a QR device pairing code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PairingState {
    Pending,
    Redeemed,
    Expired,
    Revoked,
}

/// Response returned by `POST /api/auth/pairing/create` to render the Web QR modal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatePairingResponse {
    pub pairing_id: String,
    pub server_url: String,
    pub qr_uri: String,
    pub qr_svg: String,
    pub manual_code: String,
    pub expires_at: i64,
    pub ttl_secs: u64,
    pub is_cleartext_public_http: bool,
}

/// Response returned by `GET /api/auth/pairing/status?id=<pairing_id>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairingStatusResponse {
    pub state: PairingState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub redeemed_device_name: Option<String>,
}

/// Request payload for `POST /api/auth/pairing/redeem`.
/// Exactly one of `token` (from QR scan) or `manual_code` (`XXXX-XXXX`) must be provided.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RedeemPairingRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manual_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
}

/// Request payload for `POST /api/auth/handoff/exchange` (native OIDC callback exchange).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeExchangeRequest {
    pub code: String,
    pub code_verifier: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
}

/// Response returned by both `POST /api/auth/pairing/redeem` and
/// `POST /api/auth/handoff/exchange`: a scoped 30-day Bearer JWT plus full
/// `ClientBootstrap` coordinates for single-round-trip native onboarding.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NativeAuthExchangeResponse {
    pub auth_token: String,
    pub auth_kind: String,
    pub user_id: String,
    pub username: String,
    pub role: String,
    pub password_change_required: bool,
    pub bootstrap: ClientBootstrap,
}

/// Parsed fields of a `soulbeet://pair?v=1&s=<server_url>&t=<token>` QR payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedPairingUri {
    pub server_url: String,
    pub token: String,
}

/// Normalizes a human-typed Crockford Base32 pairing code by stripping spaces and
/// hyphens, uppercasing, and mapping common lookalikes (`O` -> `0`, `I`/`L` -> `1`).
/// Returns `None` if the normalized code is not exactly 8 valid Crockford Base32 characters.
pub fn normalize_manual_code(raw: &str) -> Option<String> {
    let mut out = String::with_capacity(MANUAL_CODE_LEN);
    for ch in raw.chars() {
        if ch.is_ascii_whitespace() || ch == '-' {
            continue;
        }
        if !ch.is_ascii() {
            return None;
        }
        let upper = match ch.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            c => c,
        };
        if !CROCKFORD_ALPHABET.contains(&(upper as u8)) {
            return None;
        }
        out.push(upper);
        if out.len() > MANUAL_CODE_LEN {
            return None;
        }
    }
    (out.len() == MANUAL_CODE_LEN).then_some(out)
}

/// Formats an 8-character normalized manual code as `XXXX-XXXX`.
pub fn format_manual_code(normalized: &str) -> String {
    if normalized.len() == MANUAL_CODE_LEN {
        format!("{}-{}", &normalized[..4], &normalized[4..])
    } else {
        normalized.to_string()
    }
}

/// Parses a `soulbeet://pair?v=1&s=<encoded_server_url>&t=<token>` URI.
pub fn parse_pairing_uri(raw: &str) -> Option<ParsedPairingUri> {
    let trimmed = raw.trim();
    let rest = trimmed.strip_prefix("soulbeet://pair?")?;
    let mut version: Option<String> = None;
    let mut server_url: Option<String> = None;
    let mut token: Option<String> = None;

    for pair in rest.split('&') {
        let (k, v) = pair.split_once('=')?;
        let decoded = percent_decode_str(v).decode_utf8().ok()?.into_owned();
        match k {
            "v" => version = Some(decoded),
            "s" => server_url = Some(decoded),
            "t" => token = Some(decoded),
            _ => {}
        }
    }

    if version.as_deref() != Some("1") {
        return None;
    }
    let server_url = server_url
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| s.starts_with("http://") || s.starts_with("https://"))?;
    let token = token.filter(|t| {
        (32..=128).contains(&t.len())
            && t.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    })?;

    Some(ParsedPairingUri { server_url, token })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_code_normalization_handles_hyphens_spaces_and_lookalikes() {
        assert_eq!(
            normalize_manual_code("k7p4-m9x2").as_deref(),
            Some("K7P4M9X2")
        );
        assert_eq!(
            normalize_manual_code("  k7p4  m9x2 ").as_deref(),
            Some("K7P4M9X2")
        );
        // Crockford lookalikes: O -> 0, I/L -> 1
        assert_eq!(
            normalize_manual_code("oIl0-1234").as_deref(),
            Some("01101234")
        );
        assert_eq!(format_manual_code("K7P4M9X2"), "K7P4-M9X2");

        // Invalid: U is excluded, wrong length, punctuation
        for bad in ["", "K7P4-M9X", "K7P4-M9X22", "K7P4-U9X2", "K7P4!M9X"] {
            assert_eq!(normalize_manual_code(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn pairing_uri_round_trips_and_rejects_malformed_inputs() {
        let tok = "abcdefghijklmnopqrstuvwxyz0123456789_-ABCDE";
        let uri = format!(
            "soulbeet://pair?v=1&s=https%3A%2F%2Fmusic.example.com%2F&t={tok}"
        );
        let parsed = parse_pairing_uri(&uri).unwrap();
        assert_eq!(parsed.server_url, "https://music.example.com");
        assert_eq!(parsed.token, tok);

        for bad in [
            "https://music.example.com",
            "soulbeet://pair?v=2&s=https%3A%2F%2Fmusic.example.com&t=abcdefghijklmnopqrstuvwxyz0123456789",
            "soulbeet://pair?v=1&s=javascript%3Aalert(1)&t=abcdefghijklmnopqrstuvwxyz0123456789",
            "soulbeet://pair?v=1&s=https%3A%2F%2Fmusic.example.com&t=short",
            "soulbeet://pair?v=1&s=https%3A%2F%2Fmusic.example.com",
        ] {
            assert_eq!(parse_pairing_uri(bad), None, "{bad:?}");
        }
    }
}
