//! Pure-Rust Web Push (RFC 8291 `aes128gcm` encryption + RFC 8292 VAPID ES256)
//! with SSRF-hardened delivery and encrypted VAPID key management.

use std::net::IpAddr;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use aes_gcm::{
    aead::{Aead, KeyInit, OsRng},
    Aes128Gcm, Nonce,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use futures::stream::{self, StreamExt};
use hkdf::Hkdf;
use p256::{
    ecdh::diffie_hellman,
    ecdsa::{signature::Signer, Signature, SigningKey},
    elliptic_curve::sec1::ToEncodedPoint,
    pkcs8::{DecodePrivateKey, EncodePrivateKey, LineEnding},
    PublicKey, SecretKey,
};
use reqwest::redirect::Policy;
use sha2::Sha256;
use shared::notifications::{ShareNotificationPayload, UserNotificationDto};
use sqlx::SqlitePool;
use tracing::{debug, warn};
use url::{Host, Url};

use crate::capped_body::read_capped;
use crate::models::app_config::{keys, AppConfig};
use crate::models::push_subscription::{self, PushSubscriptionRow, MAX_CONSECUTIVE_FAILURES};
use crate::secret_key::SecretKey as AppSecretKey;
use crate::ssrf::{is_global, GlobalOnly};

const MAX_ENDPOINT_LEN: usize = 2048;
const MAX_TITLE_CHARS: usize = 120;
const MAX_BODY_CHARS: usize = 240;
const MAX_PLAINTEXT_BYTES: usize = 3500;
const MAX_USER_AGENT_CHARS: usize = 256;
const PUSH_RESPONSE_CAP_BYTES: usize = 4096;
const VAPID_EXPIRY_SECS: i64 = 12 * 3600;
const RECORD_SIZE: u32 = 4096;
const DEFAULT_VAPID_SUBJECT: &str = "https://soulbeet.app";
const MAX_CONCURRENT_PUSH_DISPATCHES: usize = 24;
const PER_USER_PUSH_CONCURRENCY: usize = 4;
const USER_PUSH_DISPATCH_TIMEOUT: Duration = Duration::from_secs(20);

static VAPID_INIT_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
static PUSH_DISPATCH_SEMAPHORE: LazyLock<tokio::sync::Semaphore> =
    LazyLock::new(|| tokio::sync::Semaphore::new(MAX_CONCURRENT_PUSH_DISPATCHES));

static PUSH_HTTP_CLIENT: LazyLock<Result<reqwest::Client, String>> = LazyLock::new(|| {
    reqwest::Client::builder()
        .https_only(true)
        .redirect(Policy::none())
        .no_proxy()
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(10))
        .dns_resolver(Arc::new(GlobalOnly))
        .build()
        .map_err(|e| format!("Failed to build Web Push HTTP client: {e}"))
});

#[derive(Clone)]
pub(crate) struct VapidKeypair {
    pub signing_key: SigningKey,
    pub public_key_b64: String,
}

/// Registration payload for a client Web Push / UnifiedPush subscription.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PushSubscriptionRegistration {
    pub platform: String,
    pub endpoint: String,
    pub p256dh: String,
    pub auth_key: String,
    #[serde(default)]
    pub user_agent: Option<String>,
    #[serde(default)]
    pub locale: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ValidatedSubscription {
    pub platform: String,
    pub endpoint: String,
    pub p256dh: String,
    pub auth: String,
    pub user_agent: Option<String>,
    pub locale: Option<String>,
}

/// Resolves the effective locale for a Web Push notification using the precedence:
/// `user_settings.locale -> push_subscriptions.locale -> Locale::En`.
pub fn resolve_push_locale(
    user_locale: Option<&str>,
    sub_locale: Option<&str>,
) -> soulbeet_i18n::Locale {
    for candidate in [user_locale, sub_locale].into_iter().flatten() {
        if let Some(locale) = soulbeet_i18n::Locale::from_bcp47(candidate) {
            if !locale.is_pseudo() {
                return locale;
            }
        }
    }
    soulbeet_i18n::Locale::En
}

fn normalize_subscription_locale(raw: Option<&str>) -> Option<String> {
    let tag = raw?.trim();
    if tag.is_empty() || tag.eq_ignore_ascii_case("auto") {
        return None;
    }
    soulbeet_i18n::Locale::from_bcp47(tag)
        .filter(|loc| !loc.is_pseudo())
        .map(|loc| loc.bcp47().to_string())
}

/// Decodes a base64url string (accepting optional trailing `=` padding).
fn decode_b64url(raw: &str) -> Result<Vec<u8>, String> {
    let trimmed = raw.trim().trim_end_matches('=');
    URL_SAFE_NO_PAD
        .decode(trimmed)
        .map_err(|e| format!("Invalid base64url value: {e}"))
}

/// Validates a client push subscription payload at `/subscribe` time.
pub(crate) fn validate_subscription(
    platform: &str,
    endpoint: &str,
    p256dh: &str,
    auth: &str,
    user_agent: Option<&str>,
    locale: Option<&str>,
) -> Result<ValidatedSubscription, String> {
    let platform = platform.trim();
    if platform != "web" && platform != "android_unifiedpush" {
        return Err("Unsupported push subscription platform.".to_string());
    }

    let endpoint = endpoint.trim();
    if endpoint.is_empty() || endpoint.len() > MAX_ENDPOINT_LEN {
        return Err("Push endpoint URL is empty or too long.".to_string());
    }
    let parsed = Url::parse(endpoint).map_err(|_| "Push endpoint must be a valid URL.".to_string())?;
    if parsed.scheme() != "https" {
        return Err("Push endpoint must use HTTPS.".to_string());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("Push endpoint must not contain credentials.".to_string());
    }
    if parsed.fragment().is_some() {
        return Err("Push endpoint must not contain a URL fragment.".to_string());
    }
    match parsed.host() {
        Some(Host::Ipv4(v4)) => {
            if !is_global(IpAddr::V4(v4)) {
                return Err("Push endpoint cannot target a private or local address.".to_string());
            }
        }
        Some(Host::Ipv6(v6)) => {
            if !is_global(IpAddr::V6(v6)) {
                return Err("Push endpoint cannot target a private or local address.".to_string());
            }
        }
        Some(Host::Domain(domain)) => {
            let lower = domain.trim_end_matches('.').to_ascii_lowercase();
            if lower.is_empty()
                || lower == "localhost"
                || lower.ends_with(".localhost")
                || lower.ends_with(".local")
            {
                return Err("Push endpoint cannot target a local hostname.".to_string());
            }
        }
        None => return Err("Push endpoint must include a hostname.".to_string()),
    }

    let p256dh_bytes = decode_b64url(p256dh).map_err(|_| "Invalid p256dh key encoding.".to_string())?;
    if p256dh_bytes.len() != 65 || p256dh_bytes[0] != 0x04 {
        return Err("p256dh must be a 65-byte uncompressed P-256 public key.".to_string());
    }
    PublicKey::from_sec1_bytes(&p256dh_bytes)
        .map_err(|_| "p256dh is not a valid P-256 public key.".to_string())?;

    let auth_bytes = decode_b64url(auth).map_err(|_| "Invalid auth secret encoding.".to_string())?;
    if auth_bytes.len() != 16 {
        return Err("Push auth secret must be exactly 16 bytes.".to_string());
    }

    let cleaned_ua = user_agent
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| truncate_chars(s, MAX_USER_AGENT_CHARS, false));

    let cleaned_locale = normalize_subscription_locale(locale);

    Ok(ValidatedSubscription {
        platform: platform.to_string(),
        endpoint: endpoint.to_string(),
        p256dh: URL_SAFE_NO_PAD.encode(&p256dh_bytes),
        auth: URL_SAFE_NO_PAD.encode(&auth_bytes),
        user_agent: cleaned_ua,
        locale: cleaned_locale,
    })
}

