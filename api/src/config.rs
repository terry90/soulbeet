//! Centralized configuration management.
//!
//! All environment variables are loaded and validated at startup through this module.
//! This prevents scattered `env::var()` calls and ensures early failure on missing config.

#[cfg(feature = "server")]
use std::path::{Path, PathBuf};

#[cfg(feature = "server")]
use crate::auth::RegistrationMode;
#[cfg(feature = "server")]
use crate::base_url::{BaseUrl, BaseUrlError};
#[cfg(feature = "server")]
use soulbeet::{
    local_catalog::{manifest::VerifyingKey, schema::SCHEMA_VERSION},
    ImportMode,
};

/// Default maximum number of `/api/auth/register` attempts admitted per 5-minute window.
#[cfg(feature = "server")]
pub const DEFAULT_REGISTRATION_RATE_LIMIT: usize = 10;

/// Reads `SLSKD_SEARCH_INACTIVITY_SECS`. Unset or empty uses
/// `soulbeet::slskd::DEFAULT_SEARCH_INACTIVITY_SECS` (15 s). Values outside `5..=45`
/// warn and clamp to the bounds; non-integer values warn and fall back to the default.
#[cfg(feature = "server")]
pub(crate) fn parse_slskd_search_inactivity_secs(value: Option<&str>) -> u32 {
    use soulbeet::slskd::{
        DEFAULT_SEARCH_INACTIVITY_SECS, MAX_SEARCH_INACTIVITY_SECS, MIN_SEARCH_INACTIVITY_SECS,
    };
    let Some(raw) = value.map(str::trim).filter(|v| !v.is_empty()) else {
        return DEFAULT_SEARCH_INACTIVITY_SECS;
    };
    let range = MIN_SEARCH_INACTIVITY_SECS..=MAX_SEARCH_INACTIVITY_SECS;
    match raw.parse::<u32>() {
        Ok(secs) if range.contains(&secs) => secs,
        Ok(secs) => {
            let clamped = secs.clamp(MIN_SEARCH_INACTIVITY_SECS, MAX_SEARCH_INACTIVITY_SECS);
            tracing::warn!(
                "SLSKD_SEARCH_INACTIVITY_SECS value '{raw}' is outside {MIN_SEARCH_INACTIVITY_SECS} to {MAX_SEARCH_INACTIVITY_SECS}, using {clamped}"
            );
            clamped
        }
        Err(err) if matches!(err.kind(), std::num::IntErrorKind::PosOverflow) => {
            tracing::warn!(
                "SLSKD_SEARCH_INACTIVITY_SECS value '{raw}' is outside {MIN_SEARCH_INACTIVITY_SECS} to {MAX_SEARCH_INACTIVITY_SECS}, using {MAX_SEARCH_INACTIVITY_SECS}"
            );
            MAX_SEARCH_INACTIVITY_SECS
        }
        Err(_) => {
            tracing::warn!(
                "Invalid SLSKD_SEARCH_INACTIVITY_SECS value '{raw}' (expected whole seconds, {MIN_SEARCH_INACTIVITY_SECS} to {MAX_SEARCH_INACTIVITY_SECS}), using default: {DEFAULT_SEARCH_INACTIVITY_SECS}"
            );
            DEFAULT_SEARCH_INACTIVITY_SECS
        }
    }
}

/// Reads `REGISTRATION_RATE_LIMIT`. Unset uses `DEFAULT_REGISTRATION_RATE_LIMIT`;
/// zero or non-numeric values warn and fall back to the default so rate limiting
/// cannot be silently disabled.
#[cfg(feature = "server")]
pub(crate) fn parse_registration_rate_limit(value: Option<&str>) -> usize {
    let Some(raw) = value.map(str::trim).filter(|v| !v.is_empty()) else {
        return DEFAULT_REGISTRATION_RATE_LIMIT;
    };
    match raw.parse::<usize>() {
        Ok(limit) if limit >= 1 => limit,
        _ => {
            tracing::warn!(
                "Invalid REGISTRATION_RATE_LIMIT value '{}' (expected positive integer >= 1), using default: {}",
                raw,
                DEFAULT_REGISTRATION_RATE_LIMIT
            );
            DEFAULT_REGISTRATION_RATE_LIMIT
        }
    }
}

/// Reads `REGISTRATION`. Unset follows whether Navidrome is configured; an
/// unknown value falls to the closed mode.
#[cfg(feature = "server")]
pub(crate) fn parse_registration(
    value: Option<&str>,
    navidrome_configured: bool,
) -> RegistrationMode {
    match value.map(str::to_lowercase).as_deref() {
        None if navidrome_configured => RegistrationMode::Navidrome,
        None => RegistrationMode::Admin,
        Some("navidrome") => RegistrationMode::Navidrome,
        Some("admin") => RegistrationMode::Admin,
        Some("open") => RegistrationMode::Open,
        Some(other) => {
            tracing::warn!(
                "Invalid REGISTRATION value '{}' (expected navidrome, admin or open), using admin",
                other
            );
            RegistrationMode::Admin
        }
    }
}

/// Reads `MCP`: `on` or `off` in any case. Unset is on; an unknown value is
/// off, as an unknown `REGISTRATION` closes registration. None when on,
/// else why it is off, as the value is set.
#[cfg(feature = "server")]
pub(crate) fn parse_mcp_switch(value: Option<&str>) -> Option<String> {
    match value.map(str::to_lowercase).as_deref() {
        None | Some("on") => None,
        Some("off") => Some("MCP=off is set".to_string()),
        Some(_) => {
            let value = value.unwrap_or_default();
            tracing::warn!(
                "Invalid MCP value '{}' (expected on or off), using off",
                value
            );
            Some(format!(
                "MCP is set to '{value}', which is neither on nor off"
            ))
        }
    }
}

/// Why `PUBLIC_URL` stops every sign-in, when it is set and cannot be used.
#[cfg(feature = "server")]
pub(crate) fn public_url_problem(
    public_url: Option<&Result<BaseUrl, BaseUrlError>>,
) -> Option<String> {
    match public_url {
        Some(Err(e)) => Some(format!(
            "PUBLIC_URL is not usable: {e}. It must look like https://host or \
             https://host:port. Nobody can sign in until it is fixed or removed."
        )),
        None | Some(Ok(_)) => None,
    }
}

/// Parse a boolean: "true", "1", "yes" and "false", "0", "no", any case.
#[cfg(feature = "server")]
fn parse_bool(value: &str) -> Option<bool> {
    match value.to_lowercase().as_str() {
        "true" | "1" | "yes" => Some(true),
        "false" | "0" | "no" => Some(false),
        _ => None,
    }
}

/// Parses a setting that names a file or a folder. Unset, empty and whitespace-only are unset.
#[cfg(feature = "server")]
pub(crate) fn parse_optional_path(value: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    let raw = value?;
    if raw.is_empty() {
        return None;
    }
    match raw.to_str() {
        Some(s) => {
            let trimmed = s.trim();
            (!trimmed.is_empty()).then(|| PathBuf::from(trimmed))
        }
        None => Some(PathBuf::from(raw)),
    }
}

/// How `BEETS_ALBUM_MODE` chooses between album and singleton imports for UI downloads.
#[cfg(feature = "server")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BeetsAlbumMode {
    /// Album downloads import as albums; single-track downloads import as singletons (default).
    Auto,
    /// Every UI download imports in album mode (`BEETS_ALBUM_MODE=true`).
    Always,
    /// Every UI download imports as singletons (`BEETS_ALBUM_MODE=false`).
    Never,
}

#[cfg(feature = "server")]
impl BeetsAlbumMode {
    /// The beets import mode for a download of `kind`.
    pub fn import_mode_for(self, kind: crate::ledger::JobKind) -> ImportMode {
        match self {
            Self::Auto => match kind {
                crate::ledger::JobKind::Album => ImportMode::Album,
                crate::ledger::JobKind::Track => ImportMode::Singleton,
            },
            Self::Always => ImportMode::Album,
            Self::Never => ImportMode::Singleton,
        }
    }
}

/// Reads `BEETS_ALBUM_MODE`: `auto` (or unset/empty), `true`/`1`/`yes`, or `false`/`0`/`no`.
/// An unrecognized value logs a warning and falls back to [`BeetsAlbumMode::Auto`].
#[cfg(feature = "server")]
pub(crate) fn parse_beets_album_mode(value: Option<&str>) -> BeetsAlbumMode {
    let Some(raw) = value.map(str::trim).filter(|v| !v.is_empty()) else {
        return BeetsAlbumMode::Auto;
    };
    match raw.to_lowercase().as_str() {
        "auto" => BeetsAlbumMode::Auto,
        "true" | "1" | "yes" => BeetsAlbumMode::Always,
        "false" | "0" | "no" => BeetsAlbumMode::Never,
        _ => {
            tracing::warn!(
                "Invalid BEETS_ALBUM_MODE value '{}' (expected auto, true or false), using default: auto",
                raw
            );
            BeetsAlbumMode::Auto
        }
    }
}

