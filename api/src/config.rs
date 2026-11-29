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
use soulbeet::ImportMode;

/// Default maximum number of `/api/auth/register` attempts admitted per 5-minute window.
#[cfg(feature = "server")]
pub const DEFAULT_REGISTRATION_RATE_LIMIT: usize = 10;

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
    /// Who can create accounts (`REGISTRATION`)
    registration: RegistrationMode,
    /// Maximum `/api/auth/register` attempts per 5-minute window (`REGISTRATION_RATE_LIMIT`)
    registration_rate_limit: usize,
    /// Why `MCP` switches MCP access off; None when it is on
    mcp_off: Option<String>,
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

        let (oidc, oidc_off) =
            match OidcConfig::from_lookup(|key| std::env::var(key).ok(), registration) {
                Ok(oidc) => (oidc, None),
                Err(e) => {
                    tracing::error!("Single sign-on is off: {e}");
                    (None, Some(e))
                }
            };

        Self {
            database_url: std::env::var("DATABASE_URL")
                .unwrap_or_else(|_| "sqlite:soulbeet.db".to_string()),
            download_path: PathBuf::from(
                std::env::var("DOWNLOAD_PATH").unwrap_or_else(|_| "/downloads".to_string()),
            ),
            beets_config: PathBuf::from(
                std::env::var("BEETS_CONFIG").unwrap_or_else(|_| "beets_config.yaml".to_string()),
            ),
            beets_album_mode: parse_beets_album_mode(
                std::env::var("BEETS_ALBUM_MODE").ok().as_deref(),
            ),
            beet_bin,
            beets_python,
            public_url,
            trust_proxy_headers: parse_trust_proxy_headers(
                std::env::var("TRUST_PROXY_HEADERS").ok().as_deref(),
            ),
            navidrome_url,
            navidrome_public_url,
            navidrome_music_path: std::env::var_os("NAVIDROME_MUSIC_PATH")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from),
            registration,
            registration_rate_limit: parse_registration_rate_limit(
                std::env::var("REGISTRATION_RATE_LIMIT").ok().as_deref(),
            ),
            mcp_off: parse_mcp_switch(
                std::env::var("MCP")
                    .ok()
                    .as_deref()
                    .map(str::trim)
                    .filter(|v| !v.is_empty()),
            ),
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

    /// Who can create accounts.
    pub fn registration(&self) -> RegistrationMode {
        self.registration
    }

    /// Maximum `/api/auth/register` attempts allowed per 5-minute window.
    pub fn registration_rate_limit(&self) -> usize {
        self.registration_rate_limit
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