/// Truncates `s` to at most `max_chars` Unicode scalar values without splitting UTF-8 characters.
pub(crate) fn truncate_chars(s: &str, max_chars: usize, add_ellipsis: bool) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        return s.to_string();
    }
    if add_ellipsis && max_chars > 3 {
        let mut out: String = s.chars().take(max_chars - 3).collect();
        out.push_str("...");
        out
    } else {
        s.chars().take(max_chars).collect()
    }
}

fn secret_key_to_public_b64(secret: &SecretKey) -> String {
    let point = secret.public_key().to_encoded_point(false);
    URL_SAFE_NO_PAD.encode(point.as_bytes())
}

fn generate_vapid_keypair() -> Result<(SecretKey, String, String), String> {
    let secret = SecretKey::random(&mut OsRng);
    let pem = secret
        .to_pkcs8_pem(LineEnding::LF)
        .map_err(|e| format!("Failed to encode VAPID private key: {e}"))?
        .to_string();
    let pub_b64 = secret_key_to_public_b64(&secret);
    Ok((secret, pem, pub_b64))
}

/// Ensures a persistent VAPID P-256 keypair exists in `app_config`, encrypting the
/// private key under `secret_key`. Serializes lazy creation via mutex + SQLite transaction.
pub(crate) async fn ensure_vapid_keypair_in(
    db: &SqlitePool,
    secret_key: &AppSecretKey,
) -> Result<VapidKeypair, String> {
    if let Some(cipher) = AppConfig::get_in(db, keys::WEB_PUSH_VAPID_PRIVATE_KEY).await? {
        if let Ok(pem) = crate::crypto::decrypt(secret_key, &cipher) {
            if let Ok(sk) = SecretKey::from_pkcs8_pem(&pem) {
                let pub_b64 = secret_key_to_public_b64(&sk);
                return Ok(VapidKeypair {
                    signing_key: SigningKey::from(&sk),
                    public_key_b64: pub_b64,
                });
            }
        }
    }

    let _guard = VAPID_INIT_LOCK.lock().await;

    // Re-check inside lock and transaction to eliminate TOCTOU races.
    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| e.to_string())?;
    let existing: Option<String> = sqlx::query_scalar("SELECT value FROM app_config WHERE key = ?")
        .bind(keys::WEB_PUSH_VAPID_PRIVATE_KEY)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;

    if let Some(cipher) = existing {
        match crate::crypto::decrypt(secret_key, &cipher)
            .and_then(|pem| SecretKey::from_pkcs8_pem(&pem).map_err(|e| e.to_string()))
        {
            Ok(sk) => {
                let pub_b64 = secret_key_to_public_b64(&sk);
                sqlx::query(
                    "INSERT INTO app_config (key, value) VALUES (?, ?)
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                )
                .bind(keys::WEB_PUSH_VAPID_PUBLIC_KEY)
                .bind(&pub_b64)
                .execute(&mut *tx)
                .await
                .map_err(|e| e.to_string())?;
                tx.commit().await.map_err(|e| e.to_string())?;
                return Ok(VapidKeypair {
                    signing_key: SigningKey::from(&sk),
                    public_key_b64: pub_b64,
                });
            }
            Err(err) => {
                // Unrecoverable SECRET_KEY reset: regenerate keypair and clear stale subscriptions.
                warn!(
                    "Could not decrypt stored VAPID private key ({err}); regenerating VAPID keypair and clearing stale push subscriptions"
                );
                let (new_sk, pem, pub_b64) = generate_vapid_keypair()?;
                let encrypted = crate::crypto::encrypt(secret_key, &pem)?;
                sqlx::query(
                    "INSERT INTO app_config (key, value) VALUES (?, ?)
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                )
                .bind(keys::WEB_PUSH_VAPID_PRIVATE_KEY)
                .bind(&encrypted)
                .execute(&mut *tx)
                .await
                .map_err(|e| e.to_string())?;
                sqlx::query(
                    "INSERT INTO app_config (key, value) VALUES (?, ?)
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                )
                .bind(keys::WEB_PUSH_VAPID_PUBLIC_KEY)
                .bind(&pub_b64)
                .execute(&mut *tx)
                .await
                .map_err(|e| e.to_string())?;
                sqlx::query("DELETE FROM push_subscriptions")
                    .execute(&mut *tx)
                    .await
                    .map_err(|e| e.to_string())?;
                tx.commit().await.map_err(|e| e.to_string())?;
                return Ok(VapidKeypair {
                    signing_key: SigningKey::from(&new_sk),
                    public_key_b64: pub_b64,
                });
            }
        }
    }

    let (_new_sk, pem, pub_b64) = generate_vapid_keypair()?;
    let encrypted = crate::crypto::encrypt(secret_key, &pem)?;
    sqlx::query("INSERT OR IGNORE INTO app_config (key, value) VALUES (?, ?)")
        .bind(keys::WEB_PUSH_VAPID_PRIVATE_KEY)
        .bind(&encrypted)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
    sqlx::query("INSERT OR IGNORE INTO app_config (key, value) VALUES (?, ?)")
        .bind(keys::WEB_PUSH_VAPID_PUBLIC_KEY)
        .bind(&pub_b64)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;

    let winning_cipher: String = sqlx::query_scalar("SELECT value FROM app_config WHERE key = ?")
        .bind(keys::WEB_PUSH_VAPID_PRIVATE_KEY)
        .fetch_one(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
    tx.commit().await.map_err(|e| e.to_string())?;

    let winning_pem = crate::crypto::decrypt(secret_key, &winning_cipher)?;
    let winning_sk = SecretKey::from_pkcs8_pem(&winning_pem)
        .map_err(|e| format!("Failed to parse winning VAPID key: {e}"))?;
    let winning_pub = secret_key_to_public_b64(&winning_sk);

    Ok(VapidKeypair {
        signing_key: SigningKey::from(&winning_sk),
        public_key_b64: winning_pub,
    })
}

