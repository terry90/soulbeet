use crate::auth::{AuthResponse, LoginOptions};
use dioxus::prelude::*;

#[cfg(feature = "server")]
use crate::{
    auth::{self, PasswordProof, RegistrationMode, NO_PASSWORD},
    base_url::{explain_request_with_proxy, BaseUrl, BaseUrlError, SchemeSource},
    config::CONFIG,
    login_limiter::{Budget, LoginBlock, LoginLimiter, LOGIN_LIMITER},
    models,
    server_fns::{
        rate_limited_error, refusal_error, refusal_error_with, server_error, sign_in_wait_error,
        unauthorized_error, unavailable_error,
    },
    AuthSession, PasswordChangeSession,
};

#[cfg(feature = "server")]
use axum::http::{HeaderMap, Uri};

#[cfg(feature = "server")]
use tower_cookies::{
    cookie::{time, SameSite},
    Cookie, Cookies,
};

pub const AUTH_COOKIE_NAME: &str = "auth_token";

/// Helper to configure the auth cookie consistently
#[cfg(feature = "server")]
fn build_auth_cookie(token: String, secure: bool) -> Cookie<'static> {
    use crate::auth::EXPIRATION_DAYS;

    let mut cookie = Cookie::new(AUTH_COOKIE_NAME, token);
    cookie.set_path("/");
    cookie.set_http_only(true);
    cookie.set_secure(secure);
    cookie.set_same_site(SameSite::Lax);
    cookie.set_expires(time::OffsetDateTime::now_utc() + time::Duration::days(EXPIRATION_DAYS));
    cookie
}

/// Whether `value` is a URL string with an `http://` scheme (case-insensitive).
#[cfg(feature = "server")]
fn is_http_url(value: &str) -> bool {
    value
        .trim()
        .split_once("://")
        .is_some_and(|(scheme, _)| scheme.eq_ignore_ascii_case("http"))
}

/// Whether the browser explicitly indicated it is running on plain `http://` via
/// `Origin` (preferred) or `Referer` (when `Origin` is absent). Non-browser clients
/// that omit both headers return `false`.
#[cfg(feature = "server")]
fn browser_on_plain_http(headers: &HeaderMap) -> bool {
    if let Some(origin) = headers
        .get(axum::http::header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|v| !v.is_empty())
    {
        return is_http_url(origin);
    }
    headers
        .get(axum::http::header::REFERER)
        .and_then(|v| v.to_str().ok())
        .is_some_and(is_http_url)
}

/// Whether a reverse proxy explicitly declared an inbound HTTPS connection via
/// `Forwarded: proto=https` or `X-Forwarded-Proto: https`.
#[cfg(feature = "server")]
fn request_forwarded_https(headers: &HeaderMap) -> bool {
    let forwarded_https = headers
        .get_all("forwarded")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .any(|forwarded| {
            forwarded.split(';').any(|pair| {
                pair.split_once('=').is_some_and(|(k, v)| {
                    k.trim().eq_ignore_ascii_case("proto")
                        && v.trim().trim_matches('"').eq_ignore_ascii_case("https")
                })
            })
        });
    if forwarded_https {
        return true;
    }
    headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(',').next())
        .is_some_and(|p| p.trim().eq_ignore_ascii_case("https"))
}

/// Whether the session cookie gets the Secure flag: the request came in over
/// https, unless the browser's `Origin` says it is on plain http and would drop
/// a Secure cookie.
#[cfg(feature = "server")]
pub(crate) fn secure_for(base: &BaseUrl, origin: Option<&str>) -> bool {
    let browser_on_http = origin.is_some_and(is_http_url);
    base.is_https() && !browser_on_http
}

/// How this request's session cookie is set. Read from the headers before
/// anything is written, so a request whose address cannot be told changes
/// nothing.
#[cfg(feature = "server")]
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct SessionCookie {
    secure: bool,
}

#[cfg(feature = "server")]
impl SessionCookie {
    /// Whether cookies set on the answer get the Secure flag.
    pub(crate) fn secure(&self) -> bool {
        self.secure
    }

    pub(crate) fn for_request(
        headers: &HeaderMap,
        uri: &Uri,
    ) -> Result<SessionCookie, ServerFnError> {
        Self::for_request_with_proxy(
            headers,
            uri,
            CONFIG.public_url(),
            crate::config::trust_proxy_headers(),
        )
    }

    /// Resolves the session cookie for a login submission and rejects plain-HTTP
    /// browser requests when the server is configured to issue `Secure` cookies
    /// (for example when `PUBLIC_URL` is pinned to `https://...`), so the user
    /// sees an actionable HTTPS guidance message instead of a silent cookie drop.
    pub(crate) fn for_login_request(
        headers: &HeaderMap,
        uri: &Uri,
    ) -> Result<SessionCookie, ServerFnError> {
        Self::for_login_request_with_proxy(
            headers,
            uri,
            CONFIG.public_url(),
            crate::config::trust_proxy_headers(),
        )
    }

    /// `for_request` with `public_url`, the parsed `PUBLIC_URL`.
    #[cfg(test)]
    pub(crate) fn for_request_with(
        headers: &HeaderMap,
        uri: &Uri,
        public_url: Option<&Result<BaseUrl, BaseUrlError>>,
    ) -> Result<SessionCookie, ServerFnError> {
        Self::for_request_with_proxy(headers, uri, public_url, true)
    }

    pub(crate) fn for_request_with_proxy(
        headers: &HeaderMap,
        uri: &Uri,
        public_url: Option<&Result<BaseUrl, BaseUrlError>>,
        trust_proxy: bool,
    ) -> Result<SessionCookie, ServerFnError> {
        let explained = explain_request_with_proxy(headers, uri, public_url, trust_proxy);
        let base = explained
            .result
            .map_err(|e| refusal_error(format!("Cannot tell this request's address: {e}")))?;
        let origin = headers
            .get(axum::http::header::ORIGIN)
            .and_then(|v| v.to_str().ok());
        // Never drop the Secure flag when PUBLIC_URL is explicitly pinned to https://.
        let pinned_https = explained.scheme_from == SchemeSource::PublicUrl && base.is_https();
        Ok(SessionCookie {
            secure: pinned_https || secure_for(&base, origin),
        })
    }

    pub(crate) fn for_login_request_with_proxy(
        headers: &HeaderMap,
        uri: &Uri,
        public_url: Option<&Result<BaseUrl, BaseUrlError>>,
        trust_proxy: bool,
    ) -> Result<SessionCookie, ServerFnError> {
        let explained = explain_request_with_proxy(headers, uri, public_url, trust_proxy);
        let base = explained
            .result
            .as_ref()
            .map_err(|e| refusal_error(format!("Cannot tell this request's address: {e}")))?;
        let session = Self::for_request_with_proxy(headers, uri, public_url, trust_proxy)?;
        let proxied_https = trust_proxy && request_forwarded_https(headers);
        if session.secure && browser_on_plain_http(headers) && !proxied_https {
            return Err(refusal_error_with(
                format!("This server requires HTTPS for sign-in cookies. Open {base} instead, or update PUBLIC_URL for local HTTP access."),
                shared::sign_in::SignInRefusal::HttpsRequired,
            ));
        }
        Ok(session)
    }
}

/// Sets the session cookie for the user's current credentials version.
#[cfg(feature = "server")]
pub(crate) fn issue_session_cookie(
    cookies: &Cookies,
    session: &SessionCookie,
    user: &models::user::User,
) -> Result<(), ServerFnError> {
    let token = auth::create_token(
        crate::secret_key::current(),
        &user.id,
        user.credentials_version,
    )
    .map_err(server_error)?;
    cookies.add(build_auth_cookie(token, session.secure));
    Ok(())
}

/// Reads the user's row as it stands now and sets a cookie for its current
/// credentials version.
#[cfg(feature = "server")]
pub(crate) async fn start_session(
    cookies: &Cookies,
    session: &SessionCookie,
    user_id: &str,
) -> Result<models::user::User, ServerFnError> {
    let user = models::user::User::find_by_id(user_id)
        .await
        .map_err(server_error)?
        .ok_or_else(|| server_error("User not found"))?;
    issue_session_cookie(cookies, session, &user)?;
    Ok(user)
}

/// Why strangers cannot register in this mode; `None` only for `Open`.
#[cfg(feature = "server")]
pub(crate) fn registration_refusal(mode: RegistrationMode) -> Option<&'static str> {
    match mode {
        RegistrationMode::Open => None,
        RegistrationMode::Admin => Some(
            "Registration is closed. An admin creates accounts in Settings > Users & Libraries.",
        ),
        RegistrationMode::Navidrome => {
            Some("Accounts are created by signing in with your Navidrome account.")
        }
    }
}

/// What the login page offers besides the password form. Public: it is read
/// before anyone signs in.
#[get("/api/auth/options")]
pub async fn get_login_options() -> Result<LoginOptions, ServerFnError> {
    Ok(LoginOptions {
        sso_provider: CONFIG.oidc().map(|oidc| oidc.provider_name.clone()),
        proxy_auth_enabled: CONFIG.proxy_auth().is_some(),
    })
}

#[cfg(feature = "server")]
static REGISTER_LIMITER: std::sync::LazyLock<std::sync::Mutex<std::collections::VecDeque<std::time::Instant>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::VecDeque::new()));

#[cfg(feature = "server")]
const REGISTER_WINDOW: std::time::Duration = std::time::Duration::from_secs(300);

#[cfg(feature = "server")]
fn check_register_rate_limit_in(
    attempts: &mut std::collections::VecDeque<std::time::Instant>,
    now: std::time::Instant,
    max_per_window: usize,
) -> Result<(), ServerFnError> {
    while attempts
        .front()
        .is_some_and(|t| now.saturating_duration_since(*t) >= REGISTER_WINDOW)
    {
        attempts.pop_front();
    }
    if attempts.len() >= max_per_window {
        return Err(rate_limited_error(
            "Too many registration attempts. Please try again later.",
        ));
    }
    attempts.push_back(now);
    Ok(())
}

#[cfg(feature = "server")]
pub(super) fn check_register_rate_limit() -> Result<(), ServerFnError> {
    let now = std::time::Instant::now();
    let mut attempts = REGISTER_LIMITER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    check_register_rate_limit_in(&mut attempts, now, CONFIG.registration_rate_limit())
}

#[post("/api/auth/register")]
pub async fn register(username: String, password: String) -> Result<(), ServerFnError> {
    super::first_owner::require_initialized().await?;
    if let Some(msg) = registration_refusal(CONFIG.registration()) {
        return Err(refusal_error(msg));
    }
    check_register_rate_limit()?;
    let username = username.trim();
    if username.is_empty() {
        return Err(refusal_error("Username cannot be empty"));
    }
    if password.is_empty() {
        return Err(refusal_error("Password cannot be empty"));
    }
    super::user::check_username_length(username)?;
    let user = models::user::User::create(username, &password)
        .await
        .map_err(super::user::user_change_error)?;
    name_taken_by_account(&user.username);
    crate::core::folders::ensure_user_folder(&user).await;
    Ok(())
}

/// Categorized result of a Navidrome ping attempt.
#[cfg(feature = "server")]
#[derive(Debug, Clone, Copy)]
pub(crate) enum NavidromeAuthResult {
    /// Credentials accepted by Navidrome.
    Success,
    /// Navidrome refused the credentials (Subsonic error code 40).
    AuthFailed,
    /// Navidrome gave no verdict on the credentials: it could not be reached,
    /// a proxy in front of it answered with an HTTP error, its answer could
    /// not be read, or it sent a Subsonic error other than 40.
    Unreachable,
    /// NAVIDROME_URL is unset or empty: this instance runs without Navidrome.
    NotConfigured,
}

/// How long a sign-in waits for Navidrome. The website and the apps give up on
/// a sign-in after 20 seconds, and the answer has to reach them before.
#[cfg(feature = "server")]
const SIGN_IN_NAVIDROME_LIMIT: std::time::Duration = std::time::Duration::from_secs(8);

/// Navidrome's verdict for a sign-in. One that hangs counts as one that is
/// down, so an account's own password still signs in.
#[cfg(feature = "server")]
async fn for_a_sign_in(
    verdict: impl std::future::Future<Output = NavidromeAuthResult>,
) -> NavidromeAuthResult {
    tokio::time::timeout(SIGN_IN_NAVIDROME_LIMIT, verdict)
        .await
        .unwrap_or_else(|_| {
            tracing::warn!("Navidrome gave no verdict in time during a sign-in");
            NavidromeAuthResult::Unreachable
        })
}

/// Try to authenticate against this server's Navidrome with the given
/// credentials.
#[cfg(feature = "server")]
pub(crate) async fn try_navidrome_auth(username: &str, password: &str) -> NavidromeAuthResult {
    match CONFIG.navidrome_url() {
        Some(url) => navidrome_auth_at(url, username, password).await,
        None => NavidromeAuthResult::NotConfigured,
    }
}

/// Try to authenticate against the Navidrome at `url` with the given
/// credentials, with a temporary client's `ping()`.
#[cfg(feature = "server")]
async fn navidrome_auth_at(url: &str, username: &str, password: &str) -> NavidromeAuthResult {
    use soulbeet::NavidromeClientBuilder;

    let ping = match NavidromeClientBuilder::new()
        .base_url(url)
        .username(username)
        .password(password)
        .build()
    {
        Ok(client) => client.ping().await,
        Err(e) => Err(e),
    };
    let result = ping_verdict(&ping);
    if let Err(e) = &ping {
        match result {
            // The name may come from the single sign-on provider.
            NavidromeAuthResult::AuthFailed => tracing::info!(
                "Navidrome refused the credentials for {}: {e}",
                crate::oidc::loggable(username)
            ),
            _ => tracing::warn!("Navidrome gave no verdict during login: {e}"),
        }
    }
    result
}

/// What a login ping's outcome says about the credentials. Only Navidrome's
/// own refusal counts against them. Navidrome sends no other code for a
/// login ping that would: 10 means a required parameter was missing, 0 an
/// internal error, and 41 (token authentication not supported) does not
/// exist in Navidrome, which always accepts tokens.
#[cfg(feature = "server")]
fn ping_verdict(ping: &Result<(), soulbeet::NavidromeError>) -> NavidromeAuthResult {
    match ping {
        Ok(()) => NavidromeAuthResult::Success,
        Err(e) if e.is_wrong_credentials() => NavidromeAuthResult::AuthFailed,
        Err(_) => NavidromeAuthResult::Unreachable,
    }
}

/// Why a name that matches several accounts, none of them exactly, cannot
/// sign in.
#[cfg(feature = "server")]
fn several_accounts(username: &str) -> String {
    format!(
        "Several Soulbeet accounts match '{username}' when letter case is ignored. Sign in \
         with the exact name of your account, and ask an admin to delete the others."
    )
}

/// Who the credentials belong to, once the limiter has let the attempt through.
#[cfg(feature = "server")]
enum Credentials {
    /// Navidrome accepted them.
    Navidrome,
    /// The local password matched; `status` is what Navidrome's answer means.
    Local {
        user: Box<models::user::User>,
        status: shared::system::NavidromeStatus,
    },
}

#[cfg(feature = "server")]
fn on_hold(block: LoginBlock) -> ServerFnError {
    sign_in_wait_error(block, block.retry_after())
}