/// `value`, the setting `key`, as a boolean (see [`parse_bool`]): the
/// default when unset, and when invalid, with a warning.
#[cfg(feature = "server")]
fn parse_bool_setting(key: &str, value: Option<&str>, default: bool) -> bool {
    let Some(value) = value else {
        return default;
    };
    parse_bool(value).unwrap_or_else(|| {
        tracing::warn!(
            "Invalid boolean value '{}' for {}, using default: {}",
            value,
            key,
            default
        );
        default
    })
}

/// Sign-in through an OpenID Connect provider, set by the `OIDC_*` variables.
#[cfg(feature = "server")]
#[derive(Clone)]
pub struct OidcConfig {
    /// Issuer URL; its discovery document is at `/.well-known/openid-configuration`
    pub issuer_url: String,
    pub client_id: String,
    /// Unset for a public client, which relies on PKCE alone
    pub client_secret: Option<String>,
    /// The address in `OIDC_REDIRECT_URL`, when set: every sign-in comes
    /// back to its callback there. Unset, a sign-in comes back to the
    /// address it started at (`PUBLIC_URL` when set).
    pub redirect_pin: Option<BaseUrl>,
    /// Space separated, always with `openid`
    pub scopes: String,
    /// ID token claim used as the Soulbeet username
    pub username_claim: String,
    /// Shown on the login button
    pub provider_name: String,
    /// Create an account on first sign-in for a username that has none;
    /// unset, only with `REGISTRATION=open`
    pub auto_register: bool,
    /// On a first sign-in, link the one plain user account whose name matches
    /// the username claim and has no identity yet; an admin account is never
    /// linked by name. On unless the admin turns it off: right when the admin
    /// decides the names at the provider, wrong when anyone else can take a
    /// name there, who then gets that user account.
    pub link_by_username: bool,
}

#[cfg(feature = "server")]
impl std::fmt::Debug for OidcConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OidcConfig")
            .field("issuer_url", &self.issuer_url)
            .field("client_id", &self.client_id)
            .field("client_secret", &self.client_secret.as_ref().map(|_| "***"))
            .field("redirect_pin", &self.redirect_pin)
            .field("scopes", &self.scopes)
            .field("username_claim", &self.username_claim)
            .field("provider_name", &self.provider_name)
            .field("auto_register", &self.auto_register)
            .field("link_by_username", &self.link_by_username)
            .finish()
    }
}

#[cfg(feature = "server")]
impl OidcConfig {
    /// Read the `OIDC_*` variables through `get`. `Ok(None)` when
    /// `OIDC_ISSUER_URL` is unset, an error naming what is missing or wrong
    /// otherwise. `registration` gives the default of `OIDC_AUTO_REGISTER`.
    fn from_lookup(
        get: impl Fn(&str) -> Option<String>,
        registration: RegistrationMode,
    ) -> Result<Option<Self>, String> {
        let get = |key: &str| {
            get(key)
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };

        let Some(issuer_url) = get("OIDC_ISSUER_URL") else {
            return Ok(None);
        };
        let client_id = get("OIDC_CLIENT_ID").ok_or("OIDC_CLIENT_ID is not set")?;

        let parse_http_url = |key: &str, value: &str| {
            let parsed =
                url::Url::parse(value).map_err(|e| format!("{key} is not a valid URL: {e}"))?;
            if !matches!(parsed.scheme(), "http" | "https") {
                return Err(format!("{key} must be an http(s) URL"));
            }
            Ok(parsed)
        };
        parse_http_url("OIDC_ISSUER_URL", &issuer_url)?;
        let redirect_pin = get("OIDC_REDIRECT_URL")
            .map(|url| {
                // The provider must send the browser back to the callback
                // route, or the login cookie (scoped to that path) never
                // reaches it.
                let mut callback = parse_http_url("OIDC_REDIRECT_URL", &url)?;
                if callback.path() != crate::auth::OIDC_CALLBACK_PATH
                    || callback.query().is_some()
                    || callback.fragment().is_some()
                {
                    return Err(format!(
                        "OIDC_REDIRECT_URL must end with {} (e.g. https://soulbeet.example.com{})",
                        crate::auth::OIDC_CALLBACK_PATH,
                        crate::auth::OIDC_CALLBACK_PATH
                    ));
                }
                callback.set_path("/");
                BaseUrl::parse(callback.as_str())
                    .map_err(|e| format!("OIDC_REDIRECT_URL is not usable: {e}"))
            })
            .transpose()?;

        let mut scopes: Vec<String> = get("OIDC_SCOPES")
            .unwrap_or_else(|| "openid profile email".to_string())
            .split_whitespace()
            .map(str::to_string)
            .collect();
        if !scopes.iter().any(|s| s == "openid") {
            scopes.insert(0, "openid".to_string());
        }

        // Unset or invalid, single sign-on opens no more than REGISTRATION
        // does: in navidrome mode only Navidrome users get accounts, in admin
        // mode only the ones an admin creates.
        let auto_register = parse_bool_setting(
            "OIDC_AUTO_REGISTER",
            get("OIDC_AUTO_REGISTER").as_deref(),
            registration == RegistrationMode::Open,
        );
        let link_by_username = parse_bool_setting(
            "OIDC_LINK_BY_USERNAME",
            get("OIDC_LINK_BY_USERNAME").as_deref(),
            true,
        );

        Ok(Some(Self {
            issuer_url,
            client_id,
            client_secret: get("OIDC_CLIENT_SECRET"),
            redirect_pin,
            scopes: scopes.join(" "),
            username_claim: get("OIDC_USERNAME_CLAIM")
                .unwrap_or_else(|| "preferred_username".to_string()),
            provider_name: get("OIDC_PROVIDER_NAME").unwrap_or_else(|| "SSO".to_string()),
            auto_register,
            link_by_username,
        }))
    }
}

/// One parsed IPv4 or IPv6 CIDR block (for example `127.0.0.1/32`, `172.16.0.0/12`, `::1/128`).
#[cfg(feature = "server")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IpCidr {
    network: std::net::IpAddr,
    prefix_len: u8,
}

#[cfg(feature = "server")]
const WILDCARD_CIDR_ERROR: &str = "TRUST_PROXY_AUTH_CIDRS cannot contain wildcard /0 networks (0.0.0.0/0 or ::/0); specify your reverse proxy IP or private subnet";

#[cfg(feature = "server")]
impl IpCidr {
    /// Parses `<ip>/<prefix>` (IPv4 `/1..=32` or IPv6 `/1..=128`), normalizing host bits to 0
    /// and rejecting wildcard `/0` networks.
    pub fn parse(raw: &str) -> Result<Self, String> {
        let trimmed = raw.trim();
        let (addr_str, prefix_str) = trimmed.split_once('/').ok_or_else(|| {
            format!("invalid CIDR '{trimmed}': expected '<ip>/<prefix>' (for example 127.0.0.1/32)")
        })?;
        let addr: std::net::IpAddr = addr_str
            .trim()
            .parse()
            .map_err(|_| format!("invalid IP address in CIDR '{trimmed}'"))?;
        let prefix_len: u8 = prefix_str
            .trim()
            .parse()
            .map_err(|_| format!("invalid prefix length in CIDR '{trimmed}'"))?;
        if prefix_len == 0 {
            return Err(WILDCARD_CIDR_ERROR.to_string());
        }
        match addr {
            std::net::IpAddr::V4(v4) => {
                if prefix_len > 32 {
                    return Err(format!(
                        "invalid IPv4 prefix length /{prefix_len} in CIDR '{trimmed}' (must be 1..=32)"
                    ));
                }
                let mask = !0u32 << (32 - prefix_len);
                let masked = std::net::Ipv4Addr::from(u32::from(v4) & mask);
                Ok(Self {
                    network: std::net::IpAddr::V4(masked),
                    prefix_len,
                })
            }
            std::net::IpAddr::V6(v6) => {
                if prefix_len > 128 {
                    return Err(format!(
                        "invalid IPv6 prefix length /{prefix_len} in CIDR '{trimmed}' (must be 1..=128)"
                    ));
                }
                let mask = !0u128 << (128 - prefix_len);
                let masked = std::net::Ipv6Addr::from(u128::from(v6) & mask);
                Ok(Self {
                    network: std::net::IpAddr::V6(masked),
                    prefix_len,
                })
            }
        }
    }