/// Resolves the VAPID `sub` claim: `VAPID_SUBJECT` env override if valid, else
/// `CONFIG.public_url()` when `https://` and non-`.local`, else `https://soulbeet.app`.
pub(crate) fn resolve_vapid_subject(
    env_override: Option<&str>,
    public_url: Option<&str>,
) -> String {
    if let Some(sub) = env_override.map(str::trim).filter(|s| !s.is_empty()) {
        if sub.starts_with("https://") || sub.starts_with("mailto:") {
            return sub.to_string();
        }
    }
    if let Some(raw) = public_url.map(str::trim).filter(|s| !s.is_empty()) {
        if let Ok(parsed) = Url::parse(raw) {
            if parsed.scheme() == "https" {
                if let Some(Host::Domain(domain)) = parsed.host() {
                    let lower = domain.trim_end_matches('.').to_ascii_lowercase();
                    if !lower.is_empty()
                        && lower != "localhost"
                        && !lower.ends_with(".localhost")
                        && !lower.ends_with(".local")
                    {
                        return parsed.origin().ascii_serialization();
                    }
                }
            }
        }
    }
    DEFAULT_VAPID_SUBJECT.to_string()
}

fn current_vapid_subject() -> String {
    let env_sub = std::env::var("VAPID_SUBJECT").ok();
    let pub_url = crate::config::CONFIG
        .public_url()
        .and_then(|res| res.as_ref().ok())
        .map(ToString::to_string);
    resolve_vapid_subject(env_sub.as_deref(), pub_url.as_deref())
}

/// Builds an RFC 8292 ES256 VAPID JWT and `Authorization` header value for `endpoint`.
pub(crate) fn build_vapid_auth_header(
    keypair: &VapidKeypair,
    endpoint: &str,
    subject: &str,
    now_unix: i64,
) -> Result<String, String> {
    let parsed = Url::parse(endpoint).map_err(|e| format!("Invalid push endpoint URL: {e}"))?;
    let aud = parsed.origin().ascii_serialization();
    if aud == "null" {
        return Err("Push endpoint URL has no valid origin.".to_string());
    }

    let header_json = serde_json::json!({
        "typ": "JWT",
        "alg": "ES256",
    });
    let claims_json = serde_json::json!({
        "aud": aud,
        "exp": now_unix + VAPID_EXPIRY_SECS,
        "sub": subject,
    });

    let header_b64 = URL_SAFE_NO_PAD.encode(header_json.to_string().as_bytes());
    let claims_b64 = URL_SAFE_NO_PAD.encode(claims_json.to_string().as_bytes());
    let signing_input = format!("{header_b64}.{claims_b64}");

    let signature: Signature = keypair.signing_key.sign(signing_input.as_bytes());
    let sig_b64 = URL_SAFE_NO_PAD.encode(signature.to_bytes());
    let jwt = format!("{signing_input}.{sig_b64}");

    Ok(format!("vapid t={jwt}, k={}", keypair.public_key_b64))
}

/// Deterministic RFC 8291 (`aes128gcm`) payload encryption for a single record.
/// Exposed internally so tests can verify RFC 8291 Appendix A test vectors directly.
pub(crate) fn encrypt_aes128gcm_with_params(
    ua_public_bytes: &[u8],
    auth_secret: &[u8],
    as_secret: &SecretKey,
    salt: &[u8; 16],
    plaintext: &[u8],
) -> Result<Vec<u8>, String> {
    if ua_public_bytes.len() != 65 || ua_public_bytes[0] != 0x04 {
        return Err("Invalid ua_public key length or prefix".to_string());
    }
    if auth_secret.len() != 16 {
        return Err("Invalid auth secret length".to_string());
    }

    let ua_pub = PublicKey::from_sec1_bytes(ua_public_bytes)
        .map_err(|e| format!("Invalid ua_public P-256 point: {e}"))?;
    let as_pub_point = as_secret.public_key().to_encoded_point(false);
    let as_pub_bytes = as_pub_point.as_bytes();
    if as_pub_bytes.len() != 65 {
        return Err("Unexpected ephemeral public key size".to_string());
    }

    // Step 1: ECDH shared secret (32 bytes)
    let shared_secret = diffie_hellman(as_secret.to_nonzero_scalar(), ua_pub.as_affine());

    // Step 2: Combine with auth secret (RFC 8291 Section 3.3)
    let hk_auth = Hkdf::<Sha256>::new(Some(auth_secret), shared_secret.raw_secret_bytes());
    let mut key_info = Vec::with_capacity(14 + 65 + 65);
    key_info.extend_from_slice(b"WebPush: info\x00");
    key_info.extend_from_slice(ua_public_bytes);
    key_info.extend_from_slice(as_pub_bytes);
    let mut ikm = [0u8; 32];
    hk_auth
        .expand(&key_info, &mut ikm)
        .map_err(|e| format!("HKDF-Expand IKM failed: {e}"))?;

    // Step 3: Derive CEK and Nonce (RFC 8188 / RFC 8291 Section 3.4)
    let hk_prk = Hkdf::<Sha256>::new(Some(salt), &ikm);
    let mut cek = [0u8; 16];
    hk_prk
        .expand(b"Content-Encoding: aes128gcm\x00", &mut cek)
        .map_err(|e| format!("HKDF-Expand CEK failed: {e}"))?;
    let mut nonce_bytes = [0u8; 12];
    hk_prk
        .expand(b"Content-Encoding: nonce\x00", &mut nonce_bytes)
        .map_err(|e| format!("HKDF-Expand nonce failed: {e}"))?;

    // Step 4: Append final-record delimiter 0x02 and encrypt with AES-128-GCM
    let mut padded = Vec::with_capacity(plaintext.len() + 1);
    padded.extend_from_slice(plaintext);
    padded.push(0x02);

    if padded.len() + 16 > RECORD_SIZE as usize {
        return Err("Encrypted push payload exceeds single-record ceiling".to_string());
    }

    let cipher = Aes128Gcm::new_from_slice(&cek)
        .map_err(|e| format!("AES-128-GCM key init failed: {e}"))?;
    let nonce = Nonce::from_slice(&nonce_bytes);
    let ciphertext = cipher
        .encrypt(nonce, padded.as_slice())
        .map_err(|e| format!("AES-128-GCM encryption failed: {e}"))?;

    // Step 5: Assemble RFC 8188 header (salt || rs || idlen || keyid) + ciphertext
    let mut out = Vec::with_capacity(16 + 4 + 1 + 65 + ciphertext.len());
    out.extend_from_slice(salt);
    out.extend_from_slice(&RECORD_SIZE.to_be_bytes());
    out.push(as_pub_bytes.len() as u8);
    out.extend_from_slice(as_pub_bytes);
    out.extend_from_slice(&ciphertext);
    Ok(out)
}