/// Decides a sign-in. The limiter admits the attempt by name, then counts it
/// against the server's budget for names with or without an account before
/// Navidrome is asked; a failed verification is recorded, and a success
/// clears the name. A database error records nothing. The clock is read when
/// each decision is made, so a slow Navidrome call does not backdate a
/// recorded failure.
///
/// A name with no account waits like one with an account, so the waits do
/// not tell them apart. While failures of names with no account fill their
/// part of the server's budget, those names are refused and the others are
/// not, which does tell them apart for that time.
///
/// For an account linked to Navidrome, Navidrome's refusal is final; its
/// local password counts only while Navidrome is unreachable or not set up.
///
/// Without Navidrome's verdict a password that is not the local one may still
/// be right, so it is not called wrong. Navidrome is asked about every name
/// and every name gets this answer, which tells nothing about its account.
#[cfg(feature = "server")]
async fn authenticate_in(
    db: &sqlx::SqlitePool,
    limiter: &LoginLimiter,
    username: &str,
    password: &str,
    clock: impl Fn() -> std::time::Instant,
    navidrome: impl std::future::Future<Output = NavidromeAuthResult>,
) -> Result<Credentials, ServerFnError> {
    use models::user::NameMatch;
    use shared::system::NavidromeStatus;

    let username = username.trim();

    // No account has an empty or overlong name, so nothing is counted for it:
    // the limiter never holds blank submits or an attacker's oversized names,
    // and Navidrome is never pinged with an empty username.
    if username.is_empty() || !models::user::username_fits(username) {
        return Err(unauthorized_error("Invalid username or password"));
    }
    let attempt = limiter
        .begin(username, clock())
        .map_err(on_hold)?;

    let user = match models::user::User::find_by_name_in(db, username)
        .await
        .map_err(server_error)?
    {
        // Not a wrong password, so nothing is counted.
        NameMatch::Several => return Err(refusal_error(several_accounts(username))),
        NameMatch::None => None,
        NameMatch::One(user) => Some(*user),
    };
    // A name with no account counts and waits as one with an account does,
    // also without Navidrome, where nothing could accept its password: the
    // waits do not tell the two apart, and the budget bounds the failures
    // held in memory.
    let budget = match user {
        Some(_) => Budget::Account,
        None => Budget::NoAccount,
    };
    let attempt = attempt.count(budget, clock()).map_err(on_hold)?;

    let result = navidrome.await;
    if matches!(result, NavidromeAuthResult::Success) {
        attempt.succeeded();
        return Ok(Credentials::Navidrome);
    }

    let refused_by_navidrome = matches!(result, NavidromeAuthResult::AuthFailed);
    let Some(user) = user.filter(|u| {
        !(refused_by_navidrome && u.navidrome_token.is_some()) && u.password_matches(password)
    }) else {
        attempt.failed(clock());
        return Err(match result {
            NavidromeAuthResult::Unreachable => {
                unavailable_error("This sign-in cannot be checked right now. Try again in a moment.")
            }
            _ => unauthorized_error("Invalid username or password"),
        });
    };
    attempt.succeeded();
    // Without Navidrome the status stays Unknown ("not configured") so the UI
    // does not report a server that is down.
    let status = match result {
        NavidromeAuthResult::AuthFailed => NavidromeStatus::InvalidCredentials,
        NavidromeAuthResult::Unreachable => NavidromeStatus::Offline,
        NavidromeAuthResult::NotConfigured | NavidromeAuthResult::Success => {
            NavidromeStatus::Unknown
        }
    };
    Ok(Credentials::Local {
        user: Box::new(user),
        status,
    })
}

/// Starts the account that just took `username` clean at the login form.
/// Without Navidrome nothing could accept a password for the name before, so
/// its failures guarded nothing. With Navidrome they guarded Navidrome's
/// account of that name, and stay.
#[cfg(feature = "server")]
pub(crate) fn name_taken_by_account(username: &str) {
    if CONFIG.navidrome_url().is_none() {
        LOGIN_LIMITER.forget(username);
    }
}

/// The Soulful row that has the name Navidrome just verified.
#[cfg(feature = "server")]
pub(crate) struct ExistingAccount {
    /// The row holds a Navidrome token.
    pub linked: bool,
    /// The submitted password also verifies against the row's own hash.
    pub local_password_ok: bool,
}

/// What a Navidrome-verified login does to the Soulful account of that name.
/// The variants that act on an existing row carry it (`R`), so applying a
/// plan never looks the row up again.
#[cfg(feature = "server")]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum LoginPlan<R> {
    Create,
    Link(R),
    Refresh {
        row: R,
        password_changed: bool,
    },
    /// The row is not linked and its password differs: it may not be the
    /// Navidrome user's, so it is not taken over.
    RefuseUnlinked,
    RefuseNoAccount,
}

#[cfg(feature = "server")]
pub(crate) fn navidrome_login_plan<R>(
    existing: Option<(R, ExistingAccount)>,
    mode: RegistrationMode,
) -> LoginPlan<R> {
    match existing {
        None => match mode {
            RegistrationMode::Navidrome | RegistrationMode::Open => LoginPlan::Create,
            RegistrationMode::Admin => LoginPlan::RefuseNoAccount,
        },
        Some((
            row,
            ExistingAccount {
                linked: true,
                local_password_ok,
            },
        )) => LoginPlan::Refresh {
            row,
            password_changed: !local_password_ok,
        },
        Some((
            row,
            ExistingAccount {
                linked: false,
                local_password_ok: true,
            },
        )) => LoginPlan::Link(row),
        Some((
            _,
            ExistingAccount {
                linked: false,
                local_password_ok: false,
            },
        )) => LoginPlan::RefuseUnlinked,
    }
}

#[cfg(feature = "server")]
#[derive(Debug)] // User has no PartialEq; tests match on the variant
pub(crate) enum LoginOutcome {
    SignedIn {
        user: models::user::User,
        sync_libraries: bool,
    },
    Refused(String),
}

/// The Success branch's database work: finds the row of the verified name,
/// plans, writes, and returns the row read back after the writes. No cookie,
/// no cache eviction.
#[cfg(feature = "server")]
pub(crate) async fn apply_navidrome_login(
    db: &sqlx::SqlitePool,
    username: &str,
    password: &str,
    encrypted_password: &str,
    mode: RegistrationMode,
) -> Result<LoginOutcome, String> {
    use crate::security;
    use models::user::{NameMatch, User};
    use shared::system::NavidromeStatus;

    let username = username.trim();
    if username.is_empty() {
        return Ok(LoginOutcome::Refused(
            "Username cannot be empty".to_string(),
        ));
    }

    let existing = match User::find_by_name_in(db, username).await? {
        NameMatch::None => None,
        NameMatch::One(user) => Some(*user),
        NameMatch::Several => return Ok(LoginOutcome::Refused(several_accounts(username))),
    };
    let connected = NavidromeStatus::Connected.as_str();
    let existing = existing.map(|u| {
        let account = ExistingAccount {
            linked: u.navidrome_token.is_some(),
            local_password_ok: u.password_matches(password),
        };
        (u, account)
    });
    let (id, sync_libraries) = match navidrome_login_plan(existing, mode) {
        LoginPlan::RefuseUnlinked => {
            return Ok(LoginOutcome::Refused(format!(
                "A Soulbeet account named '{username}' exists but is not linked to Navidrome. \
                 If it is yours, sign in to it with its Soulbeet password or single sign-on, \
                 then use Connect Navidrome in Settings > Account. If it is not, or you cannot \
                 sign in to it, ask an admin."
            )));
        }
        LoginPlan::RefuseNoAccount => {
            return Ok(LoginOutcome::Refused(format!(
                "There is no Soulbeet account named '{username}'. An admin creates accounts in \
                 Settings > Users & Libraries."
            )));
        }
        LoginPlan::Create => {
            let user = User::create_in(db, username, password)
                .await
                .map_err(|e| e.to_string())?;
            User::update_navidrome_token_in(db, &user.id, Some(encrypted_password), connected)
                .await?;
            crate::core::folders::ensure_user_folder_in(db, &user).await;
            (user.id, true)
        }
        LoginPlan::Link(user) => {
            User::link_navidrome_in(db, &user.id, encrypted_password, connected).await?;
            (user.id, true)
        }
        LoginPlan::Refresh {
            row: user,
            password_changed,
        } => {
            User::update_navidrome_token_in(db, &user.id, Some(encrypted_password), connected)
                .await?;
            if password_changed {
                User::update_password_in(db, &user.id, password).await?;
                security::note_password_set(&user.id, password);
            }
            (
                user.id,
                password_changed || user.navidrome_status != connected,
            )
        }
    };
    User::find_by_id_in(db, &id)
        .await?
        .map(|user| LoginOutcome::SignedIn {
            user,
            sync_libraries,
        })
        .ok_or_else(|| "User not found".to_string())
}

#[post("/api/auth/login", cookies: Cookies, headers: HeaderMap, uri: Uri)]
pub async fn login(username: String, password: String) -> Result<AuthResponse, ServerFnError> {
    super::first_owner::require_initialized().await?;
    use crate::crypto;
    use crate::db::DB;
    use crate::services::evict_navidrome_client;
    use models::user::User;
    use shared::system::NavidromeStatus;
    use std::time::Instant;

    let session = SessionCookie::for_login_request(&headers, &uri)?;
    let rename_allowed = CONFIG.navidrome_url().is_none();
    let username = username.trim();

    let credentials = authenticate_in(
        &DB,
        &LOGIN_LIMITER,
        username,
        &password,
        Instant::now,
        for_a_sign_in(try_navidrome_auth(username, &password)),
    )
    .await?;

    match credentials {
        Credentials::Navidrome => {
            let encrypted =
                crypto::encrypt(crate::secret_key::current(), &password).map_err(server_error)?;
            let (user, sync_libraries) = match apply_navidrome_login(
                &DB,
                username,
                &password,
                &encrypted,
                CONFIG.registration(),
            )
            .await
            .map_err(server_error)?
            {
                LoginOutcome::SignedIn {
                    user,
                    sync_libraries,
                } => (user, sync_libraries),
                LoginOutcome::Refused(msg) => return Err(refusal_error(msg)),
            };

            // Reset the dismissed banner so it can reappear if credentials break again
            let _ = models::user_settings::UserSettings::reset_navidrome_banner(&user.id).await;

            // Evict any cached client so it picks up the new token
            evict_navidrome_client(&user.id).await;
            if sync_libraries {
                crate::core::navidrome_libraries::request_library_sync();
            }

            issue_session_cookie(&cookies, &session, &user)?;

            Ok(AuthResponse {
                password_change_required: crate::security::password_change_required(&user.id),
                username: user.username,
                user_id: user.id,
                navidrome_status: NavidromeStatus::Connected,
                role: user.role,
                rename_allowed,
            })
        }
        Credentials::Local { user, status } => {
            // Keep the existing token so it works again once Navidrome is back
            User::update_navidrome_token(
                &user.id,
                user.navidrome_token.as_deref(),
                status.as_str(),
            )
            .await
            .map_err(server_error)?;

            if status == NavidromeStatus::InvalidCredentials {
                // Evict cached client with stale credentials
                evict_navidrome_client(&user.id).await;
            }

            let user = start_session(&cookies, &session, &user.id).await?;

            Ok(AuthResponse {
                password_change_required: crate::security::password_change_required(&user.id),
                username: user.username,
                user_id: user.id,
                navidrome_status: status,
                role: user.role,
                rename_allowed,
            })
        }
    }
}

/// Connects the signed-in account to Navidrome: stores the Navidrome
/// password once Navidrome accepts it for the account's own username, as a
/// Navidrome login does, without signing anyone out. `navidrome` asks
/// Navidrome about the name it is given. Attempts are held back as the
/// account's password proofs: a wrong password counts as a failed proof,
/// apart from failed sign-ins of the name at the login form.
#[cfg(feature = "server")]
pub(crate) async fn connect_navidrome_in<F>(
    db: &sqlx::SqlitePool,
    limiter: &LoginLimiter,
    user: &auth::UserCtx,
    encrypted_password: &str,
    clock: impl Fn() -> std::time::Instant,
    navidrome: impl FnOnce(String) -> F,
) -> Result<(), ServerFnError>
where
    F: std::future::Future<Output = NavidromeAuthResult>,
{
    use shared::system::NavidromeStatus;

    let attempt = limiter
        .begin_proof(&user.user_id, clock())
        .map_err(rate_limited_error)?;
    match navidrome(user.username.clone()).await {
        NavidromeAuthResult::Success => {
            attempt.succeeded();
            models::user::User::update_navidrome_token_in(
                db,
                &user.user_id,
                Some(encrypted_password),
                NavidromeStatus::Connected.as_str(),
            )
            .await
            .map_err(server_error)
        }
        NavidromeAuthResult::AuthFailed => {
            attempt.failed(clock());
            Err(refusal_error(format!(
                "Navidrome refused this password for '{}'.",
                user.username
            )))
        }
        NavidromeAuthResult::Unreachable => Err(refusal_error(
            "Navidrome did not answer, so nothing changed. Try again later.",
        )),
        NavidromeAuthResult::NotConfigured => {
            Err(refusal_error("This server does not use Navidrome."))
        }
    }
}

/// What proves `user` is the signed-in person's before they link it to
/// single sign-on or change its password, with `navidrome_configured`
/// saying NAVIDROME_URL is set.
#[cfg(feature = "server")]
pub(crate) fn password_proof(
    user: &models::user::User,
    navidrome_configured: bool,
) -> PasswordProof {
    if user.has_password() {
        PasswordProof::Password
    } else if navidrome_configured && user.navidrome_token.is_some() {
        PasswordProof::NavidromePassword
    } else {
        PasswordProof::NoPassword
    }
}

/// Checks that `password` is the one the login form signs in to `user`
/// with, before a link hands the account to whoever the provider vouches
/// for or a new password replaces it: a session left open is not enough,
/// and an account without that password gets one from an admin. Held back
/// by the account's own failed proofs, which a wrong password adds to; failed
/// sign-ins of its name at the login form do not hold it back.
/// For an account linked to Navidrome, Navidrome's verdict decides while it
/// gives one, as at the login form. `navidrome` asks Navidrome about the
/// name it is given.
#[cfg(feature = "server")]
pub(crate) async fn prove_password_in<F>(
    limiter: &LoginLimiter,
    user: &models::user::User,
    password: &str,
    navidrome_configured: bool,
    clock: impl Fn() -> std::time::Instant,
    navidrome: impl FnOnce(String) -> F,
) -> Result<(), ServerFnError>
where
    F: std::future::Future<Output = NavidromeAuthResult>,
{
    let proof = password_proof(user, navidrome_configured);
    if proof == PasswordProof::NoPassword {
        return Err(refusal_error(NO_PASSWORD));
    }
    let attempt = limiter
        .begin_proof(&user.id, clock())
        .map_err(rate_limited_error)?;
    let verdict = if navidrome_configured && user.navidrome_token.is_some() {
        navidrome(user.username.clone()).await
    } else {
        NavidromeAuthResult::NotConfigured
    };
    let proven = match verdict {
        NavidromeAuthResult::Success => true,
        NavidromeAuthResult::AuthFailed => false,
        NavidromeAuthResult::Unreachable if proof == PasswordProof::NavidromePassword => {
            return Err(refusal_error(
                "Navidrome did not answer, so nothing changed. Try again later.",
            ));
        }
        NavidromeAuthResult::Unreachable | NavidromeAuthResult::NotConfigured => {
            user.password_matches(password)
        }
    };
    if proven {
        attempt.succeeded();
        Ok(())
    } else {
        attempt.failed(clock());
        Err(refusal_error("Wrong password."))
    }
}