    /// Returns `true` when `ip` falls inside this CIDR block.
    /// IPv4-mapped IPv6 peer addresses (`::ffff:a.b.c.d`) from dual-stack sockets also match
    /// IPv4 CIDRs.
    pub fn contains(&self, ip: std::net::IpAddr) -> bool {
        match (self.network, ip) {
            (std::net::IpAddr::V4(net), std::net::IpAddr::V4(addr)) => {
                let mask = !0u32 << (32 - self.prefix_len);
                (u32::from(addr) & mask) == u32::from(net)
            }
            (std::net::IpAddr::V4(net), std::net::IpAddr::V6(v6)) => {
                let Some(v4) = v6.to_ipv4_mapped() else {
                    return false;
                };
                let mask = !0u32 << (32 - self.prefix_len);
                (u32::from(v4) & mask) == u32::from(net)
            }
            (std::net::IpAddr::V6(net), std::net::IpAddr::V6(addr)) => {
                let mask = !0u128 << (128 - self.prefix_len);
                (u128::from(addr) & mask) == u128::from(net)
            }
            (std::net::IpAddr::V6(_), std::net::IpAddr::V4(_)) => false,
        }
    }
}

/// Validates an HTTP header name for proxy-user authentication (`TRUST_PROXY_AUTH_HEADER` or
/// `NAVIDROME_PROXY_USER_HEADER`), rejecting malformed names and reserved/security-sensitive
/// protocol headers.
#[cfg(feature = "server")]
pub(crate) fn validate_proxy_header_name(env_key: &str, raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(format!("{env_key} cannot be empty"));
    }
    let parsed = axum::http::HeaderName::from_bytes(trimmed.as_bytes())
        .map_err(|_| format!("{env_key} value '{trimmed}' is not a valid HTTP header name"))?;
    const FORBIDDEN: &[&str] = &[
        "host",
        "cookie",
        "set-cookie",
        "authorization",
        "proxy-authorization",
        "x-nd-authorization",
        "content-length",
        "content-type",
        "transfer-encoding",
        "connection",
        "forwarded",
        "x-forwarded-for",
        "x-forwarded-host",
        "x-forwarded-proto",
    ];
    if FORBIDDEN.contains(&parsed.as_str()) {
        return Err(format!(
            "{env_key} cannot use reserved HTTP header '{trimmed}'"
        ));
    }
    Ok(trimmed.to_string())
}

/// Parses a comma-separated list of IPv4/IPv6 CIDRs (`TRUST_PROXY_AUTH_CIDRS`).
#[cfg(feature = "server")]
pub(crate) fn parse_cidr_list(raw: &str) -> Result<Vec<IpCidr>, String> {
    let mut out = Vec::new();
    for entry in raw.split(',') {
        let trimmed = entry.trim();
        if trimmed.is_empty() {
            return Err(
                "TRUST_PROXY_AUTH_CIDRS contains an empty entry (check for leading/trailing or repeated commas)".to_string(),
            );
        }
        out.push(IpCidr::parse(trimmed)?);
    }
    if out.is_empty() {
        return Err("TRUST_PROXY_AUTH_CIDRS must contain at least one CIDR".to_string());
    }
    Ok(out)
}

/// Parses `NAVIDROME_PROXY_USER_HEADER` (disabled by default; fails closed on invalid names).
#[cfg(feature = "server")]
pub(crate) fn parse_navidrome_proxy_user_header(
    value: Option<&str>,
) -> Result<Option<String>, String> {
    let Some(raw) = value.map(str::trim).filter(|v| !v.is_empty()) else {
        return Ok(None);
    };
    validate_proxy_header_name("NAVIDROME_PROXY_USER_HEADER", raw).map(Some)
}

/// Inbound trusted reverse-proxy header authentication (`TRUST_PROXY_AUTH_HEADER` +
/// `TRUST_PROXY_AUTH_CIDRS`). Disabled by default and strictly fail-closed: the header is
/// NEVER honored unless an explicit, valid CIDR allowlist is also configured.
#[cfg(feature = "server")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxyAuthConfig {
    /// Inbound HTTP header name carrying the authenticated username (for example `Remote-User`).
    pub header: String,
    /// Non-empty CIDR allowlist of peer socket IPs permitted to supply `header`.
    pub trusted_cidrs: Vec<IpCidr>,
}

#[cfg(feature = "server")]
impl ProxyAuthConfig {
    /// Reads `TRUST_PROXY_AUTH_HEADER` and `TRUST_PROXY_AUTH_CIDRS` through `get`.
    /// Returns `Ok(None)` when neither is set, `Ok(Some(_))` only when both are explicitly set
    /// and valid, and `Err(_)` (fail-closed) if only one is set or either is invalid.
    pub(crate) fn from_lookup(
        get: impl Fn(&str) -> Option<String>,
    ) -> Result<Option<Self>, String> {
        let get = |key: &str| {
            get(key)
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        let raw_header = get("TRUST_PROXY_AUTH_HEADER");
        let raw_cidrs = get("TRUST_PROXY_AUTH_CIDRS");
        match (raw_header, raw_cidrs) {
            (None, None) => Ok(None),
            (Some(_), None) => Err(
                "TRUST_PROXY_AUTH_HEADER is set without TRUST_PROXY_AUTH_CIDRS; inbound proxy header authentication stays disabled until an explicit CIDR allowlist is configured".to_string(),
            ),
            (None, Some(cidrs)) => {
                // Validate the CIDR syntax anyway so typos surface immediately.
                let _ = parse_cidr_list(&cidrs)?;
                Err(
                    "TRUST_PROXY_AUTH_CIDRS is set without TRUST_PROXY_AUTH_HEADER; inbound proxy header authentication stays disabled".to_string(),
                )
            }
            (Some(header), Some(cidrs)) => {
                let header = validate_proxy_header_name("TRUST_PROXY_AUTH_HEADER", &header)?;
                let trusted_cidrs = parse_cidr_list(&cidrs)?;
                Ok(Some(Self {
                    header,
                    trusted_cidrs,
                }))
            }
        }
    }

    /// Returns `true` when `peer_ip` matches at least one CIDR in `trusted_cidrs`.
    pub fn is_trusted_peer(&self, peer_ip: std::net::IpAddr) -> bool {
        self.trusted_cidrs.iter().any(|cidr| cidr.contains(peer_ip))
    }
}

/// Each layout of the catalog has a release of its own, so that an older Soulbeet keeps finding the
/// last catalog it can read.
#[cfg(feature = "server")]
fn published_catalog() -> String {
    let release = format!("catalog-{SCHEMA_VERSION}");
    format!("https://github.com/terry90/soulbeet/releases/download/{release}/manifest.json")
}

/// Where the optional music catalog is kept and where it comes from.
#[cfg(feature = "server")]
#[derive(Debug, Clone)]
pub(crate) struct CatalogConfig {
    pub dir: PathBuf,
    /// Why it cannot be downloaded when `CATALOG_MANIFEST_URL` or `CATALOG_PUBLIC_KEY` is wrong.
    pub source: Result<CatalogSource, String>,
}

#[cfg(feature = "server")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CatalogSource {
    pub manifest_url: url::Url,
    /// Trusted besides the keys Soulbeet comes with.
    pub public_key: Option<VerifyingKey>,
}