/// Encrypts `plaintext` for `p256dh_b64` + `auth_b64` using a fresh ephemeral P-256 key and random salt.
pub(crate) fn encrypt_aes128gcm(
    p256dh_b64: &str,
    auth_b64: &str,
    plaintext: &[u8],
) -> Result<Vec<u8>, String> {
    let ua_pub_bytes = decode_b64url(p256dh_b64)?;
    let auth_bytes = decode_b64url(auth_b64)?;
    let as_secret = SecretKey::random(&mut OsRng);
    let mut salt = [0u8; 16];
    rand::RngCore::fill_bytes(&mut rand::rng(), &mut salt);
    encrypt_aes128gcm_with_params(&ua_pub_bytes, &auth_bytes, &as_secret, &salt, plaintext)
}

/// Renders a localized `(title, body)` for a [`ShareNotificationPayload`] in `locale`.
pub(crate) fn format_share_notification(
    payload: &ShareNotificationPayload,
    locale: soulbeet_i18n::Locale,
) -> (String, String) {
    let t = soulbeet_i18n::Translator(locale);
    let sender = {
        let s = payload.sender_username.trim();
        if s.is_empty() {
            t.notifications_someone()
        } else {
            s
        }
    };
    let lead_title = {
        let s = payload.lead_title.trim();
        if s.is_empty() {
            t.notifications_untitled_track()
        } else {
            s
        }
    };
    let lead_artist = {
        let s = payload.lead_artist.trim();
        if s.is_empty() {
            t.notifications_unknown_artist()
        } else {
            s
        }
    };
    let lead_album = {
        let s = payload.lead_album.trim();
        if s.is_empty() {
            t.notifications_album_fallback()
        } else {
            s
        }
    };
    let n = payload.track_count as u64;

    if payload.is_album {
        let title = t.notifications_share_album_title(sender);
        let body = if payload.already_owned_count > 0 {
            t.notifications_share_album_body_new_tracks(n, lead_album, lead_artist)
        } else if n > 1 {
            t.notifications_share_album_body_tracks(n, lead_album, lead_artist)
        } else {
            t.notifications_share_album_body_plain(lead_album, lead_artist)
        };
        (title, body)
    } else if n <= 1 {
        (
            t.notifications_share_track_title(sender),
            t.notifications_share_track_body(lead_title, lead_artist),
        )
    } else {
        (
            t.notifications_share_tracks_title(n, sender),
            t.notifications_share_multi_body(n - 1, lead_title),
        )
    }
}

/// Builds the compact JSON payload sent via Web Push in `locale`, respecting the 3500-byte ceiling.
pub(crate) fn build_push_payload_bytes_for_locale(
    recipient_user_id: &str,
    notification: &UserNotificationDto,
    locale: soulbeet_i18n::Locale,
) -> Result<Vec<u8>, String> {
    let share_payload = notification.share_payload();
    let (raw_title, raw_body) = match &share_payload {
        Some(payload) => format_share_notification(payload, locale),
        None => (notification.title.clone(), notification.body.clone()),
    };
    let title = truncate_chars(&raw_title, MAX_TITLE_CHARS, true);
    let body = truncate_chars(&raw_body, MAX_BODY_CHARS, true);
    let batch_id = share_payload.map(|p| p.batch_id);
    let url = match &batch_id {
        Some(bid) => format!("/shared/{bid}?notif={}", notification.id),
        None => "/".to_string(),
    };
    let json = serde_json::json!({
        "recipient_user_id": recipient_user_id,
        "notification_id": notification.id,
        "kind": notification.kind.as_str(),
        "title": title,
        "body": body,
        "url": url,
        "batch_id": batch_id,
    });
    let bytes = serde_json::to_vec(&json).map_err(|e| format!("Failed to encode push JSON: {e}"))?;
    if bytes.len() > MAX_PLAINTEXT_BYTES {
        return Err(format!(
            "Push payload size ({} bytes) exceeds limit ({MAX_PLAINTEXT_BYTES})",
            bytes.len()
        ));
    }
    Ok(bytes)
}

/// Builds the compact JSON payload sent via Web Push in English, respecting the 3500-byte ceiling.
#[allow(dead_code)]
pub(crate) fn build_push_payload_bytes(
    recipient_user_id: &str,
    notification: &UserNotificationDto,
) -> Result<Vec<u8>, String> {
    build_push_payload_bytes_for_locale(recipient_user_id, notification, soulbeet_i18n::Locale::En)
}

/// Applies push delivery status accounting rules to `push_subscriptions`:
/// - `200..=299`: mark success, reset `failure_count`
/// - `404` / `410`: delete subscription immediately
/// - `429` / `413`: keep subscription without incrementing `failure_count`
/// - `400` / `401` / `403` / `5xx` / other errors: increment `failure_count`, prune at 5
pub(crate) async fn handle_push_outcome_in(
    db: &SqlitePool,
    sub: &PushSubscriptionRow,
    status: Option<u16>,
    now: i64,
) -> Result<(), String> {
    match status {
        Some(code) if (200..=299).contains(&code) => {
            push_subscription::mark_success_in(db, &sub.id, now).await?;
        }
        Some(code @ (404 | 410)) => {
            debug!("Web Push endpoint expired ({code}); deleting subscription {}", sub.id);
            push_subscription::delete_by_id_in(db, &sub.id).await?;
        }
        Some(429 | 413) => {
            warn!(
                "Web Push endpoint returned {} for subscription {}; keeping without incrementing failures",
                status.unwrap_or_default(),
                sub.id
            );
        }
        other => {
            let pruned =
                push_subscription::record_failure_in(db, &sub.id, MAX_CONSECUTIVE_FAILURES).await?;
            warn!(
                "Web Push delivery failed (status={other:?}) for subscription {} (pruned={pruned})",
                sub.id
            );
        }
    }
    Ok(())
}