/// `prove_password_in` with this server's limiter and Navidrome.
#[cfg(feature = "server")]
pub(crate) async fn prove_password(
    user: &models::user::User,
    password: &str,
) -> Result<(), ServerFnError> {
    prove_password_in(
        &LOGIN_LIMITER,
        user,
        password,
        CONFIG.navidrome_url().is_some(),
        std::time::Instant::now,
        |username| async move { try_navidrome_auth(&username, password).await },
    )
    .await
}

/// Connects the signed-in account to Navidrome with its Navidrome password.
#[post("/api/auth/navidrome/connect", auth: AuthSession)]
pub async fn connect_navidrome(password: String) -> Result<(), ServerFnError> {
    use crate::crypto;
    use crate::db::DB;
    use crate::services::evict_navidrome_client;
    use std::time::Instant;

    if password.is_empty() {
        return Err(refusal_error("Enter your Navidrome password."));
    }
    let encrypted =
        crypto::encrypt(crate::secret_key::current(), &password).map_err(server_error)?;
    let password = &password;
    connect_navidrome_in(
        &DB,
        &LOGIN_LIMITER,
        &auth.0,
        &encrypted,
        Instant::now,
        |username| async move { try_navidrome_auth(&username, password).await },
    )
    .await?;
    tracing::info!(
        "User {} connected Navidrome",
        crate::oidc::loggable(&auth.0.username)
    );

    // The banner may come back if the credentials break again.
    let _ = models::user_settings::UserSettings::reset_navidrome_banner(&auth.0.user_id).await;
    // A cached client still holds the old password.
    evict_navidrome_client(&auth.0.user_id).await;
    // Startup can precede the first account with permission to create libraries.
    crate::core::navidrome_libraries::request_library_sync();
    crate::events::notify_user(
        &auth.0.id(),
        &[
            shared::events::StateDomain::Settings,
            shared::events::StateDomain::Library,
            shared::events::StateDomain::Mixes,
        ],
        None,
        None,
    );
    Ok(())
}

#[cfg(feature = "server")]
mod renewal;

#[post("/api/auth/refresh", cookies: Cookies, headers: HeaderMap, uri: Uri)]
pub async fn refresh_token() -> Result<(), ServerFnError> {
    use axum::http::{header, HeaderName, HeaderValue};
    use dioxus::fullstack::FullstackContext;

    let session = SessionCookie::for_request(&headers, &uri)?;
    let token = super::guard::extract_session_token(Some(&cookies), &headers);
    let response =
        FullstackContext::current().ok_or_else(|| server_error("No response context"))?;
    let (access, secret) = renewal::refresh_in(
        &crate::db::DB,
        crate::secret_key::current(),
        token.as_deref(),
        &headers,
        &uri,
    )
    .await?;
    response.add_response_header(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    if let Some(secret) = secret {
        let mut value = HeaderValue::from_str(&secret).map_err(server_error)?;
        value.set_sensitive(true);
        response.add_response_header(HeaderName::from_static(renewal::RENEWAL), value);
    }
    cookies.add(build_auth_cookie(access, session.secure));
    Ok(())
}

#[cfg(all(test, feature = "server"))]
async fn sign_out_in(
    cookies: &Cookies,
    db: &sqlx::SqlitePool,
    key: &crate::secret_key::SecretKey,
    now: i64,
) -> Result<(), ServerFnError> {
    sign_out_with_headers_in(cookies, &HeaderMap::new(), &Uri::default(), db, key, now).await
}

/// Clear the cookie only after revocation succeeds. A device away longer
/// than its access token lasts can still end the session with its grant.
#[cfg(feature = "server")]
async fn sign_out_with_headers_in(
    cookies: &Cookies,
    headers: &HeaderMap,
    uri: &Uri,
    db: &sqlx::SqlitePool,
    key: &crate::secret_key::SecretKey,
    now: i64,
) -> Result<(), ServerFnError> {
    if let Some(token) = super::guard::extract_session_token(Some(cookies), headers) {
        let claims = match auth::verify_token(key, &token) {
            Ok(claims) => Some(claims),
            Err(_) => renewal::grant_in(db, key, &token, headers).await?,
        };
        if let Some(claims) = claims {
            super::guard::check_named_account(&claims.sub, headers, uri)?;
            // Another copy may have refreshed just before sign-out. Remember
            // this session through that copy's lifetime and verification leeway.
            let expires_at = now
                + chrono::Duration::days(auth::EXPIRATION_DAYS).num_seconds()
                + jsonwebtoken::Validation::default().leeway as i64;
            models::revoked_session::RevokedSession::revoke_in(db, &claims.jti, expires_at, now)
                .await
                .map_err(server_error)?;
        }
    }
    let mut cookie = Cookie::new(AUTH_COOKIE_NAME, "");
    cookie.set_path("/");
    cookies.remove(cookie);
    Ok(())
}

#[post("/api/auth/logout", cookies: Cookies, headers: HeaderMap, uri: Uri)]
pub async fn logout() -> Result<(), ServerFnError> {
    sign_out_with_headers_in(
        &cookies,
        &headers,
        &uri,
        &crate::db::DB,
        crate::secret_key::current(),
        chrono::Utc::now().timestamp(),
    )
    .await
}

/// Builds a `NavidromeClient` for a user: uses the stored decrypted password when present,
/// or falls back to outbound proxy-header authentication (`NAVIDROME_PROXY_USER_HEADER`) when
/// configured for deployments where Navidrome runs with `ReverseProxyWhitelist` +
/// `ReverseProxyUserHeader`.
#[cfg(feature = "server")]
pub fn build_navidrome_client_for_user(
    url: &str,
    username: &str,
    stored_password: Option<&str>,
    proxy_user_header: Option<&str>,
) -> Result<soulbeet::NavidromeClient, soulbeet::NavidromeError> {
    use soulbeet::NavidromeClientBuilder;

    if let Some(password) = stored_password {
        return NavidromeClientBuilder::new()
            .base_url(url)
            .username(username)
            .password(password)
            .build();
    }
    if let Some(header) = proxy_user_header.map(str::trim).filter(|h| !h.is_empty()) {
        return soulbeet::NavidromeClient::with_proxy_user(url, header, username);
    }
    Err(soulbeet::NavidromeError::Config(
        "No Navidrome password or NAVIDROME_PROXY_USER_HEADER configured".to_string(),
    ))
}

/// Try to authenticate against this server's Navidrome via the configured outbound proxy user
/// header (`NAVIDROME_PROXY_USER_HEADER`), without requiring a plaintext password.
#[cfg(feature = "server")]
pub(crate) async fn try_navidrome_proxy_auth(username: &str) -> NavidromeAuthResult {
    let (Some(url), Some(header)) = (CONFIG.navidrome_url(), CONFIG.navidrome_proxy_user_header())
    else {
        return NavidromeAuthResult::NotConfigured;
    };
    navidrome_proxy_auth_at(url, header, username).await
}

#[cfg(feature = "server")]
async fn navidrome_proxy_auth_at(
    url: &str,
    header: &str,
    username: &str,
) -> NavidromeAuthResult {
    let ping = match build_navidrome_client_for_user(url, username, None, Some(header)) {
        Ok(client) => client.ping().await,
        Err(e) => Err(e),
    };
    let result = ping_verdict(&ping);
    if let Err(e) = &ping {
        match result {
            NavidromeAuthResult::AuthFailed => tracing::info!(
                "Navidrome proxy-header auth refused {}: {e}",
                crate::oidc::loggable(username)
            ),
            _ => tracing::warn!("Navidrome proxy-header auth gave no verdict: {e}"),
        }
    }
    result
}

/// Extracts the TCP peer `SocketAddr` from Axum's `ConnectInfo<SocketAddr>` extension when
/// present, returning `None` otherwise so callers can fail closed without panicking.
#[cfg(feature = "server")]
pub struct OptionalPeerAddr(pub Option<std::net::SocketAddr>);

#[cfg(feature = "server")]
impl<S> axum::extract::FromRequestParts<S> for OptionalPeerAddr
where
    S: Send + Sync,
{
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        _state: &S,
    ) -> Result<Self, Self::Rejection> {
        let addr = parts
            .extensions
            .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
            .map(|ci| ci.0);
        Ok(Self(addr))
    }
}

/// Why an inbound trusted-proxy-header authentication attempt was rejected.
#[cfg(feature = "server")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ProxyAuthRejection {
    /// `TRUST_PROXY_AUTH_HEADER` and/or `TRUST_PROXY_AUTH_CIDRS` are not configured.
    Disabled,
    /// The socket peer address is unavailable (`ConnectInfo<SocketAddr>` missing).
    MissingPeerAddr,
    /// The TCP peer IP does not fall inside `TRUST_PROXY_AUTH_CIDRS`.
    UntrustedPeer(std::net::IpAddr),
    /// The configured header is absent from the request.
    MissingHeader,
    /// Multiple values were sent for the configured header (rejected to prevent smuggling).
    AmbiguousHeader,
    /// Header value is empty, whitespace-padded, non-UTF-8, contains control chars, or too long.
    InvalidUsername,
}

/// Extracts a proxy-authenticated username strictly gated on:
/// 1. `TRUST_PROXY_AUTH_HEADER` + `TRUST_PROXY_AUTH_CIDRS` both configured (`config.is_some()`),
/// 2. TCP peer socket IP present via `ConnectInfo<SocketAddr>` (NEVER `X-Forwarded-For`),
/// 3. TCP peer IP matching `TRUST_PROXY_AUTH_CIDRS`,
/// 4. Exactly one well-formed header value.
#[cfg(feature = "server")]
pub(crate) fn extract_trusted_proxy_user(
    config: Option<&crate::config::ProxyAuthConfig>,
    peer: Option<std::net::SocketAddr>,
    headers: &HeaderMap,
) -> Result<String, ProxyAuthRejection> {
    let cfg = config.ok_or(ProxyAuthRejection::Disabled)?;
    let peer_addr = peer.ok_or(ProxyAuthRejection::MissingPeerAddr)?;
    if !cfg.is_trusted_peer(peer_addr.ip()) {
        return Err(ProxyAuthRejection::UntrustedPeer(peer_addr.ip()));
    }
    let header_name = axum::http::HeaderName::from_bytes(cfg.header.as_bytes())
        .map_err(|_| ProxyAuthRejection::Disabled)?;
    let mut values = headers.get_all(&header_name).iter();
    let Some(first) = values.next() else {
        return Err(ProxyAuthRejection::MissingHeader);
    };
    if values.next().is_some() {
        return Err(ProxyAuthRejection::AmbiguousHeader);
    }
    let raw = first
        .to_str()
        .map_err(|_| ProxyAuthRejection::InvalidUsername)?;
    if raw.is_empty()
        || raw != raw.trim()
        || raw.chars().any(|c| c.is_control())
        || !models::user::username_fits(raw)
    {
        return Err(ProxyAuthRejection::InvalidUsername);
    }
    Ok(raw.to_string())
}

/// Persists the current Navidrome status for a passwordless proxy-auth account when
/// `NAVIDROME_PROXY_USER_HEADER` is configured, preventing stale `"connected"` state in SQLite.
#[cfg(feature = "server")]
async fn sync_proxy_user_navidrome_status(
    db: &sqlx::SqlitePool,
    user: models::user::User,
    navidrome_status: shared::system::NavidromeStatus,
    navidrome_proxy_header_configured: bool,
) -> Result<models::user::User, String> {
    if navidrome_proxy_header_configured && user.navidrome_token.is_none() {
        models::user::User::update_navidrome_token_in(
            db,
            &user.id,
            None,
            navidrome_status.as_str(),
        )
        .await?;
        return models::user::User::find_by_id_in(db, &user.id)
            .await?
            .ok_or_else(|| "User not found".to_string());
    }
    Ok(user)
}

/// Inserts a new passwordless user row for proxy-header login, recovering cleanly if a
/// concurrent first-time login wins the `UNIQUE` / case-insensitive username trigger race.
#[cfg(feature = "server")]
async fn insert_or_fetch_proxy_user_in(
    db: &sqlx::SqlitePool,
    username: &str,
    navidrome_status: shared::system::NavidromeStatus,
    navidrome_proxy_header_configured: bool,
) -> Result<LoginOutcome, String> {
    use models::user::{NameMatch, User};

    let id = uuid::Uuid::new_v4().to_string();
    let inserted = sqlx::query_as::<_, User>(
        "INSERT INTO users (id, username, password_hash, navidrome_status, changelog_seen, role) \
         VALUES (?, ?, '', ?, ?, 'user') RETURNING *",
    )
    .bind(&id)
    .bind(username)
    .bind(navidrome_status.as_str())
    .bind(shared::changelog::running_version().to_string())
    .fetch_one(db)
    .await;

    match inserted {
        Ok(user) => {
            crate::core::folders::ensure_user_folder_in(db, &user).await;
            Ok(LoginOutcome::SignedIn {
                user,
                sync_libraries: true,
            })
        }
        Err(sqlx::Error::Database(e))
            if e.is_unique_violation() || e.message() == "username taken" =>
        {
            match User::find_by_name_in(db, username).await? {
                NameMatch::One(existing) => {
                    let updated = sync_proxy_user_navidrome_status(
                        db,
                        *existing,
                        navidrome_status,
                        navidrome_proxy_header_configured,
                    )
                    .await?;
                    Ok(LoginOutcome::SignedIn {
                        user: updated,
                        sync_libraries: true,
                    })
                }
                NameMatch::Several => Ok(LoginOutcome::Refused(several_accounts(username))),
                NameMatch::None => Err(e.to_string()),
            }
        }
        Err(e) => Err(e.to_string()),
    }
}

/// Resolves or provisions a Soulbeet account for a proxy-verified `username`, honoring
/// `RegistrationMode` and never auto-granting admin privileges to newly created users.
#[cfg(feature = "server")]
pub(crate) async fn apply_proxy_auth_login(
    db: &sqlx::SqlitePool,
    username: &str,
    mode: RegistrationMode,
    navidrome_status: shared::system::NavidromeStatus,
    navidrome_proxy_header_configured: bool,
) -> Result<LoginOutcome, String> {
    use models::user::{NameMatch, User};
    use shared::system::NavidromeStatus;

    match User::find_by_name_in(db, username).await? {
        NameMatch::Several => Ok(LoginOutcome::Refused(several_accounts(username))),
        NameMatch::One(user) => {
            let sync_libraries = navidrome_status == NavidromeStatus::Connected
                && user.navidrome_status != NavidromeStatus::Connected.as_str();
            let updated = sync_proxy_user_navidrome_status(
                db,
                *user,
                navidrome_status,
                navidrome_proxy_header_configured,
            )
            .await?;
            Ok(LoginOutcome::SignedIn {
                user: updated,
                sync_libraries,
            })
        }
        NameMatch::None => {
            let can_provision = match mode {
                RegistrationMode::Open => true,
                RegistrationMode::Navidrome => navidrome_status == NavidromeStatus::Connected,
                RegistrationMode::Admin => false,
            };
            if !can_provision {
                return Ok(LoginOutcome::Refused(format!(
                    "There is no Soulbeet account named '{username}'. An admin creates accounts in Settings > Users & Libraries."
                )));
            }
            insert_or_fetch_proxy_user_in(
                db,
                username,
                navidrome_status,
                navidrome_proxy_header_configured,
            )
            .await
        }
    }
}