#[cfg(feature = "server")]
impl CatalogConfig {
    fn from_lookup(get: impl Fn(&str) -> Option<String>, database_url: &str) -> Self {
        let get = |key: &str| {
            get(key)
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        let data_dir = || {
            crate::services::data_dir_for_database_url(database_url)
                .unwrap_or_else(|| PathBuf::from("."))
        };
        let source = || {
            let manifest_url = get("CATALOG_MANIFEST_URL").unwrap_or_else(published_catalog);
            let manifest_url = url::Url::parse(&manifest_url)
                .ok()
                .filter(|url| matches!(url.scheme(), "http" | "https"))
                .ok_or("CATALOG_MANIFEST_URL is not a web address")?;
            let public_key = get("CATALOG_PUBLIC_KEY")
                .map(|key| {
                    (base64::Engine::decode(&base64::engine::general_purpose::STANDARD, key).ok())
                        .and_then(|raw| VerifyingKey::from_bytes(&raw.try_into().ok()?).ok())
                        .ok_or("CATALOG_PUBLIC_KEY is not an Ed25519 public key in base64")
                })
                .transpose()?;
            Ok(CatalogSource {
                manifest_url,
                public_key,
            })
        };
        Self {
            dir: get("CATALOG_DIR").map_or_else(|| data_dir().join("catalog"), PathBuf::from),
            source: source(),
        }
    }
}

/// Application configuration loaded from environment variables.
#[cfg(feature = "server")]
#[derive(Debug, Clone)]
pub struct AppConfig {
    /// SQLite database URL (default: "sqlite:soulbeet.db")
    database_url: String,
    /// Directory where downloads are saved (default: "/downloads")
    download_path: PathBuf,
    /// Path to beets configuration file (default: "beets_config.yaml")
    beets_config: PathBuf,
    /// Optional overlay YAML file merged on top of `beets_config` (`BEETS_CONFIG_OVERLAY`).
    beets_config_overlay: Option<PathBuf>,
    /// How UI downloads choose album vs singleton beets import mode (`BEETS_ALBUM_MODE`)
    beets_album_mode: BeetsAlbumMode,
    /// The `beet` executable, resolved on PATH once
    beet_bin: PathBuf,
    /// The Python that runs `beet` (BEETS_PYTHON, else beet's shebang)
    beets_python: Option<PathBuf>,
    /// `PUBLIC_URL`, parsed once; `None` when unset or empty
    public_url: Option<Result<BaseUrl, BaseUrlError>>,
    /// Whether to trust `Forwarded` / `X-Forwarded-Proto` / `X-Forwarded-Host` when `PUBLIC_URL`
    /// is unset (`TRUST_PROXY_HEADERS`, default `true`).
    trust_proxy_headers: bool,
    /// `NAVIDROME_URL`; `None` when unset or empty
    navidrome_url: Option<String>,
    /// Optional external `NAVIDROME_PUBLIC_URL` advertised to native/browser clients
    /// when `NAVIDROME_URL` is a container-internal address
    navidrome_public_url: Option<String>,
    /// `NAVIDROME_MUSIC_PATH`; `None` when unset or empty
    navidrome_music_path: Option<PathBuf>,
    /// Optional outbound header (`NAVIDROME_PROXY_USER_HEADER`, e.g., `Remote-User`) sent by
    /// `NavidromeClient` when Navidrome runs with `ReverseProxyWhitelist` + `ReverseProxyUserHeader`.
    navidrome_proxy_user_header: Option<String>,
    /// Why `NAVIDROME_PROXY_USER_HEADER` is off when it was set to an invalid header name.
    navidrome_proxy_user_header_problem: Option<String>,
    /// Optional inbound trusted proxy-header auth (`TRUST_PROXY_AUTH_HEADER` + `TRUST_PROXY_AUTH_CIDRS`).
    proxy_auth: Option<ProxyAuthConfig>,
    /// Why inbound proxy-header auth is off although related env vars were set.
    proxy_auth_problem: Option<String>,
    /// Who can create accounts (`REGISTRATION`)
    registration: RegistrationMode,
    /// Maximum `/api/auth/register` attempts per 5-minute window (`REGISTRATION_RATE_LIMIT`)
    registration_rate_limit: usize,
    /// Seconds slskd waits after the last peer response before ending a search
    /// (`SLSKD_SEARCH_INACTIVITY_SECS`, clamped to `5..=45`, default `15`)
    slskd_search_inactivity_secs: u32,
    /// Why `MCP` switches MCP access off; None when it is on
    mcp_off: Option<String>,
    /// Startup permission for audio matching. An admin can pause it separately.
    sonic_enabled: bool,
    catalog: CatalogConfig,
    /// HTTP server port (default: 9765)
    pub port: u16,
    /// HTTP server bind address (default: "0.0.0.0")
    pub ip: String,
    /// OpenID Connect sign-in, when configured
    oidc: Option<OidcConfig>,
    /// Why single sign-on is off although `OIDC_ISSUER_URL` is set
    oidc_off: Option<String>,
    /// What the YouTube Music backend's helper runs with (`YTDLP_PYTHON`, `YTDLP_SITE_PACKAGES`,
    /// `YTDLP_DENO`, ffmpeg on PATH)
    ytdlp: soulbeet::ytdlp::Tools,
}

#[cfg(feature = "server")]
impl AppConfig {
    /// Load configuration from environment variables.
    pub fn from_env() -> Self {
        // Left as a bare name when it is not on PATH, so the spawn error names it.
        let beet_bin =
            soulbeet::beets::resolve_on_path("beet").unwrap_or_else(|| PathBuf::from("beet"));
        let beets_python = std::env::var_os("BEETS_PYTHON")
            .filter(|p| !p.is_empty())
            .map(PathBuf::from)
            .or_else(|| soulbeet::beets::python_from_shebang(&beet_bin));

        let navidrome_url = std::env::var("NAVIDROME_URL")
            .ok()
            .filter(|v| !v.is_empty());
        let navidrome_public_url = std::env::var("NAVIDROME_PUBLIC_URL")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());
        let registration = parse_registration(
            std::env::var("REGISTRATION")
                .ok()
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty()),
            navidrome_url.is_some(),
        );

        let public_url = std::env::var("PUBLIC_URL")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .map(|v| BaseUrl::parse(&v));
        if let Some(problem) = public_url_problem(public_url.as_ref()) {
            tracing::error!("{problem}");
        }

        let trust_proxy_headers = parse_trust_proxy_headers(
            std::env::var("TRUST_PROXY_HEADERS").ok().as_deref(),
        );
        if let Some(warning) =
            trust_proxy_headers_warning(trust_proxy_headers, public_url.as_ref())
        {
            tracing::warn!("{warning}");
        }

        let (oidc, oidc_off) =
            match OidcConfig::from_lookup(|key| std::env::var(key).ok(), registration) {
                Ok(oidc) => (oidc, None),
                Err(e) => {
                    tracing::error!("Single sign-on is off: {e}");
                    (None, Some(e))
                }
            };

        let (proxy_auth, proxy_auth_problem) =
            match ProxyAuthConfig::from_lookup(|key| std::env::var(key).ok()) {
                Ok(cfg) => (cfg, None),
                Err(e) => {
                    tracing::error!("Inbound proxy header authentication is off: {e}");
                    (None, Some(e))
                }
            };

        let (navidrome_proxy_user_header, navidrome_proxy_user_header_problem) =
            match parse_navidrome_proxy_user_header(
                std::env::var("NAVIDROME_PROXY_USER_HEADER").ok().as_deref(),
            ) {
                Ok(h) => (h, None),
                Err(e) => {
                    tracing::error!("Outbound Navidrome proxy user header is off: {e}");
                    (None, Some(e))
                }
            };

        let database_url =
            std::env::var("DATABASE_URL").unwrap_or_else(|_| "sqlite:soulbeet.db".to_string());
        let catalog = CatalogConfig::from_lookup(|key| std::env::var(key).ok(), &database_url);
        if let Err(problem) = &catalog.source {
            tracing::error!("The music catalog cannot be downloaded: {problem}");
        }