/// Sends a single encrypted Web Push message using `client` and updates subscription failure state.
pub(crate) async fn send_single_push_with_client(
    db: &SqlitePool,
    client: &reqwest::Client,
    keypair: &VapidKeypair,
    subject: &str,
    sub: &PushSubscriptionRow,
    plaintext: &[u8],
    now: i64,
) {
    // Defense-in-depth SSRF check for IP literals (custom DNS resolvers are skipped for raw IPs).
    match Url::parse(&sub.endpoint) {
        Ok(parsed) => {
            if parsed.scheme() != "https" {
                warn!(
                    "Refusing Web Push delivery to non-HTTPS endpoint for subscription {}",
                    sub.id
                );
                let _ = push_subscription::record_failure_in(db, &sub.id, MAX_CONSECUTIVE_FAILURES)
                    .await;
                return;
            }
            let blocked_ip = match parsed.host() {
                Some(Host::Ipv4(v4)) => !is_global(IpAddr::V4(v4)),
                Some(Host::Ipv6(v6)) => !is_global(IpAddr::V6(v6)),
                Some(Host::Domain(_)) => false,
                None => true,
            };
            if blocked_ip {
                warn!(
                    "Refusing Web Push delivery to non-global IP endpoint for subscription {}",
                    sub.id
                );
                let _ = push_subscription::record_failure_in(db, &sub.id, MAX_CONSECUTIVE_FAILURES)
                    .await;
                return;
            }
        }
        Err(e) => {
            warn!(
                "Could not parse Web Push endpoint URL for subscription {}: {e}",
                sub.id
            );
            let _ =
                push_subscription::record_failure_in(db, &sub.id, MAX_CONSECUTIVE_FAILURES).await;
            return;
        }
    }

    let body = match encrypt_aes128gcm(&sub.p256dh, &sub.auth, plaintext) {
        Ok(b) => b,
        Err(e) => {
            warn!("Could not encrypt Web Push payload for subscription {}: {e}", sub.id);
            let _ = push_subscription::record_failure_in(db, &sub.id, MAX_CONSECUTIVE_FAILURES).await;
            return;
        }
    };
    let auth_header = match build_vapid_auth_header(keypair, &sub.endpoint, subject, now) {
        Ok(h) => h,
        Err(e) => {
            warn!("Could not sign VAPID header for subscription {}: {e}", sub.id);
            let _ = push_subscription::record_failure_in(db, &sub.id, MAX_CONSECUTIVE_FAILURES).await;
            return;
        }
    };

    let result = client
        .post(&sub.endpoint)
        .header("Authorization", auth_header)
        .header("Content-Encoding", "aes128gcm")
        .header("Content-Type", "application/octet-stream")
        .header("TTL", "86400")
        .header("Urgency", "normal")
        .body(body)
        .send()
        .await;

    let status = match result {
        Ok(resp) => {
            let code = resp.status().as_u16();
            // Drain up to 4 KiB to allow keep-alive reuse without risking OOM.
            let _ = read_capped(resp, PUSH_RESPONSE_CAP_BYTES).await;
            Some(code)
        }
        Err(e) => {
            warn!("Web Push HTTP transport error for subscription {}: {}", sub.id, e.without_url());
            None
        }
    };

    if let Err(e) = handle_push_outcome_in(db, sub, status, now).await {
        warn!("Failed to record Web Push outcome for subscription {}: {e}", sub.id);
    }
}

/// Dispatches Web Push notifications to all active subscriptions of `recipient_user_id`
/// against the global database.
pub(crate) async fn dispatch_notification_push(
    recipient_user_id: String,
    notification: UserNotificationDto,
) {
    dispatch_notification_push_in(crate::db::DB.clone(), recipient_user_id, notification).await;
}