/// What Navidrome's verdict means for a reverse proxy sign-in, which waits for
/// it no longer than one with a password.
#[cfg(feature = "server")]
async fn proxy_sign_in_status(
    verdict: impl std::future::Future<Output = NavidromeAuthResult>,
) -> shared::system::NavidromeStatus {
    use shared::system::NavidromeStatus;

    match for_a_sign_in(verdict).await {
        NavidromeAuthResult::Success => NavidromeStatus::Connected,
        NavidromeAuthResult::AuthFailed => NavidromeStatus::InvalidCredentials,
        NavidromeAuthResult::Unreachable => NavidromeStatus::Offline,
        NavidromeAuthResult::NotConfigured => NavidromeStatus::Unknown,
    }
}

/// Authenticates a user from a trusted reverse proxy header (such as `Remote-User` or
/// `X-Authentik-Username`) when both `TRUST_PROXY_AUTH_HEADER` and `TRUST_PROXY_AUTH_CIDRS`
/// are configured and the TCP peer IP matches the CIDR allowlist.
#[post(
    "/api/auth/proxy-login",
    cookies: Cookies,
    headers: HeaderMap,
    uri: Uri,
    peer: OptionalPeerAddr
)]
pub async fn proxy_login() -> Result<AuthResponse, ServerFnError> {
    super::first_owner::require_initialized().await?;
    use crate::db::DB;
    use shared::system::NavidromeStatus;

    let username = match extract_trusted_proxy_user(CONFIG.proxy_auth(), peer.0, &headers) {
        Ok(u) => u,
        Err(ProxyAuthRejection::Disabled) => {
            return Err(unauthorized_error(
                "Proxy header authentication is not enabled on this server",
            ));
        }
        Err(ProxyAuthRejection::MissingPeerAddr) => {
            tracing::warn!("Rejected proxy-login: peer socket address unavailable");
            return Err(unauthorized_error(
                "Proxy header authentication failed: untrusted connection",
            ));
        }
        Err(ProxyAuthRejection::UntrustedPeer(ip)) => {
            tracing::warn!(
                "Rejected proxy-login from untrusted peer IP {ip} (not in TRUST_PROXY_AUTH_CIDRS)"
            );
            return Err(unauthorized_error(
                "Proxy header authentication failed: untrusted peer",
            ));
        }
        Err(ProxyAuthRejection::MissingHeader)
        | Err(ProxyAuthRejection::AmbiguousHeader)
        | Err(ProxyAuthRejection::InvalidUsername) => {
            return Err(unauthorized_error(
                "Proxy header authentication failed: missing or invalid user header",
            ));
        }
    };

    let session = SessionCookie::for_login_request(&headers, &uri)?;
    let rename_allowed = CONFIG.navidrome_url().is_none();
    let navidrome_proxy_header_configured = CONFIG.navidrome_proxy_user_header().is_some();

    let navidrome_status = proxy_sign_in_status(try_navidrome_proxy_auth(&username)).await;

    let (user, sync_libraries) = match apply_proxy_auth_login(
        &DB,
        &username,
        CONFIG.registration(),
        navidrome_status,
        navidrome_proxy_header_configured,
    )
    .await
    .map_err(server_error)?
    {
        LoginOutcome::SignedIn {
            user,
            sync_libraries,
        } => (user, sync_libraries),
        LoginOutcome::Refused(msg) => return Err(refusal_error(msg)),
    };

    if navidrome_status == NavidromeStatus::InvalidCredentials {
        crate::services::evict_navidrome_client(&user.id).await;
    }
    if sync_libraries {
        crate::core::navidrome_libraries::request_library_sync();
    }

    issue_session_cookie(&cookies, &session, &user)?;

    let effective_status =
        if navidrome_proxy_header_configured && user.navidrome_token.is_none() {
            navidrome_status
        } else if navidrome_status == NavidromeStatus::Connected {
            NavidromeStatus::Connected
        } else {
            NavidromeStatus::from(user.navidrome_status)
        };

    Ok(AuthResponse {
        password_change_required: crate::security::password_change_required(&user.id),
        username: user.username,
        user_id: user.id,
        navidrome_status: effective_status,
        role: user.role,
        rename_allowed,
    })
}

/// Who is signed in, also for a session that may only choose a new
/// password, so the app can ask for one.
#[get("/api/auth/me", auth: PasswordChangeSession)]
pub async fn get_current_user() -> Result<Option<AuthResponse>, ServerFnError> {
    let user = auth.0;

    let status = models::user::User::find_by_id(&user.user_id)
        .await
        .ok()
        .flatten()
        .map(|u| shared::system::NavidromeStatus::from(u.navidrome_status))
        .unwrap_or_default();

    Ok(Some(AuthResponse {
        password_change_required: crate::security::password_change_required(&user.user_id),
        username: user.username,
        user_id: user.user_id,
        navidrome_status: status,
        role: user.role,
        rename_allowed: CONFIG.navidrome_url().is_none(),
    }))
}

#[cfg(all(test, feature = "server"))]
mod tests {
    use super::*;
    use axum::http::{HeaderName, HeaderValue};

    fn derived(base: &str) -> BaseUrl {
        BaseUrl::parse(base).unwrap()
    }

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

    fn path_only() -> Uri {
        Uri::from_static("/api/auth/login")
    }

    fn cookie_for(
        pairs: &[(&str, &str)],
        public_url: Option<&Result<BaseUrl, BaseUrlError>>,
    ) -> Result<SessionCookie, ServerFnError> {
        SessionCookie::for_request_with(&headers(pairs), &path_only(), public_url)
    }

    fn secure_cookie_for(pairs: &[(&str, &str)]) -> bool {
        cookie_for(pairs, None).unwrap().secure
    }

    #[test]
    fn cookie_is_secure_for_an_https_base() {
        assert_eq!(build_auth_cookie("t".into(), true).secure(), Some(true));
        assert!(secure_for(
            &derived("https://music.example.com"),
            Some("https://music.example.com")
        ));
        assert!(secure_for(&derived("https://music.example.com"), None));
    }

    #[test]
    fn cookie_is_not_secure_for_an_http_base() {
        assert!(!secure_for(&derived("http://192.168.1.5:9765"), None));
    }

    #[test]
    fn a_lan_browser_on_plain_http_gets_a_cookie_it_keeps() {
        // http://nas:9765 typed in the browser, no proxy: the host derives
        // https, and the browser's Origin says http.
        assert!(!secure_cookie_for(&[
            ("host", "nas:9765"),
            ("origin", "http://nas:9765"),
        ]));
        assert!(!secure_cookie_for(&[("host", "192.168.1.5:9765")]));
    }

    #[test]
    fn a_named_host_gets_a_secure_cookie() {
        assert!(secure_cookie_for(&[("host", "music.example.com")]));
        assert!(secure_cookie_for(&[
            ("host", "soulful:9765"),
            ("x-forwarded-host", "music.example.com"),
            ("x-forwarded-proto", "https"),
            ("origin", "https://music.example.com"),
        ]));
    }

    #[test]
    fn a_request_without_an_address_is_refused() {
        let err = cookie_for(&[], None).err().unwrap();
        assert_eq!(code(&err), 409);
    }

    #[test]
    fn the_public_url_pin_decides_the_cookie() {
        let pin = BaseUrl::parse("https://music.example.com");
        assert!(
            cookie_for(&[("host", "192.168.1.5:9765")], Some(&pin))
                .unwrap()
                .secure
        );
        let bad = BaseUrl::parse("music.example.com");
        let err = cookie_for(&[("host", "music.example.com")], Some(&bad))
            .err()
            .unwrap();
        assert_eq!(code(&err), 409);
    }

    #[test]
    fn an_http2_request_without_host_gets_a_cookie() {
        let uri = Uri::from_static("http://music.example.com/api/auth/login");
        let session = SessionCookie::for_request_with(&HeaderMap::new(), &uri, None).unwrap();
        assert!(session.secure);
    }

    #[test]
    fn cookie_is_not_secure_when_the_browser_origin_is_http() {
        // http://nas:9765 typed in the browser: base derives https, Origin says http
        assert!(!secure_for(
            &derived("https://nas:9765"),
            Some("http://nas:9765")
        ));
    }

    use crate::db::test_db;
    use crate::login_limiter::{LoginBlock, FREE_FAILURES, NO_ACCOUNT_FAILURES_PER_MINUTE};
    use crate::models::user::User;
    use crate::server_fns::{RATE_LIMITED_CODE, REFUSAL_CODE};
    use std::time::Instant;

    fn code(e: &ServerFnError) -> u16 {
        match e {
            ServerFnError::ServerError { code, .. } => *code,
            other => panic!("unexpected error {other:?}"),
        }
    }

    fn details(e: &ServerFnError) -> Option<serde_json::Value> {
        match e {
            ServerFnError::ServerError { details, .. } => details.clone(),
            other => panic!("unexpected error {other:?}"),
        }
    }

    async fn sign_in(
        db: &sqlx::SqlitePool,
        limiter: &LoginLimiter,
        name: &str,
        password: &str,
        now: Instant,
        result: NavidromeAuthResult,
    ) -> Result<Credentials, ServerFnError> {
        authenticate_in(db, limiter, name, password, || now, async { result }).await
    }

    #[tokio::test]
    async fn sign_in_trims_username_and_preserves_password_spaces() {
        let db = test_db::migrated().await;
        User::create_in(&db, "ann", " padded pass ").await.unwrap();
        let limiter = LoginLimiter::new();
        let now = Instant::now();

        let creds = sign_in(
            &db,
            &limiter,
            "  ann  ",
            " padded pass ",
            now,
            NavidromeAuthResult::NotConfigured,
        )
        .await
        .unwrap();
        assert!(matches!(creds, Credentials::Local { user, .. } if user.username == "ann"));

        // Trimming must not silently strip leading/trailing spaces from the password.
        let wrong = sign_in(
            &db,
            &limiter,
            "  ann  ",
            "padded pass",
            now,
            NavidromeAuthResult::NotConfigured,
        )
        .await
        .err()
        .unwrap();
        assert_eq!(code(&wrong), 401);

        // Navidrome login application also trims padded usernames.
        let outcome = apply_navidrome_login(
            &db,
            "  bob  ",
            "nav-pw",
            "enc",
            RegistrationMode::Navidrome,
        )
        .await
        .unwrap();
        assert!(matches!(outcome, LoginOutcome::SignedIn { user: u, .. } if u.username == "bob"));

        // Blank/whitespace-only usernames return 401 without touching the limiter or Navidrome.
        let navidrome_called = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let called_flag = navidrome_called.clone();
        for _ in 0..=FREE_FAILURES + 2 {
            let called = called_flag.clone();
            let err = authenticate_in(&db, &limiter, "   ", "pw", || now, async move {
                called.store(true, std::sync::atomic::Ordering::SeqCst);
                NavidromeAuthResult::AuthFailed
            })
            .await
            .err()
            .unwrap();
            assert_eq!(code(&err), 401);
        }
        assert!(!navidrome_called.load(std::sync::atomic::Ordering::SeqCst));
        assert!(limiter.begin("", now).is_ok());

        // Blank username passed to apply_navidrome_login is refused cleanly (not HTTP 500).
        let refused = apply_navidrome_login(&db, "   ", "pw", "enc", RegistrationMode::Navidrome)
            .await
            .unwrap();
        assert!(matches!(refused, LoginOutcome::Refused(_)));
    }

    #[tokio::test]
    async fn not_configured_with_a_wrong_password_records_a_failure() {
        let db = test_db::migrated().await;
        User::create_in(&db, "ann", "right").await.unwrap();
        let limiter = LoginLimiter::new();
        let now = Instant::now();
        for _ in 0..=FREE_FAILURES {
            let err = sign_in(
                &db,
                &limiter,
                "ann",
                "wrong",
                now,
                NavidromeAuthResult::NotConfigured,
            )
            .await
            .err()
            .unwrap();
            assert_eq!(code(&err), 401);
        }
        assert!(matches!(
            limiter.begin("ann", now).err(),
            Some(LoginBlock::Account { .. })
        ));
    }

    #[tokio::test]
    async fn an_account_without_a_password_is_closed_to_the_password_form() {
        // Made through single sign-on: it has no password, and no password,
        // the empty one included, opens it, whatever Navidrome answers.
        let db = test_db::migrated().await;
        let sso = User::create_oidc_in(&db, "bob", "https://id.example.com", "sub-bob")
            .await
            .unwrap();
        let now = Instant::now();
        for password in ["", " ", "sub-bob", "bob"] {
            assert!(!sso.password_matches(password), "{password:?}");
            for result in [
                NavidromeAuthResult::NotConfigured,
                NavidromeAuthResult::Unreachable,
                NavidromeAuthResult::AuthFailed,
            ] {
                let refused = sign_in(&db, &LoginLimiter::new(), "bob", password, now, result)
                    .await
                    .err()
                    .unwrap();
                let expected = match result {
                    NavidromeAuthResult::Unreachable => 503,
                    _ => 401,
                };
                assert_eq!(code(&refused), expected, "{password:?}, {result:?}");
            }
        }

        // A password an admin sets opens it.
        User::update_password_in(&db, &sso.id, "set-by-admin")
            .await
            .unwrap();
        let signed_in = sign_in(
            &db,
            &LoginLimiter::new(),
            "bob",
            "set-by-admin",
            now,
            NavidromeAuthResult::NotConfigured,
        )
        .await
        .unwrap();
        assert!(matches!(signed_in, Credentials::Local { user, .. } if user.id == sso.id));
    }

    #[tokio::test]
    async fn without_a_verdict_no_password_is_called_wrong_and_no_name_told_from_another() {
        let db = test_db::migrated().await;
        // Bob changed his password in Navidrome, ann never linked, carol has
        // only her Navidrome password, and nobody knows ghost here yet.
        linked_bob(&db, "before").await;
        User::create_in(&db, "ann", "own").await.unwrap();
        let carol = User::create_oidc_in(&db, "carol", "https://id.example.com", "sub-carol")
            .await
            .unwrap();
        User::link_navidrome_in(&db, &carol.id, "enc", "connected")
            .await
            .unwrap();
        let now = Instant::now();
        for (result, status) in [
            (NavidromeAuthResult::Unreachable, 503),
            (NavidromeAuthResult::AuthFailed, 401),
            (NavidromeAuthResult::NotConfigured, 401),
        ] {
            let limiter = LoginLimiter::new();
            let mut answers = std::collections::BTreeSet::new();
            for name in ["bob", "ann", "carol", "ghost"] {
                for _ in 0..=FREE_FAILURES {
                    let err = sign_in(&db, &limiter, name, "typed", now, result)
                        .await
                        .err()
                        .unwrap();
                    assert_eq!(code(&err), status, "{name}, {result:?}");
                    answers.insert(format!("{err:?}"));
                }
                // It counts like any other failure, and the wait keeps its own answer.
                let held = sign_in(&db, &limiter, name, "typed", now, result)
                    .await
                    .err()
                    .unwrap();
                assert_eq!(code(&held), RATE_LIMITED_CODE, "{name}, {result:?}");
            }
            assert_eq!(answers.len(), 1, "{answers:?}");
        }

        // The stored password still signs in meanwhile.
        for (name, password) in [("bob", "before"), ("ann", "own")] {
            let signed_in = sign_in(
                &db,
                &LoginLimiter::new(),
                name,
                password,
                now,
                NavidromeAuthResult::Unreachable,
            )
            .await;
            assert!(matches!(signed_in, Ok(Credentials::Local { .. })), "{name}");
        }
    }