        Self {
            database_url,
            download_path: PathBuf::from(
                std::env::var("DOWNLOAD_PATH").unwrap_or_else(|_| "/downloads".to_string()),
            ),
            beets_config: PathBuf::from(
                std::env::var("BEETS_CONFIG").unwrap_or_else(|_| "beets_config.yaml".to_string()),
            ),
            beets_config_overlay: parse_optional_path(
                std::env::var_os("BEETS_CONFIG_OVERLAY").as_deref(),
            ),
            beets_album_mode: parse_beets_album_mode(
                std::env::var("BEETS_ALBUM_MODE").ok().as_deref(),
            ),
            beet_bin,
            beets_python,
            public_url,
            trust_proxy_headers,
            navidrome_url,
            navidrome_public_url,
            navidrome_music_path: std::env::var_os("NAVIDROME_MUSIC_PATH")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from),
            navidrome_proxy_user_header,
            navidrome_proxy_user_header_problem,
            proxy_auth,
            proxy_auth_problem,
            registration,
            registration_rate_limit: parse_registration_rate_limit(
                std::env::var("REGISTRATION_RATE_LIMIT").ok().as_deref(),
            ),
            slskd_search_inactivity_secs: parse_slskd_search_inactivity_secs(
                std::env::var("SLSKD_SEARCH_INACTIVITY_SECS").ok().as_deref(),
            ),
            mcp_off: parse_mcp_switch(
                std::env::var("MCP")
                    .ok()
                    .as_deref()
                    .map(str::trim)
                    .filter(|v| !v.is_empty()),
            ),
            sonic_enabled: parse_sonic_enabled(std::env::var("SONIC").ok().as_deref()),
            catalog,
            port: std::env::var("PORT")
                .ok()
                .and_then(|p| p.parse().ok())
                .unwrap_or(9765),
            ip: std::env::var("IP").unwrap_or_else(|_| "0.0.0.0".to_string()),
            oidc,
            oidc_off,
            ytdlp: ytdlp_tools(|key| std::env::var_os(key)),
        }
    }

    /// What the YouTube Music backend's helper runs with.
    pub fn ytdlp_tools(&self) -> &soulbeet::ytdlp::Tools {
        &self.ytdlp
    }

    pub(crate) fn sonic_enabled(&self) -> bool {
        self.sonic_enabled
    }

    pub(crate) fn catalog(&self) -> &CatalogConfig {
        &self.catalog
    }

    /// OpenID Connect sign-in settings, when configured.
    pub fn oidc(&self) -> Option<&OidcConfig> {
        self.oidc.as_ref()
    }

    /// Why single sign-on is off although `OIDC_ISSUER_URL` is set.
    pub fn oidc_off(&self) -> Option<&str> {
        self.oidc_off.as_deref()
    }

    /// Get the database URL.
    pub fn database_url(&self) -> &str {
        &self.database_url
    }

    /// Get the download path.
    pub fn download_path(&self) -> &PathBuf {
        &self.download_path
    }

    /// Get the beets config path.
    pub fn beets_config(&self) -> &PathBuf {
        &self.beets_config
    }

    /// Optional overlay YAML file merged on top of `beets_config` (`BEETS_CONFIG_OVERLAY`).
    pub fn beets_config_overlay(&self) -> Option<&Path> {
        self.beets_config_overlay.as_deref()
    }

    /// The `beet` executable.
    pub fn beet_bin(&self) -> &Path {
        &self.beet_bin
    }

    /// The Python that runs `beet`, when it is known.
    pub fn beets_python(&self) -> Option<&Path> {
        self.beets_python.as_deref()
    }

    /// The pinned public address, when `PUBLIC_URL` is set.
    pub fn public_url(&self) -> Option<&Result<BaseUrl, BaseUrlError>> {
        self.public_url.as_ref()
    }

    /// Whether proxy forwarding headers (`Forwarded`, `X-Forwarded-Proto`, `X-Forwarded-Host`)
    /// are trusted when `PUBLIC_URL` is unset (`TRUST_PROXY_HEADERS`).
    pub fn trust_proxy_headers(&self) -> bool {
        self.trust_proxy_headers
    }

    /// Why `PUBLIC_URL` stops every sign-in, if it does.
    pub fn public_url_problem(&self) -> Option<String> {
        public_url_problem(self.public_url.as_ref())
    }

    /// The Navidrome server, when `NAVIDROME_URL` is set.
    pub fn navidrome_url(&self) -> Option<&str> {
        self.navidrome_url.as_deref()
    }

    /// Optional public Navidrome URL override for clients (`NAVIDROME_PUBLIC_URL`).
    pub fn navidrome_public_url(&self) -> Option<&str> {
        self.navidrome_public_url.as_deref()
    }

    /// NAVIDROME_MUSIC_PATH: where the root of Navidrome's default library is on this machine.
    pub fn navidrome_music_path(&self) -> Option<&Path> {
        self.navidrome_music_path.as_deref()
    }

    /// Why NAVIDROME_MUSIC_PATH cannot be used, when it is set and no folder here.
    pub fn navidrome_music_path_problem(&self) -> Option<String> {
        navidrome_music_path_problem(self.navidrome_music_path())
    }

    /// Outbound header name (`NAVIDROME_PROXY_USER_HEADER`) sent to Navidrome when externalized
    /// reverse-proxy auth is enabled on Navidrome; `None` by default.
    pub fn navidrome_proxy_user_header(&self) -> Option<&str> {
        self.navidrome_proxy_user_header.as_deref()
    }

    /// Why `NAVIDROME_PROXY_USER_HEADER` is disabled when set to an invalid value.
    pub fn navidrome_proxy_user_header_problem(&self) -> Option<&str> {
        self.navidrome_proxy_user_header_problem.as_deref()
    }

    /// Inbound trusted reverse-proxy header authentication config (`TRUST_PROXY_AUTH_HEADER` +
    /// `TRUST_PROXY_AUTH_CIDRS`); `None` by default.
    pub fn proxy_auth(&self) -> Option<&ProxyAuthConfig> {
        self.proxy_auth.as_ref()
    }

    /// Why inbound proxy-header authentication is disabled despite partial or invalid env vars.
    pub fn proxy_auth_problem(&self) -> Option<&str> {
        self.proxy_auth_problem.as_deref()
    }

    /// Who can create accounts.
    pub fn registration(&self) -> RegistrationMode {
        self.registration
    }

    /// Maximum `/api/auth/register` attempts allowed per 5-minute window.
    pub fn registration_rate_limit(&self) -> usize {
        self.registration_rate_limit
    }

    /// Seconds slskd waits after the last peer response before ending a search (`5..=45`).
    pub fn slskd_search_inactivity_secs(&self) -> u32 {
        self.slskd_search_inactivity_secs
    }

    /// Why `MCP` switches MCP access off; None when it is on.
    pub fn mcp_off(&self) -> Option<&str> {
        self.mcp_off.as_deref()
    }

    /// Configured `BEETS_ALBUM_MODE` policy (`auto`, `always`, or `never`).
    pub fn beets_album_mode(&self) -> BeetsAlbumMode {
        self.beets_album_mode
    }

    /// The beets import mode for a UI download of `kind`.
    pub fn import_mode_for(&self, kind: crate::ledger::JobKind) -> ImportMode {
        self.beets_album_mode.import_mode_for(kind)
    }
}

/// The YouTube Music helper's programs: the paths `lookup` gives, else where the :full image
/// installs them, and the ffmpeg on PATH. An image without them runs, and the backend's health
/// says what is missing.
#[cfg(feature = "server")]
fn ytdlp_tools(lookup: impl Fn(&str) -> Option<std::ffi::OsString>) -> soulbeet::ytdlp::Tools {
    let path = |key: &str, default: &str| {
        lookup(key)
            .filter(|v| !v.is_empty())
            .map_or_else(|| PathBuf::from(default), PathBuf::from)
    };
    soulbeet::ytdlp::Tools {
        python: path("YTDLP_PYTHON", "/usr/bin/python3"),
        site_packages: path(
            "YTDLP_SITE_PACKAGES",
            "/opt/ytdlp/lib/python3.11/site-packages",
        ),
        deno: path("YTDLP_DENO", "/opt/ytdlp/bin/deno"),
        ffmpeg: soulbeet::beets::resolve_on_path("ffmpeg"),
    }
}

/// Why `path`, the NAVIDROME_MUSIC_PATH set, cannot be used: it is no folder here. Earlier
/// versions read it as Navidrome's own path of its library, which is often not one here.
#[cfg(feature = "server")]
fn navidrome_music_path_problem(path: Option<&Path>) -> Option<String> {
    let path = path.filter(|p| !p.is_dir())?;
    Some(format!(
        "NAVIDROME_MUSIC_PATH is {}, which is not a folder Soulbeet can see. It names where \
         Soulbeet sees the root of Navidrome's default library (earlier versions read it as \
         Navidrome's own path). Until it names that folder or is removed, no song of that \
         library is deleted or replaced: auto-delete keeps every one.",
        path.display()
    ))
}

#[cfg(feature = "server")]
use std::sync::LazyLock;

/// Parse `TRUST_PROXY_HEADERS` (default `true` so zero-config reverse proxies work when
/// `PUBLIC_URL` is unset; set `TRUST_PROXY_HEADERS=false` to ignore forwarded headers).
#[cfg(feature = "server")]
pub(crate) fn parse_trust_proxy_headers(value: Option<&str>) -> bool {
    parse_bool_setting("TRUST_PROXY_HEADERS", value, true)
}

#[cfg(feature = "server")]
fn parse_sonic_enabled(value: Option<&str>) -> bool {
    let value = value.map(str::trim).filter(|s| !s.is_empty());
    match value {
        Some(s) if s.eq_ignore_ascii_case("off") => false,
        Some(s) if s.eq_ignore_ascii_case("on") => true,
        _ => parse_bool_setting("SONIC", value, true),
    }
}

/// Startup warning emitted when forwarded proxy headers are trusted without a pinned `PUBLIC_URL`.
#[cfg(feature = "server")]
pub(crate) fn trust_proxy_headers_warning(
    trust_proxy_headers: bool,
    public_url: Option<&Result<BaseUrl, BaseUrlError>>,
) -> Option<&'static str> {
    if trust_proxy_headers && public_url.is_none() {
        Some(
            "TRUST_PROXY_HEADERS is enabled while PUBLIC_URL is unset; forwarded headers \
             (Forwarded, X-Forwarded-Proto, X-Forwarded-Host) will be trusted from any caller. \
             Set PUBLIC_URL if running behind a reverse proxy, or set TRUST_PROXY_HEADERS=false \
             if exposing Soulbeet directly.",
        )
    } else {
        None
    }
}

/// Whether proxy forwarding headers (`Forwarded`, `X-Forwarded-Proto`, `X-Forwarded-Host`)
/// are trusted by the running instance (`TRUST_PROXY_HEADERS`, default `true`).
#[cfg(feature = "server")]
pub fn trust_proxy_headers() -> bool {
    CONFIG.trust_proxy_headers()
}