/// Dispatches Web Push notifications to all active subscriptions of `recipient_user_id`
/// against `db`. Intended to be invoked inside a spawned background task.
pub(crate) async fn dispatch_notification_push_in(
    db: SqlitePool,
    recipient_user_id: String,
    notification: UserNotificationDto,
) {
    let subs = match push_subscription::list_for_user_in(&db, &recipient_user_id).await {
        Ok(s) if !s.is_empty() => s,
        Ok(_) => return,
        Err(e) => {
            warn!("Could not list push subscriptions for user {recipient_user_id}: {e}");
            return;
        }
    };

    let client = match PUSH_HTTP_CLIENT.as_ref() {
        Ok(c) => c,
        Err(e) => {
            warn!("{e}");
            return;
        }
    };

    let keypair = match ensure_vapid_keypair_in(&db, crate::secret_key::current()).await {
        Ok(k) => k,
        Err(e) => {
            warn!("Could not load VAPID keypair for Web Push dispatch: {e}");
            return;
        }
    };

    let user_locale: Option<String> = sqlx::query_scalar::<_, Option<String>>(
        "SELECT locale FROM user_settings WHERE user_id = ?",
    )
    .bind(&recipient_user_id)
    .fetch_optional(&db)
    .await
    .ok()
    .flatten()
    .flatten();

    let subject = current_vapid_subject();
    let now = chrono::Utc::now().timestamp();

    let dispatch_fut = stream::iter(subs).for_each_concurrent(PER_USER_PUSH_CONCURRENCY, |sub| {
        let db = &db;
        let keypair = &keypair;
        let subject = &subject;
        let recipient_user_id = &recipient_user_id;
        let notification = &notification;
        let user_locale = user_locale.as_deref();
        async move {
            let locale = resolve_push_locale(user_locale, sub.locale.as_deref());
            let plaintext =
                match build_push_payload_bytes_for_locale(recipient_user_id, notification, locale) {
                    Ok(p) => p,
                    Err(e) => {
                        warn!("Could not build Web Push payload for subscription {}: {e}", sub.id);
                        return;
                    }
                };
            let Ok(_permit) = PUSH_DISPATCH_SEMAPHORE.acquire().await else {
                return;
            };
            send_single_push_with_client(db, client, keypair, subject, &sub, &plaintext, now).await;
        }
    });

    if tokio::time::timeout(USER_PUSH_DISPATCH_TIMEOUT, dispatch_fut)
        .await
        .is_err()
    {
        warn!(
            "Web Push dispatch for user {recipient_user_id} timed out after {}s",
            USER_PUSH_DISPATCH_TIMEOUT.as_secs()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::test_db;
    use p256::ecdsa::{signature::Verifier, VerifyingKey};

    /// Helper implementing the User Agent (recipient) decryption side of RFC 8291
    /// to verify end-to-end compatibility alongside the RFC Appendix A test vector.
    fn decrypt_aes128gcm(
        ua_secret: &SecretKey,
        auth_secret: &[u8],
        body: &[u8],
    ) -> Result<Vec<u8>, String> {
        if body.len() < 86 + 16 {
            return Err("Body too short".into());
        }
        let salt = &body[0..16];
        let rs = u32::from_be_bytes(body[16..20].try_into().unwrap());
        assert_eq!(rs, RECORD_SIZE);
        let idlen = body[20] as usize;
        assert_eq!(idlen, 65);
        let as_pub_bytes = &body[21..86];
        let ciphertext = &body[86..];

        let ua_pub_point = ua_secret.public_key().to_encoded_point(false);
        let ua_pub_bytes = ua_pub_point.as_bytes();
        let as_pub = PublicKey::from_sec1_bytes(as_pub_bytes).map_err(|e| e.to_string())?;

        let shared_secret = diffie_hellman(ua_secret.to_nonzero_scalar(), as_pub.as_affine());
        let hk_auth = Hkdf::<Sha256>::new(Some(auth_secret), shared_secret.raw_secret_bytes());
        let mut key_info = Vec::with_capacity(14 + 65 + 65);
        key_info.extend_from_slice(b"WebPush: info\x00");
        key_info.extend_from_slice(ua_pub_bytes);
        key_info.extend_from_slice(as_pub_bytes);
        let mut ikm = [0u8; 32];
        hk_auth.expand(&key_info, &mut ikm).unwrap();

        let hk_prk = Hkdf::<Sha256>::new(Some(salt), &ikm);
        let mut cek = [0u8; 16];
        hk_prk.expand(b"Content-Encoding: aes128gcm\x00", &mut cek).unwrap();
        let mut nonce_bytes = [0u8; 12];
        hk_prk.expand(b"Content-Encoding: nonce\x00", &mut nonce_bytes).unwrap();

        let cipher = Aes128Gcm::new_from_slice(&cek).unwrap();
        let padded = cipher
            .decrypt(Nonce::from_slice(&nonce_bytes), ciphertext)
            .map_err(|e| e.to_string())?;
        let trimmed = padded
            .iter()
            .rposition(|&b| b != 0x00)
            .ok_or("Missing delimiter")?;
        assert_eq!(padded[trimmed], 0x02);
        Ok(padded[..trimmed].to_vec())
    }

    #[test]
    fn rfc8291_appendix_a_test_vector_matches_byte_for_byte() {
        // Official RFC 8291 Appendix A test vector:
        // https://datatracker.ietf.org/doc/html/rfc8291#appendix-A
        let ua_private_bytes = URL_SAFE_NO_PAD
            .decode("q1dXpw3UpT5VOmu_cf_v6ih07Aems3njxI-JWgLcM94")
            .unwrap();
        let ua_public_bytes = URL_SAFE_NO_PAD
            .decode("BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4")
            .unwrap();
        let as_private_bytes = URL_SAFE_NO_PAD
            .decode("yfWPiYE-n46HLnH0KqZOF1fJJU3MYrct3AELtAQ-oRw")
            .unwrap();
        let auth_secret = URL_SAFE_NO_PAD.decode("BTBZMqHH6r4Tts7J_aSIgg").unwrap();
        let salt_vec = URL_SAFE_NO_PAD.decode("DGv6ra1nlYgDCS1FRnbzlw").unwrap();
        let salt: [u8; 16] = salt_vec.try_into().unwrap();
        let plaintext = b"When I grow up, I want to be a watermelon";

        let expected_body = URL_SAFE_NO_PAD
            .decode(
                "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPTpK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN",
            )
            .unwrap();

        let ua_secret = SecretKey::from_slice(&ua_private_bytes).unwrap();
        assert_eq!(
            ua_secret.public_key().to_encoded_point(false).as_bytes(),
            ua_public_bytes.as_slice()
        );
        let as_secret = SecretKey::from_slice(&as_private_bytes).unwrap();

        let encrypted = encrypt_aes128gcm_with_params(
            &ua_public_bytes,
            &auth_secret,
            &as_secret,
            &salt,
            plaintext,
        )
        .unwrap();

        assert_eq!(encrypted, expected_body);

        // Also verify full round-trip decryption.
        let decrypted = decrypt_aes128gcm(&ua_secret, &auth_secret, &encrypted).unwrap();
        assert_eq!(decrypted, plaintext);
    }

    #[test]
    fn random_aes128gcm_round_trips_json_payload() {
        let ua_secret = SecretKey::random(&mut OsRng);
        let ua_pub_b64 = secret_key_to_public_b64(&ua_secret);
        let auth = [7u8; 16];
        let auth_b64 = URL_SAFE_NO_PAD.encode(auth);
        let msg = r#"{"title":"alice shared a track","body":"Teardrop · Massive Attack"}"#.as_bytes();

        let encrypted = encrypt_aes128gcm(&ua_pub_b64, &auth_b64, msg).unwrap();
        let decrypted = decrypt_aes128gcm(&ua_secret, &auth, &encrypted).unwrap();
        assert_eq!(decrypted, msg);
    }

    #[test]
    fn vapid_jwt_signs_and_verifies_with_es256() {
        let (sk, _pem, pub_b64) = generate_vapid_keypair().unwrap();
        let kp = VapidKeypair {
            signing_key: SigningKey::from(&sk),
            public_key_b64: pub_b64.clone(),
        };
        let header = build_vapid_auth_header(
            &kp,
            "https://fcm.googleapis.com/fcm/send/abc123",
            "https://music.example.com",
            1_700_000_000,
        )
        .unwrap();

        let rest = header.strip_prefix("vapid t=").unwrap();
        let (jwt, k_val) = rest.split_once(", k=").unwrap();
        assert_eq!(k_val, pub_b64);

        let parts: Vec<&str> = jwt.split('.').collect();
        assert_eq!(parts.len(), 3);
        let claims: serde_json::Value =
            serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[1]).unwrap()).unwrap();
        assert_eq!(claims["aud"], "https://fcm.googleapis.com");
        assert_eq!(claims["sub"], "https://music.example.com");
        assert_eq!(claims["exp"], 1_700_000_000 + VAPID_EXPIRY_SECS);

        let sig_bytes = URL_SAFE_NO_PAD.decode(parts[2]).unwrap();
        assert_eq!(sig_bytes.len(), 64);
        let sig = Signature::from_slice(&sig_bytes).unwrap();
        let vk = VerifyingKey::from(&kp.signing_key);
        let signing_input = format!("{}.{}", parts[0], parts[1]);
        vk.verify(signing_input.as_bytes(), &sig).unwrap();
    }

    #[test]
    fn vapid_subject_prefers_env_then_public_https_then_default() {
        assert_eq!(
            resolve_vapid_subject(Some("mailto:ops@example.com"), Some("https://a.example")),
            "mailto:ops@example.com"
        );
        assert_eq!(
            resolve_vapid_subject(None, Some("https://music.example.com/subpath")),
            "https://music.example.com"
        );
        // Rejects http://, .local, localhost, and raw IPs -> falls back cleanly.
        for non_public in [
            "http://music.example.com",
            "https://soulbeet.local",
            "https://localhost:8443",
            "https://192.168.1.50",
        ] {
            assert_eq!(
                resolve_vapid_subject(None, Some(non_public)),
                DEFAULT_VAPID_SUBJECT,
                "expected fallback for {non_public}"
            );
        }
    }

    #[test]
    fn validate_subscription_rejects_ssrf_and_malformed_keys() {
        let ua_secret = SecretKey::random(&mut OsRng);
        let valid_p256 = secret_key_to_public_b64(&ua_secret);
        let valid_auth = URL_SAFE_NO_PAD.encode([1u8; 16]);

        let validated = validate_subscription(
            "web",
            "https://fcm.googleapis.com/fcm/send/token-1",
            &valid_p256,
            &valid_auth,
            Some("Firefox/130"),
            Some("fr-CA"),
        )
        .unwrap();
        assert_eq!(validated.locale.as_deref(), Some("fr"));

        for bad_endpoint in [
            "http://fcm.googleapis.com/fcm/send/1",
            "https://127.0.0.1/push",
            "https://10.0.0.5/push",
            "https://100.64.0.1/push",
            "https://[::1]/push",
            "https://[::ffff:127.0.0.1]/push",
            "https://localhost/push",
            "https://mybox.local/push",
            "https://user:pass@fcm.googleapis.com/push",
            "https://fcm.googleapis.com/push#frag",
            "",
        ] {
            assert!(
                validate_subscription("web", bad_endpoint, &valid_p256, &valid_auth, None, None)
                    .is_err(),
                "expected rejection for {bad_endpoint}"
            );
        }

        // Bad platform, bad p256dh, bad auth.
        assert!(validate_subscription(
            "ios_raw",
            "https://fcm.googleapis.com/fcm/send/1",
            &valid_p256,
            &valid_auth,
            None,
            None,
        )
        .is_err());
        assert!(validate_subscription(
            "web",
            "https://fcm.googleapis.com/fcm/send/1",
            &URL_SAFE_NO_PAD.encode([4u8; 65]),
            &valid_auth,
            None,
            None,
        )
        .is_err());
        assert!(validate_subscription(
            "web",
            "https://fcm.googleapis.com/fcm/send/1",
            &valid_p256,
            &URL_SAFE_NO_PAD.encode([1u8; 12]),
            None,
            None,
        )
        .is_err());
    }

    #[tokio::test]
    async fn status_code_handling_prunes_410_and_preserves_429_and_413() {
        let db = test_db::migrated().await;
        sqlx::query("INSERT INTO users (id, username, password_hash) VALUES ('u1', 'u1', 'x')")
            .execute(&db)
            .await
            .unwrap();
        let ua_secret = SecretKey::random(&mut OsRng);
        let pub_b64 = secret_key_to_public_b64(&ua_secret);
        let auth_b64 = URL_SAFE_NO_PAD.encode([9u8; 16]);

        push_subscription::upsert_in(
            &db,
            "u1",
            "web",
            "https://push.example/1",
            &pub_b64,
            &auth_b64,
            None,
            None,
            100,
        )
        .await
        .unwrap();
        let sub = push_subscription::list_for_user_in(&db, "u1").await.unwrap().remove(0);

        // 429 and 413 must NOT increment failure_count.
        handle_push_outcome_in(&db, &sub, Some(429), 200).await.unwrap();
        handle_push_outcome_in(&db, &sub, Some(413), 201).await.unwrap();
        let after = push_subscription::list_for_user_in(&db, "u1").await.unwrap();
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].failure_count, 0);

        // 410 deletes immediately.
        handle_push_outcome_in(&db, &sub, Some(410), 202).await.unwrap();
        assert!(push_subscription::list_for_user_in(&db, "u1").await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn vapid_keypair_persists_encrypted_and_survives_secret_key_rotation() {
        let db = test_db::migrated().await;
        let key1 = AppSecretKey::new("1".repeat(32));
        let key2 = AppSecretKey::new("2".repeat(32));

        let kp1 = ensure_vapid_keypair_in(&db, &key1).await.unwrap();
        let kp1_again = ensure_vapid_keypair_in(&db, &key1).await.unwrap();
        assert_eq!(kp1.public_key_b64, kp1_again.public_key_b64);

        // Stored private key is encrypted (not plaintext PEM).
        let stored_cipher = AppConfig::get_in(&db, keys::WEB_PUSH_VAPID_PRIVATE_KEY)
            .await
            .unwrap()
            .unwrap();
        assert!(!stored_cipher.contains("BEGIN PRIVATE KEY"));

        // Rotate SECRET_KEY from key1 -> key2 via services::passwords_under_current_key_in.
        let rotated = crate::services::passwords_under_current_key_in(&db, &key2, &[key1])
            .await
            .unwrap();
        assert_eq!(rotated, 1);

        // Loading under key2 returns the exact same VAPID public key.
        let kp2 = ensure_vapid_keypair_in(&db, &key2).await.unwrap();
        assert_eq!(kp2.public_key_b64, kp1.public_key_b64);

        // Unrecoverable key reset (key3 without key2) regenerates VAPID keypair and clears subs.
        sqlx::query("INSERT INTO users (id, username, password_hash) VALUES ('u1', 'u1', 'x')")
            .execute(&db)
            .await
            .unwrap();
        push_subscription::upsert_in(
            &db,
            "u1",
            "web",
            "https://push.example/stale",
            &kp2.public_key_b64,
            &URL_SAFE_NO_PAD.encode([3u8; 16]),
            None,
            None,
            100,
        )
        .await
        .unwrap();
        let key3 = AppSecretKey::new("3".repeat(32));
        let kp3 = ensure_vapid_keypair_in(&db, &key3).await.unwrap();
        assert_ne!(kp3.public_key_b64, kp2.public_key_b64);
        assert!(push_subscription::list_for_user_in(&db, "u1").await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn send_single_push_blocks_non_global_ip_literals_before_network_io() {
        let db = test_db::migrated().await;
        sqlx::query("INSERT INTO users (id, username, password_hash) VALUES ('u1', 'u1', 'x')")
            .execute(&db)
            .await
            .unwrap();
        let ua_secret = SecretKey::random(&mut OsRng);
        let pub_b64 = secret_key_to_public_b64(&ua_secret);
        let auth_b64 = URL_SAFE_NO_PAD.encode([5u8; 16]);
        let (sk, _pem, vapid_pub) = generate_vapid_keypair().unwrap();
        let kp = VapidKeypair {
            signing_key: SigningKey::from(&sk),
            public_key_b64: vapid_pub,
        };
        let client = PUSH_HTTP_CLIENT.as_ref().unwrap();

        for blocked_endpoint in [
            "https://127.0.0.1/push",
            "https://[::ffff:0:127.0.0.1]/push",
            "https://[2001:20::1]/push",
        ] {
            push_subscription::upsert_in(
                &db,
                "u1",
                "web",
                blocked_endpoint,
                &pub_b64,
                &auth_b64,
                None,
                None,
                100,
            )
            .await
            .unwrap();
        }

        let subs = push_subscription::list_for_user_in(&db, "u1").await.unwrap();
        assert_eq!(subs.len(), 3);
        for sub in &subs {
            send_single_push_with_client(
                &db,
                client,
                &kp,
                DEFAULT_VAPID_SUBJECT,
                sub,
                b"{}",
                200,
            )
            .await;
        }
        let after = push_subscription::list_for_user_in(&db, "u1").await.unwrap();
        assert_eq!(after.len(), 3);
        assert!(after.iter().all(|s| s.failure_count == 1));
    }

    #[test]
    fn resolve_push_locale_precedence_and_dto_default() {
        use soulbeet_i18n::Locale;

        // user_settings.locale takes priority over subscription.locale.
        assert_eq!(resolve_push_locale(Some("fr"), Some("de")), Locale::Fr);
        assert_eq!(resolve_push_locale(Some("es-MX"), Some("de")), Locale::Es);
        // Falls back to subscription.locale when user_settings.locale is None or invalid/pseudo.
        assert_eq!(resolve_push_locale(None, Some("de-AT")), Locale::De);
        assert_eq!(resolve_push_locale(Some("xx"), Some("fr")), Locale::Fr);
        assert_eq!(
            resolve_push_locale(Some("en-x-pseudo"), Some("es")),
            Locale::Es
        );
        // Falls back to Locale::En when neither is valid.
        assert_eq!(resolve_push_locale(None, None), Locale::En);
        assert_eq!(resolve_push_locale(Some("xx"), Some("pseudo")), Locale::En);

        // Legacy JSON registration DTO without `locale` deserializes cleanly.
        let legacy: PushSubscriptionRegistration = serde_json::from_str(
            r#"{"platform":"web","endpoint":"https://push.example/1","p256dh":"k","auth_key":"a"}"#,
        )
        .unwrap();
        assert_eq!(legacy.locale, None);
        assert_eq!(legacy.user_agent, None);
    }

    #[test]
    fn localized_push_payloads_render_across_fr_de_es_ru() {
        use shared::notifications::NotificationKind;
        use soulbeet_i18n::Locale;

        let album_payload = ShareNotificationPayload {
            batch_id: "b-1".into(),
            sender_user_id: "u-alice".into(),
            sender_username: "alice".into(),
            is_album: true,
            track_count: 5,
            already_owned_count: 1,
            lead_title: "Teardrop".into(),
            lead_artist: "Massive Attack".into(),
            lead_album: "Mezzanine".into(),
            lead_song_id: Some("s-1".into()),
            cover_art_id: Some("s-1".into()),
        };
        let album_dto = UserNotificationDto {
            id: "n-1".into(),
            kind: NotificationKind::ShareReceived,
            title: "alice shared an album".into(),
            body: "Mezzanine · Massive Attack (5 new tracks)".into(),
            payload: serde_json::to_value(&album_payload).unwrap(),
            created_at: "2026-12-12T12:00:00Z".into(),
            read_at: None,
        };

        let cases = [
            (
                Locale::Fr,
                "alice a partagé un album",
                "Mezzanine · Massive Attack (5 nouveaux titres)",
            ),
            (
                Locale::De,
                "alice hat ein Album geteilt",
                "Mezzanine · Massive Attack (5 neue Titel)",
            ),
            (
                Locale::Es,
                "alice compartió un álbum",
                "Mezzanine · Massive Attack (5 canciones nuevas)",
            ),
            (
                Locale::Ru,
                "alice поделился альбомом",
                "Mezzanine · Massive Attack (5 новых треков)",
            ),
        ];
        for (locale, expected_title, expected_body) in cases {
            let bytes = build_push_payload_bytes_for_locale("u-bob", &album_dto, locale).unwrap();
            let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(v["title"], expected_title, "locale={locale:?}");
            assert_eq!(v["body"], expected_body, "locale={locale:?}");
            assert_eq!(v["url"], "/shared/b-1?notif=n-1");
        }

        // Verify Russian 4-form CLDR pluralization for multi-track shares (2 -> трека, 5 -> треков).
        let multi_2 = UserNotificationDto {
            payload: serde_json::to_value(ShareNotificationPayload {
                is_album: false,
                track_count: 2,
                already_owned_count: 0,
                ..album_payload.clone()
            })
            .unwrap(),
            ..album_dto.clone()
        };
        let ru_2: serde_json::Value = serde_json::from_slice(
            &build_push_payload_bytes_for_locale("u-bob", &multi_2, Locale::Ru).unwrap(),
        )
        .unwrap();
        assert_eq!(ru_2["title"], "alice поделился: 2 трека");
        assert_eq!(ru_2["body"], "Teardrop и ещё 1");

        let single_track = UserNotificationDto {
            payload: serde_json::to_value(ShareNotificationPayload {
                is_album: false,
                track_count: 1,
                already_owned_count: 0,
                ..album_payload
            })
            .unwrap(),
            ..album_dto
        };
        let fr_1: serde_json::Value = serde_json::from_slice(
            &build_push_payload_bytes_for_locale("u-bob", &single_track, Locale::Fr).unwrap(),
        )
        .unwrap();
        assert_eq!(fr_1["title"], "alice a partagé un titre");
        assert_eq!(fr_1["body"], "Teardrop · Massive Attack");
    }
}