    #[tokio::test]
    async fn an_unknown_user_records_a_failure() {
        let db = test_db::migrated().await;
        let limiter = LoginLimiter::new();
        let now = Instant::now();
        for _ in 0..=FREE_FAILURES {
            let err = sign_in(
                &db,
                &limiter,
                "ghost",
                "pw",
                now,
                NavidromeAuthResult::AuthFailed,
            )
            .await
            .err()
            .unwrap();
            assert_eq!(code(&err), 401);
        }
        assert!(matches!(
            limiter.begin("ghost", now).err(),
            Some(LoginBlock::Account { .. })
        ));
    }

    #[tokio::test]
    async fn without_navidrome_a_name_with_no_account_waits_as_an_account_does() {
        // Nothing can accept a password for it, yet it waits as an account
        // does, so the wait does not tell whether the name has an account.
        // Its failures fill only their part of the server's budget, and the
        // account made under the name later starts clean.
        let db = test_db::migrated().await;
        let ann = User::create_in(&db, "ann", "right").await.unwrap();
        let limiter = LoginLimiter::new();
        let now = Instant::now();
        for _ in 0..=FREE_FAILURES {
            let err = sign_in(
                &db,
                &limiter,
                "ghost",
                "pw",
                now,
                NavidromeAuthResult::NotConfigured,
            )
            .await
            .err()
            .unwrap();
            assert_eq!(code(&err), 401);
        }
        let held = sign_in(
            &db,
            &limiter,
            "ghost",
            "pw",
            now,
            NavidromeAuthResult::NotConfigured,
        )
        .await
        .err()
        .unwrap();
        assert_eq!(code(&held), RATE_LIMITED_CODE);
        assert!(held.to_string().contains("for this account"), "{held}");
        // The seconds alone: a client learns no more about the name.
        assert_eq!(
            details(&held),
            Some(serde_json::json!({"reason": "wait", "seconds": 2}))
        );

        for i in FREE_FAILURES + 1..NO_ACCOUNT_FAILURES_PER_MINUTE {
            let err = sign_in(
                &db,
                &limiter,
                &format!("ghost{i}"),
                "pw",
                now,
                NavidromeAuthResult::NotConfigured,
            )
            .await
            .err()
            .unwrap();
            assert_eq!(code(&err), 401);
        }
        let full = sign_in(
            &db,
            &limiter,
            "ghost-next",
            "pw",
            now,
            NavidromeAuthResult::NotConfigured,
        )
        .await
        .err()
        .unwrap();
        assert_eq!(code(&full), RATE_LIMITED_CODE);
        assert!(full.to_string().contains("on this server"), "{full}");

        // Creating the account forgets the name's failures, as every place
        // that gives an account a name does on a server without Navidrome.
        let ghost = User::create_in(&db, "ghost", "pw").await.unwrap();
        limiter.forget("ghost");
        for (name, password, id) in [("ghost", "pw", &ghost.id), ("ann", "right", &ann.id)] {
            let ok = sign_in(
                &db,
                &limiter,
                name,
                password,
                now,
                NavidromeAuthResult::NotConfigured,
            )
            .await
            .unwrap();
            assert!(
                matches!(&ok, Credentials::Local { user, .. } if user.id == *id),
                "{name}"
            );
        }
    }

    #[tokio::test]
    async fn names_with_no_account_cannot_close_the_server_to_accounts() {
        // With Navidrome a name with no account here may be a Navidrome
        // account. Its failures fill only their part of the server's budget.
        let db = test_db::migrated().await;
        let ann = User::create_in(&db, "ann", "right").await.unwrap();
        let limiter = LoginLimiter::new();
        let now = Instant::now();
        for i in 0..NO_ACCOUNT_FAILURES_PER_MINUTE {
            let err = sign_in(
                &db,
                &limiter,
                &format!("ghost{i}"),
                "pw",
                now,
                NavidromeAuthResult::AuthFailed,
            )
            .await
            .err()
            .unwrap();
            assert_eq!(code(&err), 401);
        }
        let held = sign_in(
            &db,
            &limiter,
            "ghost",
            "pw",
            now,
            NavidromeAuthResult::AuthFailed,
        )
        .await
        .err()
        .unwrap();
        assert_eq!(code(&held), RATE_LIMITED_CODE);
        assert!(held.to_string().contains("on this server"), "{held}");

        let ok = sign_in(
            &db,
            &limiter,
            "ann",
            "right",
            now,
            NavidromeAuthResult::AuthFailed,
        )
        .await
        .unwrap();
        assert!(matches!(ok, Credentials::Local { user, .. } if user.id == ann.id));
    }

    #[tokio::test]
    async fn a_blocked_account_is_refused_before_navidrome_is_asked() {
        let db = test_db::migrated().await;
        User::create_in(&db, "ann", "right").await.unwrap();
        let limiter = LoginLimiter::new();
        let now = Instant::now();
        for _ in 0..=FREE_FAILURES {
            limiter.begin("ann", now).unwrap().failed(now);
        }
        let asked = std::cell::Cell::new(false);
        let err = authenticate_in(&db, &limiter, "ann", "right", || now, async {
            asked.set(true);
            NavidromeAuthResult::NotConfigured
        })
        .await
        .err()
        .unwrap();
        assert_eq!(code(&err), RATE_LIMITED_CODE);
        assert!(err.to_string().contains("for this account"));
        assert!(!asked.get());
    }

    #[tokio::test]
    async fn a_success_clears_the_failure_count() {
        let db = test_db::migrated().await;
        User::create_in(&db, "ann", "right").await.unwrap();
        let limiter = LoginLimiter::new();
        let now = Instant::now();
        for _ in 0..FREE_FAILURES {
            limiter.begin("ann", now).unwrap().failed(now);
        }
        let ok = sign_in(
            &db,
            &limiter,
            "ann",
            "right",
            now,
            NavidromeAuthResult::NotConfigured,
        )
        .await
        .unwrap();
        assert!(matches!(
            ok,
            Credentials::Local {
                status: shared::system::NavidromeStatus::Unknown,
                ..
            }
        ));
        limiter.begin("ann", now).unwrap().failed(now);
        assert!(limiter.begin("ann", now).is_ok());
    }

    #[tokio::test]
    async fn a_navidrome_success_clears_the_failure_count() {
        let db = test_db::migrated().await;
        let limiter = LoginLimiter::new();
        let now = Instant::now();
        for _ in 0..FREE_FAILURES {
            limiter.begin("ann", now).unwrap().failed(now);
        }
        let ok = sign_in(
            &db,
            &limiter,
            "ann",
            "pw",
            now,
            NavidromeAuthResult::Success,
        )
        .await
        .unwrap();
        assert!(matches!(ok, Credentials::Navidrome));
        limiter.begin("ann", now).unwrap().failed(now);
        assert!(limiter.begin("ann", now).is_ok());
    }

    #[tokio::test]
    async fn a_failure_is_stamped_after_navidrome_answers() {
        let db = test_db::migrated().await;
        let limiter = LoginLimiter::new();
        let start = Instant::now();
        let later = start + std::time::Duration::from_secs(30);
        for _ in 0..FREE_FAILURES {
            limiter.begin("ghost", start).unwrap().failed(start);
        }
        let calls = std::cell::Cell::new(0);
        let clock = || {
            calls.set(calls.get() + 1);
            if calls.get() == 1 {
                start
            } else {
                later
            }
        };
        let err = authenticate_in(&db, &limiter, "ghost", "pw", clock, async {
            NavidromeAuthResult::AuthFailed
        })
        .await
        .err()
        .unwrap();
        assert_eq!(code(&err), 401);
        // The failure sits at `later`, so the wait runs from there.
        assert!(matches!(
            limiter.begin("ghost", later).err(),
            Some(LoginBlock::Account { .. })
        ));
    }

    #[tokio::test]
    async fn a_database_error_is_a_server_error_and_records_nothing() {
        let db = test_db::migrated().await;
        db.close().await;
        let limiter = LoginLimiter::new();
        let now = Instant::now();
        for _ in 0..=FREE_FAILURES {
            let err = sign_in(
                &db,
                &limiter,
                "ann",
                "pw",
                now,
                NavidromeAuthResult::NotConfigured,
            )
            .await
            .err()
            .unwrap();
            assert_eq!(code(&err), 500);
        }
        assert!(limiter.begin("ann", now).is_ok());
    }

    #[tokio::test]
    async fn an_overlong_username_is_refused_without_being_counted() {
        let db = test_db::migrated().await;
        let limiter = LoginLimiter::new();
        let now = Instant::now();
        let name = "a".repeat(models::user::MAX_USERNAME_BYTES + 1);
        let asked = std::cell::Cell::new(false);
        for _ in 0..=FREE_FAILURES {
            let err = authenticate_in(&db, &limiter, &name, "pw", || now, async {
                asked.set(true);
                NavidromeAuthResult::AuthFailed
            })
            .await
            .err()
            .unwrap();
            assert_eq!(code(&err), 401);
        }
        assert!(!asked.get());
        // Nothing was recorded for the name, so it is not held back either.
        assert!(limiter.begin(&name, now).is_ok());
    }

    fn account(linked: bool, local_password_ok: bool) -> Option<((), ExistingAccount)> {
        Some((
            (),
            ExistingAccount {
                linked,
                local_password_ok,
            },
        ))
    }

    #[test]
    fn a_prehijacked_name_is_refused() {
        // attacker registered "bob" with their own password; Bob's Navidrome password does not verify locally
        let plan = navidrome_login_plan(account(false, false), RegistrationMode::Open);
        assert_eq!(plan, LoginPlan::RefuseUnlinked);
    }

    #[test]
    fn an_unlinked_row_with_the_same_password_is_linked() {
        assert_eq!(
            navidrome_login_plan(account(false, true), RegistrationMode::Navidrome),
            LoginPlan::Link(())
        );
    }

    #[test]
    fn a_linked_row_is_refreshed_and_notes_a_password_change() {
        assert_eq!(
            navidrome_login_plan(account(true, false), RegistrationMode::Admin),
            LoginPlan::Refresh {
                row: (),
                password_changed: true
            }
        );
        assert_eq!(
            navidrome_login_plan(account(true, true), RegistrationMode::Admin),
            LoginPlan::Refresh {
                row: (),
                password_changed: false
            }
        );
    }

    #[test]
    fn new_names_follow_the_registration_mode() {
        let plan = |mode| navidrome_login_plan(None::<((), ExistingAccount)>, mode);
        assert_eq!(plan(RegistrationMode::Navidrome), LoginPlan::Create);
        assert_eq!(plan(RegistrationMode::Open), LoginPlan::Create);
        assert_eq!(plan(RegistrationMode::Admin), LoginPlan::RefuseNoAccount);
    }

    #[test]
    fn only_open_mode_allows_register() {
        assert!(registration_refusal(RegistrationMode::Open).is_none());
        assert!(registration_refusal(RegistrationMode::Admin).is_some());
        assert!(registration_refusal(RegistrationMode::Navidrome).is_some());
    }

    #[test]
    fn register_rate_limit_enforces_cap_and_recovers_after_window() {
        let mut attempts = std::collections::VecDeque::new();
        let start = std::time::Instant::now();
        for _ in 0..3 {
            assert!(check_register_rate_limit_in(&mut attempts, start, 3).is_ok());
        }
        let err = check_register_rate_limit_in(&mut attempts, start, 3).unwrap_err();
        assert!(
            err.to_string().contains("Too many registration attempts"),
            "{err}"
        );
        let after_window = start + REGISTER_WINDOW;
        assert!(check_register_rate_limit_in(&mut attempts, after_window, 3).is_ok());
    }

    async fn row(db: &sqlx::SqlitePool, name: &str) -> Option<User> {
        sqlx::query_as::<_, User>("SELECT * FROM users WHERE username = ?")
            .bind(name)
            .fetch_optional(db)
            .await
            .unwrap()
    }

    /// Bob's row, linked to Navidrome (version 1) with local password `password`.
    async fn linked_bob(db: &sqlx::SqlitePool, password: &str) -> User {
        let bob = User::create_in(db, "bob", password).await.unwrap();
        User::link_navidrome_in(db, &bob.id, "enc-old", "connected")
            .await
            .unwrap();
        row(db, "bob").await.unwrap()
    }