/// Global application configuration singleton.
/// Loaded once at startup from environment variables.
#[cfg(feature = "server")]
pub static CONFIG: LazyLock<AppConfig> = LazyLock::new(AppConfig::from_env);

#[cfg(all(test, feature = "server"))]
mod tests {
    use super::*;

    #[test]
    fn audio_matching_is_enabled_by_default_and_accepts_explicit_opt_out() {
        assert!(parse_sonic_enabled(None));
        for value in ["", "  ", "TRUE", "1", "yes", "on", "invalid"] {
            assert!(parse_sonic_enabled(Some(value)), "{value}");
        }
        for value in ["false", " FALSE ", "0", "no", "Off"] {
            assert!(!parse_sonic_enabled(Some(value)), "{value}");
        }
    }

    #[test]
    fn the_catalog_lies_next_to_the_database_and_comes_from_the_project() {
        let unset = CatalogConfig::from_lookup(|_| None, "sqlite:/data/soulbeet.db");
        assert_eq!(unset.dir, PathBuf::from("/data/catalog"));
        assert_eq!(
            unset.source,
            Ok(CatalogSource {
                manifest_url:
                    "https://github.com/terry90/soulbeet/releases/download/catalog-1/manifest.json"
                        .parse()
                        .unwrap(),
                public_key: None,
            })
        );
        let own = |key: &str| {
            let value = match key {
                "CATALOG_DIR" => "/mnt/big/catalog",
                "CATALOG_MANIFEST_URL" => "http://nas.lan/manifest.json",
                "CATALOG_PUBLIC_KEY" => " 6kpsY+KcUgq+9VB7Ey7F+ZVHdq6+vnuSQh7qaRRG0iw= ",
                _ => return None,
            };
            Some(value.to_string())
        };
        let own = CatalogConfig::from_lookup(own, "sqlite:/data/soulbeet.db");
        assert_eq!(own.dir, PathBuf::from("/mnt/big/catalog"));
        let source = own.source.unwrap();
        assert_eq!(source.manifest_url.as_str(), "http://nas.lan/manifest.json");
        assert!(source.public_key.is_some());
    }

    #[test]
    fn a_wrong_catalog_address_or_key_never_falls_back_to_the_default() {
        for (key, value) in [
            ("CATALOG_MANIFEST_URL", "nas.lan/manifest.json"),
            ("CATALOG_MANIFEST_URL", "file:///etc/passwd"),
            ("CATALOG_PUBLIC_KEY", "abc"),
            ("CATALOG_PUBLIC_KEY", "AAAA"),
        ] {
            let config = CatalogConfig::from_lookup(
                |asked| (asked == key).then(|| value.to_string()),
                "sqlite:soulbeet.db",
            );
            assert!(config.source.unwrap_err().contains(key), "{value}");
        }
    }

    #[test]
    fn the_youtube_helper_runs_from_the_full_image_unless_told_otherwise() {
        let tools = ytdlp_tools(|_| None);
        assert_eq!(tools.python, PathBuf::from("/usr/bin/python3"));
        assert_eq!(
            tools.site_packages,
            PathBuf::from("/opt/ytdlp/lib/python3.11/site-packages")
        );
        assert_eq!(tools.deno, PathBuf::from("/opt/ytdlp/bin/deno"));
        let set = |key: &str| match key {
            "YTDLP_PYTHON" => Some("/venv/bin/python".into()),
            "YTDLP_SITE_PACKAGES" => Some("/fakes".into()),
            // An empty value is no value.
            "YTDLP_DENO" => Some("".into()),
            _ => None,
        };
        let tools = ytdlp_tools(set);
        assert_eq!(tools.python, PathBuf::from("/venv/bin/python"));
        assert_eq!(tools.site_packages, PathBuf::from("/fakes"));
        assert_eq!(tools.deno, PathBuf::from("/opt/ytdlp/bin/deno"));
    }

    #[test]
    fn an_unusable_public_url_is_reported() {
        let missing_scheme = BaseUrl::parse("music.example.com");
        let problem = public_url_problem(Some(&missing_scheme)).unwrap();
        assert!(
            problem
                .starts_with("PUBLIC_URL is not usable: 'music.example.com' is not a valid host."),
            "{problem}"
        );
        assert!(problem.ends_with("Nobody can sign in until it is fixed or removed."));
        assert_eq!(public_url_problem(None), None);
        let good = BaseUrl::parse("https://music.example.com");
        assert_eq!(public_url_problem(Some(&good)), None);
    }

    #[test]
    fn a_navidrome_music_path_that_is_no_folder_here_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(navidrome_music_path_problem(None), None);
        assert_eq!(navidrome_music_path_problem(Some(dir.path())), None);
        let missing = dir.path().join("media/music");
        let problem = navidrome_music_path_problem(Some(&missing)).unwrap();
        assert!(
            problem.starts_with(&format!(
                "NAVIDROME_MUSIC_PATH is {}, which is not a folder Soulbeet can see.",
                missing.display()
            )),
            "{problem}"
        );
        let file = dir.path().join("f");
        std::fs::write(&file, b"").unwrap();
        assert!(navidrome_music_path_problem(Some(&file)).is_some());
    }

    #[test]
    fn mcp_is_on_unless_switched_off() {
        for (value, want) in [
            (None, None),
            (Some("on"), None),
            (Some("ON"), None),
            (Some("off"), Some("MCP=off is set")),
            (Some("Off"), Some("MCP=off is set")),
            (
                Some("Disabled"),
                Some("MCP is set to 'Disabled', which is neither on nor off"),
            ),
        ] {
            assert_eq!(parse_mcp_switch(value).as_deref(), want, "{value:?}");
        }
    }

    #[test]
    fn registration_defaults_follow_navidrome() {
        assert_eq!(parse_registration(None, true), RegistrationMode::Navidrome);
        assert_eq!(parse_registration(None, false), RegistrationMode::Admin);
        assert_eq!(
            parse_registration(Some("OPEN"), true),
            RegistrationMode::Open
        );
        assert_eq!(
            parse_registration(Some("bogus"), false),
            RegistrationMode::Admin
        );
    }

    #[test]
    fn registration_rate_limit_defaults_to_ten_and_rejects_zero_or_invalid() {
        assert_eq!(
            parse_registration_rate_limit(None),
            DEFAULT_REGISTRATION_RATE_LIMIT
        );
        assert_eq!(
            parse_registration_rate_limit(Some("")),
            DEFAULT_REGISTRATION_RATE_LIMIT
        );
        assert_eq!(
            parse_registration_rate_limit(Some("0")),
            DEFAULT_REGISTRATION_RATE_LIMIT
        );
        assert_eq!(
            parse_registration_rate_limit(Some("bogus")),
            DEFAULT_REGISTRATION_RATE_LIMIT
        );
        assert_eq!(parse_registration_rate_limit(Some("1")), 1);
        assert_eq!(parse_registration_rate_limit(Some(" 200 ")), 200);
    }

    #[test]
    fn beets_album_mode_defaults_to_auto_and_honors_explicit_overrides() {
        use crate::ledger::JobKind;

        for value in [None, Some(""), Some("  "), Some("auto"), Some("AUTO"), Some("bogus")] {
            let mode = parse_beets_album_mode(value);
            assert_eq!(mode, BeetsAlbumMode::Auto, "{value:?}");
            assert_eq!(mode.import_mode_for(JobKind::Album), ImportMode::Album);
            assert_eq!(mode.import_mode_for(JobKind::Track), ImportMode::Singleton);
        }

        for value in ["true", "TRUE", "1", "yes", " Yes "] {
            let mode = parse_beets_album_mode(Some(value));
            assert_eq!(mode, BeetsAlbumMode::Always, "{value:?}");
            assert_eq!(mode.import_mode_for(JobKind::Album), ImportMode::Album);
            assert_eq!(mode.import_mode_for(JobKind::Track), ImportMode::Album);
        }

        for value in ["false", "FALSE", "0", "no", " No "] {
            let mode = parse_beets_album_mode(Some(value));
            assert_eq!(mode, BeetsAlbumMode::Never, "{value:?}");
            assert_eq!(mode.import_mode_for(JobKind::Album), ImportMode::Singleton);
            assert_eq!(mode.import_mode_for(JobKind::Track), ImportMode::Singleton);
        }
    }

    #[test]
    fn trust_proxy_headers_defaults_true_and_honors_explicit_false() {
        assert!(parse_trust_proxy_headers(None));
        assert!(parse_trust_proxy_headers(Some("true")));
        assert!(parse_trust_proxy_headers(Some("1")));
        assert!(parse_trust_proxy_headers(Some("bogus")));
        assert!(!parse_trust_proxy_headers(Some("false")));
        assert!(!parse_trust_proxy_headers(Some("FALSE")));
        assert!(!parse_trust_proxy_headers(Some("0")));
        assert!(!parse_trust_proxy_headers(Some("no")));
    }

    #[test]
    fn trust_proxy_headers_warns_only_when_enabled_without_public_url() {
        let warning = trust_proxy_headers_warning(true, None).expect("warning expected");
        assert!(warning.contains("PUBLIC_URL"), "{warning}");
        assert!(warning.contains("TRUST_PROXY_HEADERS=false"), "{warning}");

        assert_eq!(trust_proxy_headers_warning(false, None), None);
        let pinned = BaseUrl::parse("https://music.example.com");
        assert_eq!(trust_proxy_headers_warning(true, Some(&pinned)), None);
    }
}

