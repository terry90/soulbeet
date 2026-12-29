//! Shared WASM-safe DTOs and URI/code helpers for QR device pairing and
//! native OIDC sign-in handoff.

use percent_encoding::percent_decode_str;
use serde::{Deserialize, Serialize};
use url::{Host, Url};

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

/// Why no pairing code was made, sent as the `details` of the refusal so a
/// client can say it in its own words.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum PairingRefusal {
    /// Too many codes: the next one is possible after this many seconds.
    Wait { seconds: u32 },
    /// Another account is signed in than the one the client named.
    OtherAccount,
    /// The account still has the password it was given.
    ChoosePassword,
}

/// Response returned by `GET /api/auth/pairing/status?id=<pairing_id>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairingStatusResponse {
    pub state: PairingState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub redeemed_device_name: Option<String>,
    /// How much longer a pending code works by the server's clock, which a
    /// client counts by after its own was set or slept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_in_secs: Option<u64>,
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
    if normalized.len() == MANUAL_CODE_LEN && normalized.is_ascii() {
        format!("{}-{}", &normalized[..4], &normalized[4..])
    } else {
        normalized.to_string()
    }
}

/// Whether `address` leads to the computer it is opened on, wherever that is.
pub fn is_loopback_address(address: &str) -> bool {
    let parsed = Url::parse(address.trim()).ok();
    match parsed.as_ref().and_then(Url::host) {
        Some(Host::Ipv4(ip)) => ip.is_loopback() || ip.is_unspecified(),
        Some(Host::Ipv6(ip)) => ip.is_loopback() || ip.is_unspecified(),
        // The parser has made it lower case.
        Some(Host::Domain(name)) => name == "localhost" || name.ends_with(".localhost"),
        None => false,
    }
}

/// Whether others can read what is sent to `address`: plain `http://` to a host
/// that is neither this computer, on a private network nor on Tailscale.
pub fn is_public_http_address(address: &str) -> bool {
    let Ok(parsed) = Url::parse(address.trim()) else {
        return true;
    };
    if parsed.scheme() == "https" || is_loopback_address(address) {
        return false;
    }
    let Some(host) = parsed.host() else {
        return true;
    };
    match host {
        Host::Ipv4(ip) => {
            let [a, b, _, _] = ip.octets();
            let is_private = ip.is_private()
                || ip.is_link_local()
                // Tailscale / CGNAT 100.64.0.0/10
                || (a == 100 && (64..=127).contains(&b));
            !is_private
        }
        Host::Ipv6(ip) => {
            let seg0 = ip.segments()[0];
            let is_unique_local = (seg0 & 0xfe00) == 0xfc00;
            let is_link_local = (seg0 & 0xffc0) == 0xfe80;
            !(is_unique_local || is_link_local)
        }
        Host::Domain(domain) => {
            let lower = domain.to_ascii_lowercase();
            let is_local_name = !lower.contains('.')
                || lower.ends_with(".local")
                || lower.ends_with(".lan")
                || lower.ends_with(".home")
                || lower.ends_with(".home.arpa")
                || lower.ends_with(".internal")
                || lower.ends_with(".ts.net");
            !is_local_name
        }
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
    fn manual_code_display_leaves_non_ascii_input_intact() {
        for code in ["ABCé123", "ABé1234"] {
            assert_eq!(format_manual_code(code), code);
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

    #[test]
    fn a_status_without_the_time_left_still_reads() {
        let old: PairingStatusResponse = serde_json::from_str(r#"{"state":"pending"}"#).unwrap();
        assert_eq!(old.expires_in_secs, None);

        let pending = PairingStatusResponse {
            state: PairingState::Pending,
            redeemed_device_name: None,
            expires_in_secs: Some(41),
        };
        assert_eq!(
            serde_json::to_value(&pending).unwrap(),
            serde_json::json!({"state": "pending", "expires_in_secs": 41})
        );
    }

    #[test]
    fn a_refused_code_keeps_its_wire_form() {
        for (refusal, wire) in [
            (
                PairingRefusal::Wait { seconds: 42 },
                serde_json::json!({"reason": "wait", "seconds": 42}),
            ),
            (
                PairingRefusal::OtherAccount,
                serde_json::json!({"reason": "other_account"}),
            ),
            (
                PairingRefusal::ChoosePassword,
                serde_json::json!({"reason": "choose_password"}),
            ),
        ] {
            assert_eq!(serde_json::to_value(refusal).unwrap(), wire);
            assert_eq!(
                serde_json::from_value::<PairingRefusal>(wire).unwrap(),
                refusal
            );
        }
    }

    /// The apps check the same list.
    #[test]
    fn only_a_public_address_without_https_is_open_to_others() {
        let list = include_str!("../tests/server_addresses.json");
        let addresses: std::collections::BTreeMap<String, Vec<String>> =
            serde_json::from_str(list).unwrap();
        for (group, addresses) in &addresses {
            for address in addresses {
                assert_eq!(
                    (is_public_http_address(address), is_loopback_address(address)),
                    (group == "open", group == "this_computer"),
                    "{address}"
                );
            }
        }
        assert!(is_public_http_address("not an address"));
        assert!(!is_loopback_address("not an address"));
    }
}