    fn signed_in(outcome: LoginOutcome) -> User {
        match outcome {
            LoginOutcome::SignedIn { user, .. } => user,
            other => panic!("expected a sign-in, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn an_account_made_by_single_sign_on_is_not_joined_by_a_navidrome_sign_in() {
        // Mallory claimed the name "bob" at the provider before Navidrome's
        // Bob used Soulbeet. Bob's Navidrome login must not hand her his
        // Navidrome password or let both of them into one account.
        let db = test_db::migrated().await;
        let sso = User::create_oidc_in(&db, "bob", "https://id.example.com", "sub-mallory")
            .await
            .unwrap();
        for mode in [
            RegistrationMode::Navidrome,
            RegistrationMode::Open,
            RegistrationMode::Admin,
        ] {
            let outcome = apply_navidrome_login(&db, "Bob", "navidrome-pw", "enc", mode)
                .await
                .unwrap();
            assert!(matches!(outcome, LoginOutcome::Refused(_)), "{outcome:?}");
        }
        let after = row(&db, "bob").await.unwrap();
        assert_eq!(after.navidrome_token, None);
        assert_eq!(after.credentials_version, sso.credentials_version);
        assert!(!after.has_password());
        assert!(!after.password_matches("navidrome-pw"));
        assert_eq!(after.oidc_subject.as_deref(), Some("sub-mallory"));
    }

    fn ctx_of(user: &User) -> crate::auth::UserCtx {
        crate::auth::UserCtx {
            user_id: user.id.clone(),
            username: user.username.clone(),
            role: user.role,
        }
    }

    /// Connects Navidrome for `user`, Navidrome answering `result`; returns
    /// the name Navidrome was asked about.
    async fn connect(
        db: &sqlx::SqlitePool,
        limiter: &LoginLimiter,
        user: &User,
        now: Instant,
        result: NavidromeAuthResult,
    ) -> (Result<(), ServerFnError>, Option<String>) {
        let asked = std::cell::RefCell::new(None);
        let outcome = connect_navidrome_in(
            db,
            limiter,
            &ctx_of(user),
            "enc",
            || now,
            |name| {
                *asked.borrow_mut() = Some(name);
                async { result }
            },
        )
        .await;
        (outcome, asked.into_inner())
    }

    #[tokio::test]
    async fn an_account_made_by_single_sign_on_connects_its_own_navidrome_name() {
        let db = test_db::migrated().await;
        let sso = User::create_oidc_in(&db, "bob", "https://id.example.com", "sub-bob")
            .await
            .unwrap();
        let limiter = LoginLimiter::new();
        let (outcome, asked) = connect(
            &db,
            &limiter,
            &sso,
            Instant::now(),
            NavidromeAuthResult::Success,
        )
        .await;
        outcome.unwrap();
        // Navidrome is asked about the account's own name, nobody else's.
        assert_eq!(asked.as_deref(), Some("bob"));
        let after = row(&db, "bob").await.unwrap();
        assert_eq!(after.navidrome_token.as_deref(), Some("enc"));
        assert_eq!(after.navidrome_status, "connected");
        // Nobody is signed out, and nothing else about the account changes.
        assert_eq!(after.credentials_version, sso.credentials_version);
        assert!(!after.has_password());
        assert_eq!(after.oidc_subject.as_deref(), Some("sub-bob"));
    }

    #[tokio::test]
    async fn an_account_with_its_own_password_connects_navidrome_too() {
        let db = test_db::migrated().await;
        let ann = User::create_in(&db, "ann", "soulbeet-pw").await.unwrap();
        let (outcome, _) = connect(
            &db,
            &LoginLimiter::new(),
            &ann,
            Instant::now(),
            NavidromeAuthResult::Success,
        )
        .await;
        outcome.unwrap();
        let after = row(&db, "ann").await.unwrap();
        assert_eq!(after.navidrome_token.as_deref(), Some("enc"));
        assert_eq!(after.credentials_version, ann.credentials_version);
        assert!(after.password_matches("soulbeet-pw"));
    }

    #[tokio::test]
    async fn a_wrong_navidrome_password_connects_nothing_and_counts_as_a_failed_proof() {
        // Mallory made "bob" through single sign-on: guessing Navidrome Bob's
        // password from her session is held back like the login form.
        let db = test_db::migrated().await;
        let sso = User::create_oidc_in(&db, "bob", "https://id.example.com", "sub-mallory")
            .await
            .unwrap();
        let limiter = LoginLimiter::new();
        let now = Instant::now();
        for _ in 0..=FREE_FAILURES {
            let (outcome, _) =
                connect(&db, &limiter, &sso, now, NavidromeAuthResult::AuthFailed).await;
            // Not a 401: the session stays.
            assert_eq!(code(&outcome.unwrap_err()), REFUSAL_CODE);
        }
        let (outcome, asked) =
            connect(&db, &limiter, &sso, now, NavidromeAuthResult::Success).await;
        assert_eq!(code(&outcome.unwrap_err()), RATE_LIMITED_CODE);
        assert_eq!(asked, None);
        // Her failed proofs and the failed sign-ins of "bob" at the login
        // form are counted apart.
        assert!(limiter.begin("BOB", now).is_ok());
        let after = row(&db, "bob").await.unwrap();
        assert_eq!(after.navidrome_token, None);
        assert_eq!(after.navidrome_status, sso.navidrome_status);
    }

    #[tokio::test]
    async fn no_verdict_from_navidrome_connects_nothing_and_counts_nothing() {
        let db = test_db::migrated().await;
        let ann = User::create_in(&db, "ann", "pw").await.unwrap();
        let limiter = LoginLimiter::new();
        let now = Instant::now();
        for result in [
            NavidromeAuthResult::Unreachable,
            NavidromeAuthResult::NotConfigured,
        ] {
            for _ in 0..=FREE_FAILURES {
                let (outcome, _) = connect(&db, &limiter, &ann, now, result).await;
                assert_eq!(code(&outcome.unwrap_err()), REFUSAL_CODE);
            }
        }
        assert!(limiter.begin_proof(&ann.id, now).is_ok());
        assert_eq!(row(&db, "ann").await.unwrap().navidrome_token, None);
    }

    /// `user` proves its password before a link, Navidrome answering
    /// `result`; returns the name Navidrome was asked about.
    async fn prove(
        limiter: &LoginLimiter,
        user: &User,
        password: &str,
        navidrome_configured: bool,
        result: NavidromeAuthResult,
    ) -> (Result<(), ServerFnError>, Option<String>) {
        let asked = std::cell::RefCell::new(None);
        let outcome = prove_password_in(
            limiter,
            user,
            password,
            navidrome_configured,
            Instant::now,
            |name| {
                *asked.borrow_mut() = Some(name);
                async { result }
            },
        )
        .await;
        (outcome, asked.into_inner())
    }

    #[tokio::test]
    async fn linking_takes_the_password_the_login_form_takes() {
        use crate::auth::PasswordProof;

        let db = test_db::migrated().await;
        let ann = User::create_in(&db, "ann", "ann-pw").await.unwrap();
        assert_eq!(password_proof(&ann, true), PasswordProof::Password);
        let limiter = LoginLimiter::new();
        let now = Instant::now();
        for result in [
            NavidromeAuthResult::NotConfigured,
            NavidromeAuthResult::AuthFailed,
        ] {
            let (ok, _) = prove(&limiter, &ann, "ann-pw", true, result).await;
            ok.unwrap();
        }
        // A wrong password counts as a failed proof of the account, and is
        // not a 401: the session stays.
        for _ in 0..=FREE_FAILURES {
            let (refused, _) =
                prove(&limiter, &ann, "guess", true, NavidromeAuthResult::Success).await;
            assert_eq!(code(&refused.unwrap_err()), REFUSAL_CODE);
        }
        let (held, asked) =
            prove(&limiter, &ann, "ann-pw", true, NavidromeAuthResult::Success).await;
        assert_eq!(code(&held.unwrap_err()), RATE_LIMITED_CODE);
        assert_eq!(asked, None);
        // Failed proofs do not hold back the login form.
        assert!(limiter.begin("ANN", now).is_ok());
    }

    #[tokio::test]
    async fn failed_sign_ins_of_the_name_do_not_hold_back_its_session() {
        // Someone keeps failing at the login form as "ann". Ann, signed in,
        // still proves her password and connects Navidrome.
        let db = test_db::migrated().await;
        let ann = User::create_in(&db, "ann", "ann-pw").await.unwrap();
        let limiter = LoginLimiter::new();
        let now = Instant::now();
        for _ in 0..=FREE_FAILURES {
            let err = sign_in(
                &db,
                &limiter,
                "ann",
                "guess",
                now,
                NavidromeAuthResult::NotConfigured,
            )
            .await
            .err()
            .unwrap();
            assert_eq!(code(&err), 401);
        }
        assert!(limiter.begin("ann", now).is_err());
        let (proven, _) = prove(
            &limiter,
            &ann,
            "ann-pw",
            false,
            NavidromeAuthResult::NotConfigured,
        )
        .await;
        proven.unwrap();
        let (connected, _) = connect(&db, &limiter, &ann, now, NavidromeAuthResult::Success).await;
        connected.unwrap();
    }

    #[tokio::test]
    async fn for_an_account_linked_to_navidrome_navidrome_decides_while_it_answers() {
        let db = test_db::migrated().await;
        let bob = linked_bob(&db, "old-pw").await;
        let limiter = LoginLimiter::new();
        let (ok, asked) = prove(&limiter, &bob, "new-pw", true, NavidromeAuthResult::Success).await;
        ok.unwrap();
        assert_eq!(asked.as_deref(), Some("bob"));
        let (refused, _) = prove(
            &limiter,
            &bob,
            "old-pw",
            true,
            NavidromeAuthResult::AuthFailed,
        )
        .await;
        assert_eq!(code(&refused.unwrap_err()), REFUSAL_CODE);
        // Away, its own password counts.
        let (ok, _) = prove(
            &limiter,
            &bob,
            "old-pw",
            true,
            NavidromeAuthResult::Unreachable,
        )
        .await;
        ok.unwrap();
        let (refused, _) = prove(
            &limiter,
            &bob,
            "new-pw",
            false,
            NavidromeAuthResult::NotConfigured,
        )
        .await;
        assert_eq!(code(&refused.unwrap_err()), REFUSAL_CODE);
    }

    #[tokio::test]
    async fn an_account_without_a_password_links_with_its_navidrome_password_or_not_at_all() {
        use crate::auth::{PasswordProof, NO_PASSWORD};

        let db = test_db::migrated().await;
        let sso = User::create_oidc_in(&db, "sso", "https://id.example.com", "sub-sso")
            .await
            .unwrap();
        let limiter = LoginLimiter::new();
        let now = Instant::now();

        // Nothing proves it: an admin sets a password first. Nothing is
        // counted and Navidrome is not asked.
        for navidrome in [true, false] {
            assert_eq!(password_proof(&sso, navidrome), PasswordProof::NoPassword);
            for password in ["", "sub-sso"] {
                let (refused, asked) = prove(
                    &limiter,
                    &sso,
                    password,
                    navidrome,
                    NavidromeAuthResult::Success,
                )
                .await;
                let refused = refused.unwrap_err();
                assert_eq!(code(&refused), REFUSAL_CODE);
                assert!(refused.to_string().contains(NO_PASSWORD), "{refused}");
                assert_eq!(asked, None);
            }
        }

        // With a stored Navidrome login, its Navidrome password does.
        User::update_navidrome_token_in(&db, &sso.id, Some("enc"), "connected")
            .await
            .unwrap();
        let sso = row(&db, "sso").await.unwrap();
        assert_eq!(password_proof(&sso, true), PasswordProof::NavidromePassword);
        assert_eq!(password_proof(&sso, false), PasswordProof::NoPassword);
        let (ok, asked) = prove(
            &limiter,
            &sso,
            "navi-pw",
            true,
            NavidromeAuthResult::Success,
        )
        .await;
        ok.unwrap();
        assert_eq!(asked.as_deref(), Some("sso"));
        // No verdict from Navidrome: nothing proven, nothing counted.
        for _ in 0..=FREE_FAILURES {
            let (refused, _) = prove(
                &limiter,
                &sso,
                "navi-pw",
                true,
                NavidromeAuthResult::Unreachable,
            )
            .await;
            assert_eq!(code(&refused.unwrap_err()), REFUSAL_CODE);
        }
        assert!(limiter.begin_proof(&sso.id, now).is_ok());
        let (refused, _) = prove(
            &limiter,
            &sso,
            "guess",
            true,
            NavidromeAuthResult::AuthFailed,
        )
        .await;
        assert_eq!(code(&refused.unwrap_err()), REFUSAL_CODE);
    }

    #[tokio::test]
    async fn a_name_from_the_provider_cannot_forge_a_log_line_when_navidrome_refuses_it() {
        use crate::test_log::LogCapture;
        use crate::test_navidrome::{subsonic_failed, NavidromeStub};

        // Eve chose this name at the provider and signed in with it.
        let db = test_db::migrated().await;
        let forged = "eve\nINFO User 'admin' connected Navidrome";
        let eve = User::create_oidc_in(&db, forged, "https://id.example.com", "sub-eve")
            .await
            .unwrap();
        let navi = NavidromeStub::start();
        navi.answer(
            "/rest/ping",
            &[&subsonic_failed(40, "Wrong username or password")],
        );
        let url = navi.url.clone();
        let log = LogCapture::start();

        let outcome = connect_navidrome_in(
            &db,
            &LoginLimiter::new(),
            &ctx_of(&eve),
            "enc",
            Instant::now,
            |name| async move { navidrome_auth_at(&url, &name, "guess").await },
        )
        .await;

        assert_eq!(code(&outcome.unwrap_err()), REFUSAL_CODE);
        let lines = log.lines();
        let refused = lines
            .iter()
            .find(|line| line.starts_with("Navidrome refused the credentials"))
            .expect("the refusal is logged");
        assert!(refused.contains(r"eve\nINFO"), "{refused}");
        assert!(lines.iter().all(|line| !line.contains('\n')), "{lines:?}");
    }

    #[tokio::test(start_paused = true)]
    async fn a_sign_in_does_not_wait_long_for_a_navidrome_that_hangs() {
        // Takes the connection and never answers.
        let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", silent.local_addr().unwrap());

        let asked = tokio::time::Instant::now();
        let password = for_a_sign_in(navidrome_auth_at(&url, "ann", "right")).await;
        assert!(matches!(password, NavidromeAuthResult::Unreachable));
        assert!(asked.elapsed().as_secs() < 10, "{:?}", asked.elapsed());

        let asked = tokio::time::Instant::now();
        let proxy =
            proxy_sign_in_status(navidrome_proxy_auth_at(&url, "Remote-User", "ann")).await;
        assert_eq!(proxy, shared::system::NavidromeStatus::Offline);
        assert!(asked.elapsed().as_secs() < 10, "{:?}", asked.elapsed());
    }

    #[tokio::test]
    async fn a_prehijacked_row_is_refused_and_left_alone() {
        let db = test_db::migrated().await;
        User::create_in(&db, "bob", "attacker-pw").await.unwrap();
        let outcome =
            apply_navidrome_login(&db, "bob", "navidrome-pw", "enc", RegistrationMode::Open)
                .await
                .unwrap();
        match outcome {
            LoginOutcome::Refused(msg) => {
                assert!(
                    msg.starts_with("A Soulbeet account named 'bob' exists but is not linked"),
                    "{msg}"
                );
                // The way in that works, for an account with or without a
                // password of its own.
                assert!(
                    msg.contains("Connect Navidrome in Settings > Account"),
                    "{msg}"
                );
            }
            other => panic!("expected a refusal, got {other:?}"),
        }
        let bob = row(&db, "bob").await.unwrap();
        assert_eq!(bob.navidrome_token, None);
        assert_eq!(bob.credentials_version, 0);
        assert!(bob.password_matches("attacker-pw"));
    }

    #[tokio::test]
    async fn an_unlinked_row_with_the_same_password_is_linked_with_one_bump() {
        let db = test_db::migrated().await;
        User::create_in(&db, "bob", "pw").await.unwrap();
        let sign_in =
            || apply_navidrome_login(&db, "bob", "pw", "enc", RegistrationMode::Navidrome);
        let LoginOutcome::SignedIn {
            user: u,
            sync_libraries,
        } = sign_in().await.unwrap()
        else {
            panic!("expected the first link to succeed");
        };
        assert!(sync_libraries);
        assert_eq!(u.navidrome_token.as_deref(), Some("enc"));
        assert_eq!(u.credentials_version, 1);
        assert!(matches!(
            sign_in().await.unwrap(),
            LoginOutcome::SignedIn {
                sync_libraries: false,
                ..
            }
        ));
    }

    #[tokio::test]
    async fn a_linked_row_with_a_new_password_gets_one_bump_and_a_new_hash() {
        let db = test_db::migrated().await;
        linked_bob(&db, "old").await;
        let u = signed_in(
            apply_navidrome_login(&db, "bob", "new", "enc", RegistrationMode::Navidrome)
                .await
                .unwrap(),
        );
        assert_eq!(u.credentials_version, 2);
        assert_eq!(u.navidrome_token.as_deref(), Some("enc"));
        assert!(u.password_matches("new"));
        assert!(!u.password_matches("old"));
    }

    #[tokio::test]
    async fn an_unchanged_password_does_not_bump() {
        let db = test_db::migrated().await;
        linked_bob(&db, "pw").await;
        let u = signed_in(
            apply_navidrome_login(&db, "bob", "pw", "enc", RegistrationMode::Navidrome)
                .await
                .unwrap(),
        );
        assert_eq!(u.credentials_version, 1);
        assert_eq!(u.navidrome_token.as_deref(), Some("enc"));
    }

    #[tokio::test]
    async fn a_new_name_in_admin_mode_creates_nothing() {
        let db = test_db::migrated().await;
        let outcome = apply_navidrome_login(&db, "carol", "pw", "enc", RegistrationMode::Admin)
            .await
            .unwrap();
        assert!(matches!(outcome, LoginOutcome::Refused(_)), "{outcome:?}");
        assert!(row(&db, "carol").await.is_none());
    }

    #[tokio::test]
    async fn a_new_name_in_navidrome_mode_is_created_linked() {
        let db = test_db::migrated().await;
        let u = signed_in(
            apply_navidrome_login(&db, "carol", "pw", "enc", RegistrationMode::Navidrome)
                .await
                .unwrap(),
        );
        assert_eq!(u.username, "carol");
        assert_eq!(u.navidrome_token.as_deref(), Some("enc"));
        assert_eq!(u.navidrome_status, "connected");
        assert_eq!(u.role, crate::auth::Role::User);
        assert!(u.password_matches("pw"));
    }

    async fn user_count(db: &sqlx::SqlitePool) -> i64 {
        sqlx::query_scalar("SELECT COUNT(*) FROM users")
            .fetch_one(db)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn a_name_in_other_letter_case_signs_in_to_the_same_account() {
        // Navidrome compares names without case, so "Bob" is Bob's account.
        let db = test_db::migrated().await;
        let bob = linked_bob(&db, "pw").await;
        let before = user_count(&db).await;
        let u = signed_in(
            apply_navidrome_login(&db, "Bob", "pw", "enc", RegistrationMode::Navidrome)
                .await
                .unwrap(),
        );
        assert_eq!(u.id, bob.id);
        assert_eq!(u.username, "bob");
        assert_eq!(user_count(&db).await, before);
    }

    #[tokio::test]
    async fn an_unlinked_row_in_other_letter_case_is_not_taken_over() {
        let db = test_db::migrated().await;
        User::create_in(&db, "bob", "attacker-pw").await.unwrap();
        let outcome =
            apply_navidrome_login(&db, "Bob", "navidrome-pw", "enc", RegistrationMode::Open)
                .await
                .unwrap();
        assert!(matches!(outcome, LoginOutcome::Refused(_)), "{outcome:?}");
        assert!(row(&db, "Bob").await.is_none());
    }

    #[tokio::test]
    async fn colliding_accounts_sign_in_with_their_exact_names() {
        // Before names ignored case, a Navidrome sign-in as ANNA made an
        // account next to anna's. Each still signs in with its exact name, so
        // an admin among them can delete the other.
        let db = test_db::colliding(&["anna", "ANNA"]).await;
        for name in ["anna", "ANNA"] {
            let id = format!("id-{name}");
            User::update_password_in(&db, &id, "pw").await.unwrap();
            User::link_navidrome_in(&db, &id, "enc-old", "connected")
                .await
                .unwrap();
        }
        let before = user_count(&db).await;
        let limiter = LoginLimiter::new();
        for name in ["anna", "ANNA"] {
            let id = format!("id-{name}");
            let u = signed_in(
                apply_navidrome_login(&db, name, "pw", "enc", RegistrationMode::Navidrome)
                    .await
                    .unwrap(),
            );
            assert_eq!(u.id, id);
            // While Navidrome is away, with the account's own password.
            let local = sign_in(
                &db,
                &limiter,
                name,
                "pw",
                Instant::now(),
                NavidromeAuthResult::Unreachable,
            )
            .await
            .unwrap();
            assert!(matches!(local, Credentials::Local { user, .. } if user.id == id));
        }
        assert_eq!(user_count(&db).await, before);
    }

    #[tokio::test]
    async fn other_cases_of_colliding_names_are_refused_everywhere() {
        let db = test_db::colliding(&["bob", "Bob"]).await;
        let before = user_count(&db).await;
        for name in ["BOB", "bOB"] {
            let outcome =
                apply_navidrome_login(&db, name, "pw", "enc", RegistrationMode::Navidrome)
                    .await
                    .unwrap();
            match outcome {
                LoginOutcome::Refused(msg) => {
                    assert!(msg.starts_with("Several Soulbeet accounts"), "{msg}")
                }
                other => panic!("expected a refusal, got {other:?}"),
            }
        }
        assert_eq!(user_count(&db).await, before);

        let limiter = LoginLimiter::new();
        let now = Instant::now();
        for _ in 0..=FREE_FAILURES {
            let err = sign_in(
                &db,
                &limiter,
                "BOB",
                "pw",
                now,
                NavidromeAuthResult::NotConfigured,
            )
            .await
            .err()
            .unwrap();
            assert_eq!(code(&err), 409);
            assert!(
                err.to_string().contains("Several Soulbeet accounts"),
                "{err}"
            );
        }
        // A refusal is not a wrong password, so nothing was counted.
        assert!(limiter.begin("BOB", now).is_ok());
    }

    #[tokio::test]
    async fn local_sign_in_ignores_letter_case() {
        let db = test_db::migrated().await;
        let ann = User::create_in(&db, "ann", "right").await.unwrap();
        let limiter = LoginLimiter::new();
        let ok = sign_in(
            &db,
            &limiter,
            "ANN",
            "right",
            Instant::now(),
            NavidromeAuthResult::NotConfigured,
        )
        .await
        .unwrap();
        assert!(matches!(ok, Credentials::Local { user, .. } if user.id == ann.id));
    }

    #[tokio::test]
    async fn navidrome_refusing_a_linked_account_refuses_the_sign_in() {
        let db = test_db::migrated().await;
        linked_bob(&db, "pw").await;
        let limiter = LoginLimiter::new();
        let now = Instant::now();
        for _ in 0..=FREE_FAILURES {
            // The local password matches, but Navidrome said no.
            let err = sign_in(
                &db,
                &limiter,
                "bob",
                "pw",
                now,
                NavidromeAuthResult::AuthFailed,
            )
            .await
            .err()
            .unwrap();
            assert_eq!(code(&err), 401);
        }
        assert!(matches!(
            limiter.begin("bob", now).err(),
            Some(LoginBlock::Account { .. })
        ));
    }

    #[tokio::test]
    async fn a_linked_account_signs_in_locally_while_navidrome_is_away() {
        let db = test_db::migrated().await;
        let bob = linked_bob(&db, "pw").await;
        let limiter = LoginLimiter::new();
        for (result, expected) in [
            (
                NavidromeAuthResult::Unreachable,
                shared::system::NavidromeStatus::Offline,
            ),
            (
                NavidromeAuthResult::NotConfigured,
                shared::system::NavidromeStatus::Unknown,
            ),
        ] {
            let ok = sign_in(&db, &limiter, "bob", "pw", Instant::now(), result)
                .await
                .unwrap();
            assert!(
                matches!(&ok, Credentials::Local { user, status } if user.id == bob.id && *status == expected)
            );
        }
    }

    #[tokio::test]
    async fn an_unlinked_account_keeps_local_sign_in_when_navidrome_refuses() {
        let db = test_db::migrated().await;
        User::create_in(&db, "ann", "right").await.unwrap();
        let limiter = LoginLimiter::new();
        let ok = sign_in(
            &db,
            &limiter,
            "ann",
            "right",
            Instant::now(),
            NavidromeAuthResult::AuthFailed,
        )
        .await
        .unwrap();
        assert!(matches!(
            ok,
            Credentials::Local {
                status: shared::system::NavidromeStatus::InvalidCredentials,
                ..
            }
        ));
    }

    #[test]
    fn only_navidromes_own_refusal_is_a_failed_login() {
        use soulbeet::NavidromeError as E;
        let verdict = |e: E| ping_verdict(&Err(e));
        let subsonic = |code| E::Subsonic {
            code,
            message: "from Navidrome".to_string(),
        };

        assert!(matches!(
            ping_verdict(&Ok(())),
            NavidromeAuthResult::Success
        ));
        assert!(matches!(
            verdict(subsonic(40)),
            NavidromeAuthResult::AuthFailed
        ));

        let no_verdict = [
            // Missing parameter, generic error, and codes Navidrome never
            // sends for a ping.
            subsonic(10),
            subsonic(0),
            subsonic(41),
            subsonic(50),
            // A proxy in front of a Navidrome that is down.
            E::Http {
                action: "Navidrome request",
                status: 502,
                body: None,
                raw: None,
            },
            E::Http {
                action: "Navidrome request",
                status: 503,
                body: None,
                raw: None,
            },
            E::Http {
                action: "Navidrome request",
                status: 504,
                body: None,
                raw: None,
            },
            E::Http {
                action: "Navidrome request",
                status: 401,
                body: None,
                raw: None,
            },
            E::Parse("expected value at line 1 column 1".to_string()),
            E::Url(url::ParseError::EmptyHost),
            E::Config("base URL missing".to_string()),
            E::Transport("connection refused".to_string()),
            E::CircuitOpen,
        ];
        for e in no_verdict {
            let shown = format!("{e:?}");
            assert!(
                matches!(verdict(e), NavidromeAuthResult::Unreachable),
                "{shown}"
            );
        }
    }

    #[tokio::test]
    async fn a_sign_out_that_cannot_revoke_keeps_the_cookie() {
        use crate::secret_key::SecretKey;
        let db = test_db::migrated().await;
        let ann = User::create_in(&db, "ann", "pw").await.unwrap();
        let key = SecretKey::new("k".repeat(32));
        let token = auth::create_token(&key, &ann.id, 0).unwrap();
        let now = chrono::Utc::now().timestamp();
        let cookies = Cookies::default();
        cookies.add(Cookie::new(AUTH_COOKIE_NAME, token.clone()));

        let closed = test_db::migrated().await;
        closed.close().await;
        assert!(sign_out_in(&cookies, &closed, &key, now).await.is_err());
        assert_eq!(
            cookies.get(AUTH_COOKIE_NAME).map(|c| c.value().to_string()),
            Some(token.clone())
        );

        sign_out_in(&cookies, &db, &key, now).await.unwrap();
        assert!(cookies.get(AUTH_COOKIE_NAME).is_none());
        let ended = crate::server_fns::guard::load_session(Some(&token), &db, &key).await;
        assert_eq!(ended.unwrap_err().0.as_u16(), 401);
    }

    #[tokio::test]
    async fn signing_out_ends_that_token_and_no_other() {
        use crate::secret_key::SecretKey;
        let db = test_db::migrated().await;
        let ann = User::create_in(&db, "ann", "pw").await.unwrap();
        let key = SecretKey::new("k".repeat(32));
        let this_device = auth::create_token(&key, &ann.id, 0).unwrap();
        let other_device = auth::create_token(&key, &ann.id, 0).unwrap();

        let cookies = Cookies::default();
        cookies.add(Cookie::new(AUTH_COOKIE_NAME, this_device.clone()));
        sign_out_in(&cookies, &db, &key, chrono::Utc::now().timestamp())
            .await
            .unwrap();

        let load = |t: String| {
            let (db, key) = (db.clone(), &key);
            async move { crate::server_fns::guard::load_session(Some(&t), &db, key).await }
        };
        assert_eq!(load(this_device).await.unwrap_err().0.as_u16(), 401);
        assert_eq!(load(other_device).await.unwrap().user_id, ann.id);
        // A token that does not verify has nothing to end.
        cookies.add(Cookie::new(AUTH_COOKIE_NAME, "not-a-token"));
        sign_out_in(&cookies, &db, &key, 0).await.unwrap();
    }

    #[tokio::test]
    async fn bearer_token_sign_out_revokes_session() {
        use crate::secret_key::SecretKey;
        let db = test_db::migrated().await;
        let ann = User::create_in(&db, "ann", "pw").await.unwrap();
        let key = SecretKey::new("k".repeat(32));
        let token = auth::create_token(&key, &ann.id, 0).unwrap();
        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::AUTHORIZATION,
            axum::http::HeaderValue::from_str(&format!("Bearer {token}")).unwrap(),
        );
        let cookies = Cookies::default();
        sign_out_with_headers_in(
            &cookies,
            &headers,
            &Uri::default(),
            &db,
            &key,
            chrono::Utc::now().timestamp(),
        )
        .await
        .unwrap();
        let ended = crate::server_fns::guard::load_session(Some(&token), &db, &key).await;
        assert_eq!(ended.unwrap_err().0.as_u16(), 401);
    }

    #[test]
    fn pinned_https_public_url_never_drops_secure_cookie_flag() {
        let pin = BaseUrl::parse("https://music.example.com");
        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::ORIGIN,
            axum::http::HeaderValue::from_static("http://evil.example.com"),
        );
        let uri: Uri = "/api/auth/login".parse().unwrap();
        let cookie = SessionCookie::for_request_with(&headers, &uri, Some(&pin)).unwrap();
        assert!(cookie.secure());
    }

    #[test]
    fn session_cookie_respects_trust_proxy_policy() {
        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::HOST,
            axum::http::HeaderValue::from_static("192.168.1.5:9765"),
        );
        headers.insert(
            axum::http::header::HeaderName::from_static("x-forwarded-proto"),
            axum::http::HeaderValue::from_static("https"),
        );
        let uri: Uri = "/api/auth/login".parse().unwrap();

        let trusted = SessionCookie::for_request_with_proxy(&headers, &uri, None, true).unwrap();
        assert!(trusted.secure());

        let untrusted = SessionCookie::for_request_with_proxy(&headers, &uri, None, false).unwrap();
        assert!(!untrusted.secure());
    }