#[cfg(all(test, feature = "server"))]
mod oidc_tests {
    use super::{OidcConfig, RegistrationMode};
    use crate::base_url::BaseUrl;
    use std::collections::HashMap;

    fn parse_with(
        vars: &[(&str, &str)],
        registration: RegistrationMode,
    ) -> Result<Option<OidcConfig>, String> {
        let vars: HashMap<String, String> = vars
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        OidcConfig::from_lookup(|key| vars.get(key).cloned(), registration)
    }

    fn parse(vars: &[(&str, &str)]) -> Result<Option<OidcConfig>, String> {
        parse_with(vars, RegistrationMode::Navidrome)
    }

    const REQUIRED: [(&str, &str); 2] = [
        ("OIDC_ISSUER_URL", "https://id.example.com"),
        ("OIDC_CLIENT_ID", "soulbeet"),
    ];

    fn with_redirect(url: &str) -> Vec<(&str, &str)> {
        let mut vars = REQUIRED.to_vec();
        vars.push(("OIDC_REDIRECT_URL", url));
        vars
    }

    #[test]
    fn disabled_without_issuer() {
        assert!(parse(&[]).unwrap().is_none());
        assert!(parse(&[("OIDC_ISSUER_URL", "  ")]).unwrap().is_none());
    }

    #[test]
    fn defaults() {
        let config = parse(&REQUIRED).unwrap().unwrap();
        assert_eq!(config.client_secret, None);
        // No address is needed: the callback is where the sign-in starts.
        assert_eq!(config.redirect_pin, None);
        assert_eq!(config.scopes, "openid profile email");
        assert_eq!(config.username_claim, "preferred_username");
        assert_eq!(config.provider_name, "SSO");
        assert!(!config.auto_register);
        assert!(config.link_by_username);
    }

    #[test]
    fn missing_client_id_is_an_error() {
        let err = parse(&REQUIRED[..1]).unwrap_err();
        assert!(err.contains("OIDC_CLIENT_ID"), "{err}");
    }

    #[test]
    fn a_redirect_url_pins_the_callback_address() {
        let config = parse(&with_redirect(
            "https://soulbeet.example.com:8443/api/auth/oidc/callback",
        ))
        .unwrap()
        .unwrap();
        assert_eq!(
            config.redirect_pin,
            Some(BaseUrl::parse("https://soulbeet.example.com:8443").unwrap())
        );
    }

    #[test]
    fn invalid_urls_are_errors() {
        let mut vars = REQUIRED.to_vec();
        vars[0].1 = "id.example.com";
        assert!(parse(&vars).unwrap_err().contains("OIDC_ISSUER_URL"));
        vars[0].1 = "ftp://id.example.com";
        assert!(parse(&vars).unwrap_err().contains("OIDC_ISSUER_URL"));
        let err = parse(&with_redirect(
            "soulbeet.example.com/api/auth/oidc/callback",
        ))
        .unwrap_err();
        assert!(err.contains("OIDC_REDIRECT_URL"), "{err}");
    }

    #[test]
    fn redirect_url_must_be_the_callback_route() {
        for url in [
            "https://soulbeet.example.com/oidc/callback",
            "https://soulbeet.example.com",
        ] {
            let err = parse(&with_redirect(url)).unwrap_err();
            assert!(err.contains("/api/auth/oidc/callback"), "{url}: {err}");
        }
        for url in [
            "https://soulbeet.example.com/api/auth/oidc/callback?x=1",
            "https://user@soulbeet.example.com/api/auth/oidc/callback",
        ] {
            let err = parse(&with_redirect(url)).unwrap_err();
            assert!(err.contains("OIDC_REDIRECT_URL"), "{url}: {err}");
        }
    }

    #[test]
    fn openid_scope_is_always_requested() {
        let mut vars = REQUIRED.to_vec();
        vars.push(("OIDC_SCOPES", "profile groups"));
        let config = parse(&vars).unwrap().unwrap();
        assert_eq!(config.scopes, "openid profile groups");
    }

    #[test]
    fn auto_register_follows_registration_unless_set() {
        let auto =
            |vars: &[(&str, &str)], mode| parse_with(vars, mode).unwrap().unwrap().auto_register;
        // Only open registration lets anyone the provider accepts in. In
        // navidrome mode only Navidrome users get accounts.
        assert!(auto(&REQUIRED, RegistrationMode::Open));
        assert!(!auto(&REQUIRED, RegistrationMode::Navidrome));
        assert!(!auto(&REQUIRED, RegistrationMode::Admin));
        // An explicit setting wins in every mode.
        let mut on = REQUIRED.to_vec();
        on.push(("OIDC_AUTO_REGISTER", "yes"));
        let mut off = REQUIRED.to_vec();
        off.push(("OIDC_AUTO_REGISTER", "false"));
        for mode in [
            RegistrationMode::Open,
            RegistrationMode::Navidrome,
            RegistrationMode::Admin,
        ] {
            assert!(auto(&on, mode));
            assert!(!auto(&off, mode));
        }
    }

    #[test]
    fn link_by_username_is_on_unless_turned_off() {
        let link =
            |vars: &[(&str, &str)], mode| parse_with(vars, mode).unwrap().unwrap().link_by_username;
        for mode in [
            RegistrationMode::Open,
            RegistrationMode::Navidrome,
            RegistrationMode::Admin,
        ] {
            assert!(link(&REQUIRED, mode), "{mode:?}");
            for off in ["false", "FALSE", "0", "no"] {
                let mut vars = REQUIRED.to_vec();
                vars.push(("OIDC_LINK_BY_USERNAME", off));
                assert!(!link(&vars, mode), "{off} {mode:?}");
            }
        }
    }

    #[test]
    fn overrides() {
        let mut vars = REQUIRED.to_vec();
        vars.extend([
            ("OIDC_CLIENT_SECRET", "s3cret"),
            ("OIDC_USERNAME_CLAIM", "email"),
            ("OIDC_PROVIDER_NAME", "Pocket ID"),
            ("OIDC_AUTO_REGISTER", "false"),
            ("OIDC_LINK_BY_USERNAME", "false"),
        ]);
        let config = parse(&vars).unwrap().unwrap();
        assert_eq!(config.client_secret.as_deref(), Some("s3cret"));
        assert_eq!(config.username_claim, "email");
        assert_eq!(config.provider_name, "Pocket ID");
        assert!(!config.auto_register);
        assert!(!config.link_by_username);
        assert!(!format!("{config:?}").contains("s3cret"));
    }

    #[test]
    fn an_invalid_switch_keeps_its_default_and_single_sign_on_stays_on() {
        // As BEETS_ALBUM_MODE: a typo is warned about and the default used.
        // Unset auto-register opens no more than REGISTRATION already does.
        let mut vars = REQUIRED.to_vec();
        vars.extend([
            ("OIDC_AUTO_REGISTER", "ture"),
            ("OIDC_LINK_BY_USERNAME", "maybe"),
        ]);
        for (mode, auto_register) in [
            (RegistrationMode::Open, true),
            (RegistrationMode::Navidrome, false),
            (RegistrationMode::Admin, false),
        ] {
            let config = parse_with(&vars, mode).unwrap().unwrap();
            assert_eq!(config.auto_register, auto_register, "{mode:?}");
            assert!(config.link_by_username, "{mode:?}");
        }
    }
}

#[cfg(all(test, feature = "server"))]
mod proxy_auth_config_tests {
    use super::{
        parse_cidr_list, parse_navidrome_proxy_user_header, validate_proxy_header_name, IpCidr,
        ProxyAuthConfig,
    };
    use std::collections::HashMap;
    use std::net::IpAddr;