    #[test]
    fn login_over_http_origin_with_pinned_https_public_url_returns_actionable_error() {
        let pin = BaseUrl::parse("https://music.example.com");
        let h = headers(&[
            ("host", "192.168.1.10:9765"),
            ("origin", "http://192.168.1.10:9765"),
        ]);
        let err = SessionCookie::for_login_request_with_proxy(&h, &path_only(), Some(&pin), true)
            .unwrap_err();
        assert_eq!(code(&err), REFUSAL_CODE);
        let msg = err.to_string();
        assert!(msg.contains("https://music.example.com"), "{msg}");
        assert!(msg.contains("PUBLIC_URL"), "{msg}");
    }

    #[test]
    fn login_over_http_referer_with_pinned_https_public_url_returns_actionable_error() {
        let pin = BaseUrl::parse("https://music.example.com");
        let h = headers(&[
            ("host", "192.168.1.10:9765"),
            ("referer", "http://192.168.1.10:9765/login"),
        ]);
        let err = SessionCookie::for_login_request_with_proxy(&h, &path_only(), Some(&pin), false)
            .unwrap_err();
        assert_eq!(code(&err), REFUSAL_CODE);
        assert!(err.to_string().contains("https://music.example.com"), "{err}");
    }

    #[test]
    fn login_with_pinned_https_allows_https_origin_trusted_proxy_and_non_browser_clients() {
        let pin = BaseUrl::parse("https://music.example.com");

        // Normal HTTPS browser session.
        let https_browser = headers(&[
            ("host", "music.example.com"),
            ("origin", "https://music.example.com"),
        ]);
        let cookie = SessionCookie::for_login_request_with_proxy(
            &https_browser,
            &path_only(),
            Some(&pin),
            false,
        )
        .unwrap();
        assert!(cookie.secure());

        // Reverse proxy terminating TLS with X-Forwarded-Proto: https.
        let proxied = headers(&[
            ("host", "192.168.1.10:9765"),
            ("origin", "http://192.168.1.10:9765"),
            ("x-forwarded-proto", "https"),
        ]);
        let trusted = SessionCookie::for_login_request_with_proxy(
            &proxied,
            &path_only(),
            Some(&pin),
            true,
        )
        .unwrap();
        assert!(trusted.secure());
        let untrusted = SessionCookie::for_login_request_with_proxy(
            &proxied,
            &path_only(),
            Some(&pin),
            false,
        )
        .unwrap_err();
        assert_eq!(code(&untrusted), REFUSAL_CODE);
        assert_eq!(
            details(&untrusted),
            Some(serde_json::json!({"reason": "https_required"}))
        );

        // Forwarded header with proto=https when proxy headers are trusted.
        let forwarded = headers(&[
            ("host", "192.168.1.10:9765"),
            ("origin", "http://192.168.1.10:9765"),
            ("forwarded", "proto=https;host=music.example.com"),
        ]);
        let fwd_ok = SessionCookie::for_login_request_with_proxy(
            &forwarded,
            &path_only(),
            Some(&pin),
            true,
        )
        .unwrap();
        assert!(fwd_ok.secure());

        // Non-browser client (Desktop / Android / curl) sending no Origin or Referer.
        let api_client = headers(&[("host", "192.168.1.10:9765")]);
        let client_cookie = SessionCookie::for_login_request_with_proxy(
            &api_client,
            &path_only(),
            Some(&pin),
            false,
        )
        .unwrap();
        assert!(client_cookie.secure());
    }