    fn parse_proxy(vars: &[(&str, &str)]) -> Result<Option<ProxyAuthConfig>, String> {
        let map: HashMap<String, String> = vars
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        ProxyAuthConfig::from_lookup(|k| map.get(k).cloned())
    }

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn disabled_by_default_when_unset_or_empty() {
        assert_eq!(parse_proxy(&[]).unwrap(), None);
        assert_eq!(
            parse_proxy(&[
                ("TRUST_PROXY_AUTH_HEADER", "   "),
                ("TRUST_PROXY_AUTH_CIDRS", "")
            ])
            .unwrap(),
            None
        );
        assert_eq!(parse_navidrome_proxy_user_header(None).unwrap(), None);
        assert_eq!(parse_navidrome_proxy_user_header(Some("  ")).unwrap(), None);
    }

    #[test]
    fn header_without_cidrs_fails_closed() {
        let err = parse_proxy(&[("TRUST_PROXY_AUTH_HEADER", "Remote-User")]).unwrap_err();
        assert!(err.contains("TRUST_PROXY_AUTH_CIDRS"), "{err}");
    }

    #[test]
    fn cidrs_without_header_fails_closed() {
        let err = parse_proxy(&[("TRUST_PROXY_AUTH_CIDRS", "127.0.0.1/32")]).unwrap_err();
        assert!(err.contains("TRUST_PROXY_AUTH_HEADER"), "{err}");
    }

    #[test]
    fn ipv4_and_ipv6_cidr_matching_and_ipv4_mapped_ipv6() {
        let cfg = parse_proxy(&[
            ("TRUST_PROXY_AUTH_HEADER", "Remote-User"),
            (
                "TRUST_PROXY_AUTH_CIDRS",
                "127.0.0.1/32, 172.18.0.0/16, ::1/128, fd00::/8",
            ),
        ])
        .unwrap()
        .unwrap();

        assert_eq!(cfg.header, "Remote-User");
        assert!(cfg.is_trusted_peer(ip("127.0.0.1")));
        assert!(!cfg.is_trusted_peer(ip("127.0.0.2")));
        assert!(cfg.is_trusted_peer(ip("172.18.5.42")));
        assert!(!cfg.is_trusted_peer(ip("172.19.0.1")));
        assert!(!cfg.is_trusted_peer(ip("203.0.113.10")));

        // Dual-stack IPv4-mapped IPv6 addresses match IPv4 CIDRs.
        assert!(cfg.is_trusted_peer(ip("::ffff:127.0.0.1")));
        assert!(cfg.is_trusted_peer(ip("::ffff:172.18.0.5")));
        assert!(!cfg.is_trusted_peer(ip("::ffff:10.0.0.1")));

        // IPv6 CIDRs match IPv6 peers and never match IPv4 peers.
        assert!(cfg.is_trusted_peer(ip("::1")));
        assert!(!cfg.is_trusted_peer(ip("::2")));
        assert!(cfg.is_trusted_peer(ip("fd12:3456::1")));
        assert!(!cfg.is_trusted_peer(ip("fe80::1")));

        // Host bits in input CIDR are normalized.
        let normalized = IpCidr::parse("192.168.1.99/24").unwrap();
        assert!(normalized.contains(ip("192.168.1.1")));
        assert!(!normalized.contains(ip("192.168.2.1")));

        // /1 prefixes work without bit-shift overflow.
        let high_v4 = IpCidr::parse("128.0.0.0/1").unwrap();
        assert!(high_v4.contains(ip("198.51.100.7")));
        assert!(!high_v4.contains(ip("10.0.0.1")));
        assert!(!high_v4.contains(ip("2001:db8::1")));
        let high_v6 = IpCidr::parse("8000::/1").unwrap();
        assert!(high_v6.contains(ip("fd00::1")));
        assert!(!high_v6.contains(ip("2001:db8::1")));
        assert!(!high_v6.contains(ip("198.51.100.7")));
    }

    #[test]
    fn wildcard_zero_prefix_cidrs_fail_closed() {
        for wildcard in ["0.0.0.0/0", "10.0.0.1/0", "::/0", "fe80::/0"] {
            let err = IpCidr::parse(wildcard).unwrap_err();
            assert_eq!(err, super::WILDCARD_CIDR_ERROR, "cidr={wildcard}");
        }

        for list in [
            "0.0.0.0/0",
            "::/0",
            "127.0.0.1/32, 0.0.0.0/0",
            "127.0.0.1/32, ::/0",
        ] {
            let list_err = parse_cidr_list(list).unwrap_err();
            assert_eq!(list_err, super::WILDCARD_CIDR_ERROR, "list={list}");
            let cfg_err = parse_proxy(&[
                ("TRUST_PROXY_AUTH_HEADER", "Remote-User"),
                ("TRUST_PROXY_AUTH_CIDRS", list),
            ])
            .unwrap_err();
            assert_eq!(cfg_err, super::WILDCARD_CIDR_ERROR, "list={list}");
        }
    }

    #[test]
    fn invalid_cidrs_are_rejected_with_clear_errors() {
        for bad in [
            "127.0.0.1",
            "0.0.0.0/0",
            "::/0",
            "127.0.0.1/33",
            "127.0.0.1/-1",
            "::1/129",
            "not-an-ip/24",
            "10.0.0.0/abc",
            "127.0.0.1/32,",
            ",127.0.0.1/32",
            "127.0.0.1/32, ,10.0.0.0/8",
        ] {
            assert!(parse_cidr_list(bad).is_err(), "expected error for '{bad}'");
            assert!(
                parse_proxy(&[
                    ("TRUST_PROXY_AUTH_HEADER", "Remote-User"),
                    ("TRUST_PROXY_AUTH_CIDRS", bad),
                ])
                .is_err(),
                "expected config rejection for '{bad}'"
            );
        }
    }

    #[test]
    fn header_validation_accepts_custom_headers_and_rejects_malformed_or_reserved_headers() {
        for ok in ["Remote-User", "X-Authentik-Username", "X-Forwarded-User"] {
            assert_eq!(
                validate_proxy_header_name("TRUST_PROXY_AUTH_HEADER", ok).unwrap(),
                ok
            );
            assert_eq!(
                parse_navidrome_proxy_user_header(Some(ok)).unwrap().as_deref(),
                Some(ok)
            );
        }

        for bad in [
            "Bad Header",
            "Remote-User\r\nEvil: 1",
            "Authorization",
            "Host",
            "Cookie",
            "X-ND-Authorization",
            "X-Forwarded-For",
        ] {
            assert!(
                validate_proxy_header_name("TRUST_PROXY_AUTH_HEADER", bad).is_err(),
                "expected rejection for '{bad}'"
            );
            assert!(
                parse_navidrome_proxy_user_header(Some(bad)).is_err(),
                "expected rejection for '{bad}'"
            );
        }
    }

    #[test]
    fn a_path_setting_ignores_empty_and_trims_paths() {
        use super::parse_optional_path;
        use std::ffi::OsStr;
        use std::path::PathBuf;
        assert_eq!(parse_optional_path(None), None);
        assert_eq!(parse_optional_path(Some(OsStr::new(""))), None);
        assert_eq!(parse_optional_path(Some(OsStr::new("   \t "))), None);
        assert_eq!(
            parse_optional_path(Some(OsStr::new("/config/override.yaml"))),
            Some(PathBuf::from("/config/override.yaml"))
        );
        assert_eq!(
            parse_optional_path(Some(OsStr::new(" /config/override.yaml "))),
            Some(PathBuf::from("/config/override.yaml"))
        );
    }

    #[test]
    fn slskd_search_inactivity_defaults_validates_and_clamps() {
        use super::parse_slskd_search_inactivity_secs;

        // Unset or blank -> default 15s.
        assert_eq!(parse_slskd_search_inactivity_secs(None), 15);
        assert_eq!(parse_slskd_search_inactivity_secs(Some("")), 15);
        assert_eq!(parse_slskd_search_inactivity_secs(Some("  ")), 15);

        // Whole seconds within 5..=45.
        assert_eq!(parse_slskd_search_inactivity_secs(Some("5")), 5);
        assert_eq!(parse_slskd_search_inactivity_secs(Some("30")), 30);
        assert_eq!(parse_slskd_search_inactivity_secs(Some(" 45 ")), 45);

        // Out-of-range values clamp to 5..=45 (including u32 overflow).
        assert_eq!(parse_slskd_search_inactivity_secs(Some("0")), 5);
        assert_eq!(parse_slskd_search_inactivity_secs(Some("1")), 5);
        assert_eq!(parse_slskd_search_inactivity_secs(Some("46")), 45);
        assert_eq!(parse_slskd_search_inactivity_secs(Some("3600")), 45);
        assert_eq!(
            parse_slskd_search_inactivity_secs(Some("99999999999999999999")),
            45
        );

        // Non-whole-second values fall back to default 15s.
        for bad in ["fifteen", "15s", "15.5", "-10", "15000ms"] {
            assert_eq!(parse_slskd_search_inactivity_secs(Some(bad)), 15, "{bad}");
        }
    }
}