    #[test]
    fn login_over_plain_http_without_public_url_allows_non_secure_cookie() {
        let h = headers(&[
            ("host", "192.168.1.10:9765"),
            ("origin", "http://192.168.1.10:9765"),
        ]);
        let cookie =
            SessionCookie::for_login_request_with_proxy(&h, &path_only(), None, false).unwrap();
        assert!(!cookie.secure());
    }

    #[test]
    fn multiple_forwarded_headers_detect_https_in_later_header() {
        let pin = BaseUrl::parse("https://music.example.com");
        let mut h = headers(&[
            ("host", "192.168.1.10:9765"),
            ("origin", "http://192.168.1.10:9765"),
        ]);
        h.append(
            axum::http::header::HeaderName::from_static("forwarded"),
            axum::http::HeaderValue::from_static("for=203.0.113.10"),
        );
        h.append(
            axum::http::header::HeaderName::from_static("forwarded"),
            axum::http::HeaderValue::from_static("proto=https;host=music.example.com"),
        );
        assert!(request_forwarded_https(&h));

        let trusted =
            SessionCookie::for_login_request_with_proxy(&h, &path_only(), Some(&pin), true)
                .unwrap();
        assert!(trusted.secure());

        let untrusted =
            SessionCookie::for_login_request_with_proxy(&h, &path_only(), Some(&pin), false)
                .unwrap_err();
        assert_eq!(code(&untrusted), REFUSAL_CODE);
    }

    #[test]
    fn proxy_auth_rejects_spoofed_headers_when_disabled_missing_peer_or_untrusted_ip() {
        use crate::config::{IpCidr, ProxyAuthConfig};
        use std::net::SocketAddr;

        let cfg = ProxyAuthConfig {
            header: "Remote-User".to_string(),
            trusted_cidrs: vec![
                IpCidr::parse("127.0.0.1/32").unwrap(),
                IpCidr::parse("172.18.0.0/16").unwrap(),
            ],
        };
        let spoofed_headers = headers(&[
            ("Remote-User", "admin"),
            // Spoofed X-Forwarded-For must NEVER bypass TCP ConnectInfo peer CIDR check.
            ("X-Forwarded-For", "127.0.0.1"),
        ]);

        // Disabled (e.g., TRUST_PROXY_AUTH_CIDRS unset) -> always rejected even from localhost.
        let local_peer: SocketAddr = "127.0.0.1:41234".parse().unwrap();
        assert_eq!(
            extract_trusted_proxy_user(None, Some(local_peer), &spoofed_headers),
            Err(ProxyAuthRejection::Disabled)
        );

        // Missing ConnectInfo peer address -> always rejected (fail closed).
        assert_eq!(
            extract_trusted_proxy_user(Some(&cfg), None, &spoofed_headers),
            Err(ProxyAuthRejection::MissingPeerAddr)
        );

        // Untrusted peer IP -> always rejected despite spoofed X-Forwarded-For.
        let attacker: SocketAddr = "203.0.113.99:55555".parse().unwrap();
        assert_eq!(
            extract_trusted_proxy_user(Some(&cfg), Some(attacker), &spoofed_headers),
            Err(ProxyAuthRejection::UntrustedPeer(attacker.ip()))
        );

        // Duplicate Remote-User headers from a trusted peer -> rejected as ambiguous.
        let mut dup_headers = HeaderMap::new();
        dup_headers.append(
            HeaderName::from_static("remote-user"),
            HeaderValue::from_static("alice"),
        );
        dup_headers.append(
            HeaderName::from_static("remote-user"),
            HeaderValue::from_static("admin"),
        );
        assert_eq!(
            extract_trusted_proxy_user(Some(&cfg), Some(local_peer), &dup_headers),
            Err(ProxyAuthRejection::AmbiguousHeader)
        );

        // Missing or invalid username values -> rejected.
        assert_eq!(
            extract_trusted_proxy_user(Some(&cfg), Some(local_peer), &HeaderMap::new()),
            Err(ProxyAuthRejection::MissingHeader)
        );
        assert_eq!(
            extract_trusted_proxy_user(
                Some(&cfg),
                Some(local_peer),
                &headers(&[("Remote-User", " alice ")])
            ),
            Err(ProxyAuthRejection::InvalidUsername)
        );
        assert_eq!(
            extract_trusted_proxy_user(
                Some(&cfg),
                Some(local_peer),
                &headers(&[("Remote-User", "")])
            ),
            Err(ProxyAuthRejection::InvalidUsername)
        );

        // Trusted peer IP (including IPv4-mapped IPv6 on dual-stack socket) succeeds.
        assert_eq!(
            extract_trusted_proxy_user(
                Some(&cfg),
                Some(local_peer),
                &headers(&[("Remote-User", "alice")])
            ),
            Ok("alice".to_string())
        );
        let mapped_peer: SocketAddr = "[::ffff:172.18.0.10]:44321".parse().unwrap();
        assert_eq!(
            extract_trusted_proxy_user(
                Some(&cfg),
                Some(mapped_peer),
                &headers(&[("remote-user", "bob")])
            ),
            Ok("bob".to_string())
        );
    }

    #[tokio::test]
    async fn apply_proxy_auth_login_honors_registration_modes_and_creates_passwordless_users() {
        use crate::auth::Role;
        use shared::system::NavidromeStatus;

        let db = test_db::migrated().await;

        // Admin mode refuses unknown accounts.
        let refused = apply_proxy_auth_login(
            &db,
            "alice",
            RegistrationMode::Admin,
            NavidromeStatus::Connected,
            true,
        )
        .await
        .unwrap();
        assert!(matches!(refused, LoginOutcome::Refused(_)));

        // Navidrome mode refuses provisioning when Navidrome did not verify the user.
        let refused_unverified = apply_proxy_auth_login(
            &db,
            "alice",
            RegistrationMode::Navidrome,
            NavidromeStatus::Unknown,
            false,
        )
        .await
        .unwrap();
        assert!(matches!(refused_unverified, LoginOutcome::Refused(_)));

        // Navidrome mode provisions a passwordless plain user when Navidrome verified via proxy header.
        let created = apply_proxy_auth_login(
            &db,
            "alice",
            RegistrationMode::Navidrome,
            NavidromeStatus::Connected,
            true,
        )
        .await
        .unwrap();
        let LoginOutcome::SignedIn { user, .. } = created else {
            panic!("expected SignedIn");
        };
        assert_eq!(user.username, "alice");
        assert_eq!(user.role, Role::User);
        assert!(!user.has_password());
        assert_eq!(user.navidrome_status, NavidromeStatus::Connected.as_str());

        // Existing user signs in cleanly even in Admin mode.
        let signed_in = apply_proxy_auth_login(
            &db,
            "ALICE",
            RegistrationMode::Admin,
            NavidromeStatus::Connected,
            true,
        )
        .await
        .unwrap();
        assert!(matches!(signed_in, LoginOutcome::SignedIn { user: u, .. } if u.id == user.id));
    }

    #[tokio::test]
    async fn apply_proxy_auth_login_persists_current_navidrome_status_without_stale_connected() {
        use shared::system::NavidromeStatus;

        let db = test_db::migrated().await;

        // First sign-in succeeds and marks the passwordless user as connected.
        let created = signed_in(
            apply_proxy_auth_login(
                &db,
                "alice",
                RegistrationMode::Open,
                NavidromeStatus::Connected,
                true,
            )
            .await
            .unwrap(),
        );
        assert_eq!(created.navidrome_status, NavidromeStatus::Connected.as_str());

        // Subsequent sign-in while Navidrome is offline updates SQLite to offline (never stale connected).
        let offline = signed_in(
            apply_proxy_auth_login(
                &db,
                "alice",
                RegistrationMode::Admin,
                NavidromeStatus::Offline,
                true,
            )
            .await
            .unwrap(),
        );
        assert_eq!(offline.navidrome_status, NavidromeStatus::Offline.as_str());
        assert_eq!(
            row(&db, "alice").await.unwrap().navidrome_status,
            NavidromeStatus::Offline.as_str()
        );

        // Subsequent sign-in when Navidrome rejects credentials updates SQLite to invalid_credentials.
        let invalid = signed_in(
            apply_proxy_auth_login(
                &db,
                "alice",
                RegistrationMode::Admin,
                NavidromeStatus::InvalidCredentials,
                true,
            )
            .await
            .unwrap(),
        );
        assert_eq!(
            invalid.navidrome_status,
            NavidromeStatus::InvalidCredentials.as_str()
        );
        assert_eq!(
            row(&db, "alice").await.unwrap().navidrome_status,
            NavidromeStatus::InvalidCredentials.as_str()
        );

        // Recovery back to connected persists connected again.
        let recovered = signed_in(
            apply_proxy_auth_login(
                &db,
                "alice",
                RegistrationMode::Admin,
                NavidromeStatus::Connected,
                true,
            )
            .await
            .unwrap(),
        );
        assert_eq!(
            recovered.navidrome_status,
            NavidromeStatus::Connected.as_str()
        );
        assert_eq!(
            row(&db, "alice").await.unwrap().navidrome_status,
            NavidromeStatus::Connected.as_str()
        );

        // A user with a stored Navidrome password token keeps their token untouched.
        let bob = linked_bob(&db, "pw").await;
        let bob_login = signed_in(
            apply_proxy_auth_login(
                &db,
                "bob",
                RegistrationMode::Admin,
                NavidromeStatus::Offline,
                true,
            )
            .await
            .unwrap(),
        );
        assert_eq!(bob_login.id, bob.id);
        assert_eq!(bob_login.navidrome_token.as_deref(), Some("enc-old"));
        assert_eq!(bob_login.navidrome_status, "connected");
    }

    #[tokio::test]
    async fn apply_proxy_auth_login_recovers_cleanly_from_concurrent_unique_insert_race() {
        use shared::system::NavidromeStatus;

        let dir = tempfile::tempdir().unwrap();
        let db = test_db::migrated_file(dir.path()).await;

        // Direct deterministic test of the UNIQUE / username-taken trigger recovery path
        // (both exact-case and case-insensitive conflict).
        let first = signed_in(
            insert_or_fetch_proxy_user_in(&db, "racer", NavidromeStatus::Connected, true)
                .await
                .unwrap(),
        );
        let second = signed_in(
            insert_or_fetch_proxy_user_in(&db, "racer", NavidromeStatus::Offline, true)
                .await
                .unwrap(),
        );
        let third = signed_in(
            insert_or_fetch_proxy_user_in(&db, "RACER", NavidromeStatus::InvalidCredentials, true)
                .await
                .unwrap(),
        );
        assert_eq!(first.id, second.id);
        assert_eq!(first.id, third.id);
        assert_eq!(
            third.navidrome_status,
            NavidromeStatus::InvalidCredentials.as_str()
        );

        // Concurrent first-time logins for the same username all sign into the single created row.
        let before = user_count(&db).await;
        let (r1, r2, r3, r4) = tokio::join!(
            apply_proxy_auth_login(&db, "burst", RegistrationMode::Open, NavidromeStatus::Connected, true),
            apply_proxy_auth_login(&db, "burst", RegistrationMode::Open, NavidromeStatus::Connected, true),
            apply_proxy_auth_login(&db, "burst", RegistrationMode::Open, NavidromeStatus::Connected, true),
            apply_proxy_auth_login(&db, "burst", RegistrationMode::Open, NavidromeStatus::Connected, true),
        );
        let users: Vec<User> = [r1, r2, r3, r4]
            .into_iter()
            .map(|res| signed_in(res.unwrap()))
            .collect();
        assert_eq!(user_count(&db).await, before + 1);
        for u in &users {
            assert_eq!(u.id, users[0].id);
            assert_eq!(u.username, "burst");
        }
    }

    #[test]
    fn login_options_defaults_proxy_auth_enabled_to_false_on_deserialization() {
        let legacy: LoginOptions = serde_json::from_str(r#"{"sso_provider":"Pocket ID"}"#).unwrap();
        assert_eq!(legacy.sso_provider.as_deref(), Some("Pocket ID"));
        assert!(!legacy.proxy_auth_enabled);

        let with_proxy: LoginOptions =
            serde_json::from_str(r#"{"sso_provider":null,"proxy_auth_enabled":true}"#).unwrap();
        assert!(with_proxy.proxy_auth_enabled);

        // When proxy auth is disabled, `proxy_auth_enabled` is omitted on the wire.
        let disabled_json = serde_json::to_string(&LoginOptions {
            sso_provider: None,
            proxy_auth_enabled: false,
        })
        .unwrap();
        assert_eq!(disabled_json, r#"{"sso_provider":null}"#);

        let enabled_json = serde_json::to_string(&LoginOptions {
            sso_provider: None,
            proxy_auth_enabled: true,
        })
        .unwrap();
        assert_eq!(
            enabled_json,
            r#"{"sso_provider":null,"proxy_auth_enabled":true}"#
        );
    }

    #[test]
    fn build_navidrome_client_for_user_prefers_password_and_falls_back_to_proxy_header() {
        let with_pw = build_navidrome_client_for_user(
            "http://127.0.0.1:4533",
            "alice",
            Some("secret"),
            Some("Remote-User"),
        )
        .unwrap();
        assert!(!with_pw.is_proxy_auth());

        let with_proxy = build_navidrome_client_for_user(
            "http://127.0.0.1:4533",
            "alice",
            None,
            Some("Remote-User"),
        )
        .unwrap();
        assert!(with_proxy.is_proxy_auth());
        assert_eq!(
            with_proxy.proxy_auth_header(),
            Some(("Remote-User", "alice"))
        );

        assert!(
            build_navidrome_client_for_user("http://127.0.0.1:4533", "alice", None, None).is_err()
        );
    }
}
