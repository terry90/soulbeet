use auth::{use_auth, AuthProvider};
use dioxus::prelude::*;
#[cfg(test)]
use shared::system::NavidromeStatus;

use ui::{HealthProvider, Locale, LocaleProvider, SettingsProvider};
#[cfg(test)]
use views::navidrome_banner;
use views::{
    leave_login, ActivityPage, AlbumDetailPage, ArtistDetailPage, DashboardPage, DiscoverPage,
    HomePage, LibraryPage, LoginErrorPage, LoginErrorReturnPage, LoginPage, LoginReturnPage,
    MixDetailPage, NotFoundPage, PlaylistDetailPage, ReturnTo, SearchPage, SearchRouteQuery,
    SettingsPage, ShareCapturePage, ShareCaptureQuery, SharedBatchPage, SharedBatchQuery,
    SsoLinkResultPage, StudioShell,
};

#[cfg(any(feature = "web", test))]
mod audio_bridge;
mod auth;
mod beacon;
mod catalog;
#[cfg(feature = "server")]
mod compression;
mod fonts;
mod navidrome_web;
mod playlist_imports;
mod push_bridge;
mod shortcuts;
mod sign_in;
mod source_picks;
mod views;
mod web_player;
#[cfg(any(feature = "web", test))]
mod websocket;

#[derive(Debug, Clone, Routable, PartialEq)]
#[rustfmt::skip]
pub enum Route {
    #[layout(AuthGuard)]
        #[route("/login")]
        LoginPage {},
        #[route("/login/return?:..return_to")]
        LoginReturnPage { return_to: ReturnTo },
        #[route("/login/error/:code")]
        LoginErrorPage { code: String },
        #[route("/login/error/:code/return?:..return_to")]
        LoginErrorReturnPage { code: String, return_to: ReturnTo },

        #[layout(StudioShell)]
            #[route("/")]
            HomePage {},
            #[route("/discover?:panel")]
            DiscoverPage { panel: Option<String> },
            #[route("/search?:..query")]
            SearchPage { query: SearchRouteQuery },
            #[route("/library?:tab")]
            LibraryPage { tab: Option<String> },
            #[route("/mix/:slug")]
            MixDetailPage { slug: String },
            #[route("/playlist/:id")]
            PlaylistDetailPage { id: String },
            #[route("/album/:id")]
            AlbumDetailPage { id: String },
            #[route("/artist/:id")]
            ArtistDetailPage { id: String },
            #[route("/activity?:tab")]
            ActivityPage { tab: Option<String> },
            #[route("/dashboard")]
            DashboardPage {},
            #[route("/settings?:..query")]
            SettingsPage { query: SettingsQuery },
            #[route("/settings/sso/:code")]
            SsoLinkResultPage { code: String },
            #[route("/share-capture?:..query")]
            ShareCapturePage { query: ShareCaptureQuery },
            #[route("/shared/:batch_id?:..query")]
            SharedBatchPage { batch_id: String, query: SharedBatchQuery },
            #[route("/:..segments")]
            NotFoundPage { segments: Vec<String> },
}

// Dioxus adds a trailing '&' to tab-only links when two optional arguments are declared.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SettingsQuery {
    pub tab: Option<String>,
    pub focus: Option<String>,
}

impl From<&str> for SettingsQuery {
    fn from(raw: &str) -> Self {
        let mut query = Self::default();
        for (key, value) in raw.split('&').filter_map(|pair| pair.split_once('=')) {
            match key {
                "tab" => query.tab = views::SettingsTab::from_slug(value).map(|t| t.id().into()),
                "focus" if !value.is_empty() => query.focus = Some(value.into()),
                _ => {}
            }
        }
        if query.tab.is_none() {
            query.focus = None;
        }
        query
    }
}

impl std::fmt::Display for SettingsQuery {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(tab) = &self.tab {
            write!(f, "tab={tab}")?;
            if let Some(focus) = &self.focus {
                write!(f, "&focus={}", ui::percent_encode_param(focus))?;
            }
        }
        Ok(())
    }
}

impl Route {
    pub(crate) fn settings(tab: &str, focus: Option<&str>) -> Self {
        Self::SettingsPage {
            query: SettingsQuery {
                tab: Some(tab.into()),
                focus: focus.map(str::to_owned),
            },
        }
    }
}

const FAVICON: Asset = asset!("/assets/favicon.ico");
const MAIN_CSS: Asset = asset!("/assets/tailwind.css");
const MIX_SLEEVE_ANIM_JS: Asset = asset!("/assets/mix_sleeve_animations.js");
const OLED_PREPAINT_SCRIPT: &str = "try { \
if (localStorage.getItem('soulbeet_oled_mode') === 'true') document.documentElement.setAttribute('data-oled', 'true'); \
var sup = { en: 'en', fr: 'fr', de: 'de', es: 'es', ru: 'ru' }; \
var norm = function(t, allowPseudo) { \
if (!t) return null; \
var s = String(t).trim().replace(/_/g, '-').toLowerCase(); \
if (!s) return null; \
if (allowPseudo && (s === 'pseudo' || s === 'en-x-pseudo')) return 'en-x-pseudo'; \
if (sup[s]) return sup[s]; \
var p = s.split('-')[0]; \
return sup[p] || null; \
}; \
var lang = null; \
try { lang = norm(new URLSearchParams(window.location.search).get('lang'), true); } catch (_) {} \
if (!lang) { try { lang = norm(localStorage.getItem('soulbeet_locale'), false); } catch (_) {} } \
if (!lang) { \
var navs = (navigator.languages && navigator.languages.length) ? navigator.languages : (navigator.language ? [navigator.language] : []); \
for (var i = 0; i < navs.length; i++) { lang = norm(navs[i], false); if (lang) break; } \
} \
lang = lang || 'en'; \
document.documentElement.lang = lang; \
document.documentElement.dir = /^(ar|he|fa|ur)(-|$)/.test(lang) ? 'rtl' : 'ltr'; \
} catch (_) {}";

#[cfg(feature = "server")]
fn pwa_assets_router() -> axum::Router {
    use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
    use axum::routing::get;

    const MANIFEST_JSON: &[u8] = include_bytes!("../assets/manifest.webmanifest");
    const AUDIO_ENGINE_JS: &[u8] = include_bytes!("../assets/audio_engine.js");
    const SW_JS: &[u8] = include_bytes!("../assets/sw.js");
    const PUSH_CLIENT_JS: &[u8] = include_bytes!("../assets/push_client.js");
    const APPLE_TOUCH_ICON_PNG: &[u8] = include_bytes!("../assets/apple-touch-icon.png");
    const ICON_192_PNG: &[u8] = include_bytes!("../assets/icon-192.png");
    const ICON_512_PNG: &[u8] = include_bytes!("../assets/icon-512.png");

    axum::Router::new()
        .route(
            "/sw.js",
            get(|| async {
                (
                    [
                        (CONTENT_TYPE, "application/javascript; charset=utf-8"),
                        (CACHE_CONTROL, "no-cache"),
                        (
                            axum::http::HeaderName::from_static("service-worker-allowed"),
                            "/",
                        ),
                    ],
                    SW_JS,
                )
            }),
        )
        .route(
            "/push_client.js",
            get(|| async {
                (
                    [
                        (CONTENT_TYPE, "application/javascript; charset=utf-8"),
                        (CACHE_CONTROL, "no-cache"),
                    ],
                    PUSH_CLIENT_JS,
                )
            }),
        )
        .route(
            "/audio_engine.js",
            get(|| async {
                (
                    [
                        (CONTENT_TYPE, "application/javascript; charset=utf-8"),
                        (CACHE_CONTROL, "public, max-age=3600"),
                    ],
                    AUDIO_ENGINE_JS,
                )
            }),
        )
        .route(
            "/manifest.webmanifest",
            get(|| async {
                (
                    [
                        (CONTENT_TYPE, "application/manifest+json; charset=utf-8"),
                        (CACHE_CONTROL, "public, max-age=3600"),
                    ],
                    MANIFEST_JSON,
                )
            }),
        )
        .route(
            "/apple-touch-icon.png",
            get(|| async {
                (
                    [
                        (CONTENT_TYPE, "image/png"),
                        (CACHE_CONTROL, "public, max-age=86400"),
                    ],
                    APPLE_TOUCH_ICON_PNG,
                )
            }),
        )
        .route(
            "/icon-192.png",
            get(|| async {
                (
                    [
                        (CONTENT_TYPE, "image/png"),
                        (CACHE_CONTROL, "public, max-age=86400"),
                    ],
                    ICON_192_PNG,
                )
            }),
        )
        .route(
            "/icon-512.png",
            get(|| async {
                (
                    [
                        (CONTENT_TYPE, "image/png"),
                        (CACHE_CONTROL, "public, max-age=86400"),
                    ],
                    ICON_512_PNG,
                )
            }),
        )
}

#[cfg(feature = "server")]
fn server_bind_addr() -> std::net::SocketAddr {
    let cfg = &*api::config::CONFIG;
    let ip: std::net::IpAddr = cfg.ip.parse().unwrap_or_else(|e| {
        dioxus::logger::tracing::warn!(
            "Invalid IP '{}' in configuration ({e}), falling back to 0.0.0.0",
            cfg.ip
        );
        std::net::IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED)
    });
    std::net::SocketAddr::new(ip, cfg.port)
}

#[cfg(feature = "server")]
fn apply_security_headers(
    mut response: axum::response::Response,
    hsts: bool,
) -> axum::response::Response {
    use axum::http::header::{
        HeaderValue, CONTENT_SECURITY_POLICY, REFERRER_POLICY, STRICT_TRANSPORT_SECURITY,
        X_CONTENT_TYPE_OPTIONS,
    };

    let headers = response.headers_mut();
    headers
        .entry(X_CONTENT_TYPE_OPTIONS)
        .or_insert(HeaderValue::from_static("nosniff"));
    // Clips come straight from Apple, which must not learn whose server this is.
    headers
        .entry(REFERRER_POLICY)
        .or_insert(HeaderValue::from_static("same-origin"));
    headers
        .entry(CONTENT_SECURITY_POLICY)
        .or_insert(HeaderValue::from_static("frame-ancestors 'none'"));
    if hsts {
        headers
            .entry(STRICT_TRANSPORT_SECURITY)
            .or_insert(HeaderValue::from_static("max-age=31536000"));
    }
    response
}

#[cfg(feature = "server")]
async fn security_headers(response: axum::response::Response) -> axum::response::Response {
    let hsts = api::config::CONFIG
        .public_url()
        .is_some_and(|res| res.as_ref().is_ok_and(|url| url.is_https()));
    apply_security_headers(response, hsts)
}

#[cfg(feature = "server")]
async fn shutdown_signal() {
    let ctrl_c = async {
        if let Err(e) = tokio::signal::ctrl_c().await {
            dioxus::logger::tracing::error!("Failed to install Ctrl+C signal handler: {e}");
            std::future::pending::<()>().await;
        }
    };

    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut stream) => {
                stream.recv().await;
            }
            Err(e) => {
                dioxus::logger::tracing::error!("Failed to install SIGTERM signal handler: {e}");
                std::future::pending::<()>().await;
            }
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {
            dioxus::logger::tracing::info!("Received SIGINT, starting graceful shutdown");
        }
        _ = terminate => {
            dioxus::logger::tracing::info!("Received SIGTERM, starting graceful shutdown");
        }
    }
}

fn main() {
    #[cfg(feature = "server")]
    {
        use tower_cookies::CookieManagerLayer;

        dioxus::logger::initialize_default();
        if let Some(result) = api::source_setup::prepare(std::env::args().nth(1).as_deref()) {
            if let Err(e) = result {
                eprintln!("Could not prepare bundled services: {e}");
                std::process::exit(1);
            }
            return;
        }
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("failed to start tokio runtime");

        runtime.block_on(async move {
            // Nothing may sign a session or read a stored password without it.
            if let Err(e) = api::secret_key::load() {
                dioxus::logger::tracing::error!("{e}");
                std::process::exit(1);
            }
            api::services::store_passwords_under_the_current_key().await;
            api::ledger::start_server_ledger();
            api::core::playlists::fill::start();
            api::core::index::start();
            api::core::sonic::start().await;
            api::core::music_catalog::read_with(api::core::catalog_readers::opener());
            api::core::music_catalog::start().await;
            // Reads the unfinished jobs before the router below takes a request.
            api::core::reconcile::start().await;
            api::core::library_import::recover_on_startup().await;
            // Start background cleanup task for user channels
            api::globals::start_channel_cleanup_task();
            api::oauth::start_prune_task();
            // Check the beets config in the background; never awaited here.
            api::importer_health::start_startup_probe();
            // Drops the beets items whose file is gone, in the background.
            api::import_queue::start_library_prune();
            // Periodically reaps old unreferenced staging folders under DOWNLOAD_PATH.
            api::import_queue::start_orphan_reaper();

            api::security::check_seeded_admin().await;
            api::core::folders::ensure_all_user_folders_on_startup().await;
            // Sync per-user Navidrome libraries in the background so HTTP startup
            // never blocks on Navidrome network calls.
            api::core::navidrome_libraries::start_startup_sync();
            api::core::soulseek_setup::start();
            api::folder_policy::log_folder_conflicts().await;
            api::models::user::log_username_collisions().await;
            if let Some(problem) = api::config::CONFIG.navidrome_music_path_problem() {
                dioxus::logger::tracing::warn!("{problem}");
            }
            for reason in api::security::gate_reasons() {
                dioxus::logger::tracing::warn!("MCP stays off: {}", reason.message);
            }

            let router = compression::compress(
                dioxus::server::router(App)
                    .layer(axum::middleware::from_fn(api::hang_up::notice))
                    .layer(axum::middleware::from_fn(
                        api::ws_diagnostics::log_ws_upgrade_rejection,
                    ))
                    .merge(api::connection::router(
                        api::connection::ConnectionState::live(),
                    ))
                    .merge(api::oidc::router())
                    .merge(api::healthz::router())
                    .merge(pwa_assets_router())
                    .merge(api::cover_art::router())
                    .merge(api::core::catalog_covers::router())
                    .merge(api::navidrome_proxy::router())
                    .layer(axum::middleware::from_fn(
                        api::csrf::refuse_cross_origin_writes,
                    ))
                    .layer(axum::middleware::map_response(security_headers))
                    .layer(CookieManagerLayer::new()),
            );

            let addr = server_bind_addr();
            let listener = tokio::net::TcpListener::bind(addr)
                .await
                .unwrap_or_else(|e| panic!("Failed to bind to address {addr}: {e}"));
            dioxus::logger::tracing::info!(
                version = env!("CARGO_PKG_VERSION"),
                build_id = api::build_id::BUILD_ID,
                bind_addr = %addr,
                database_url = %api::config::CONFIG.database_url(),
                "Soulbeet server listening"
            );
            axum::serve(
                listener,
                router.into_make_service_with_connect_info::<std::net::SocketAddr>(),
            )
            .with_graceful_shutdown(async {
                shutdown_signal().await;
                api::globals::trigger_shutdown();
            })
            .await
            .expect("axum server exited with error");

            // Ensure background loops and workers observe shutdown even if axum exited early.
            api::globals::trigger_shutdown();
            api::core::sonic::SONIC
                .wait_for_shutdown(std::time::Duration::from_secs(3))
                .await;
            api::core::music_catalog::shutdown().await;
            api::globals::stop_active_backends().await;

            match tokio::time::timeout(
                std::time::Duration::from_secs(5),
                api::ledger::LEDGER.applied(),
            )
            .await
            {
                Ok(Ok(())) => {}
                Ok(Err(e)) => {
                    dioxus::logger::tracing::warn!("Ledger settle during shutdown failed: {e}");
                }
                Err(_) => {
                    dioxus::logger::tracing::warn!("Timed out waiting for ledger to settle during shutdown");
                }
            }
            api::db::DB.close().await;
            dioxus::logger::tracing::info!("Soulbeet server shut down cleanly");
        });
    }

    #[cfg(not(feature = "server"))]
    dioxus::launch(App);
}

#[component]
fn App() -> Element {
    views::use_stats_place();
    rsx! {
        // Browsers that take SVG icons use the logo; the .ico (rendered from
        // it) covers the rest.
        document::Link { rel: "icon", href: FAVICON, sizes: "16x16 32x32 48x48 256x256" }
        document::Link { rel: "icon", href: ui::LOGO, r#type: "image/svg+xml" }
        fonts::Fonts {}
        document::Script { "{OLED_PREPAINT_SCRIPT}" }
        document::Link { rel: "stylesheet", href: MAIN_CSS }
        document::Script { src: MIX_SLEEVE_ANIM_JS }
        document::Title { "Soulbeet" }

        LocaleProvider {
            initial_locale: Locale::En,
            initial_preference: None,
            WebLocaleEffects {}
            AuthProvider {
                SettingsProvider {
                    LocaleSettingsBridge {}
                    HealthProvider {
                        Router::<Route> {}
                    }
                }
            }
        }
    }
}

fn apply_web_document_locale(locale: Locale) {
    #[cfg(target_arch = "wasm32")]
    if let Some(doc_el) = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.document_element())
    {
        let _ = doc_el.set_attribute("lang", locale.bcp47());
        let _ = doc_el.set_attribute("dir", locale.dir().as_str());
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = locale;
    }
}

#[component]
fn WebLocaleEffects() -> Element {
    let mut locale_ctx = ui::use_locale_context();
    let mut hydrated = use_signal(|| false);

    // Client-only initial locale hydration after SSR parity: ?lang= -> localStorage -> system.
    use_effect(move || {
        if *hydrated.peek() {
            return;
        }
        hydrated.set(true);
        if let Some(query_loc) = ui::parse_locale_query_param() {
            locale_ctx.set_override(query_loc);
        } else if let Some(stored) = ui::read_stored_locale() {
            locale_ctx.set_preference(Some(stored));
        } else {
            locale_ctx.set_preference(None);
        }
    });

    // Keep <html lang> and <html dir> synchronized whenever the active locale changes.
    use_effect(move || {
        let active = (locale_ctx.locale)();
        apply_web_document_locale(active);
    });

    rsx! {}
}

#[component]
fn LocaleSettingsBridge() -> Element {
    let settings = ui::use_settings();
    let mut locale_ctx = ui::use_locale_context();
    let mut last_applied = use_signal(|| None::<(String, Option<String>)>);

    use_effect(move || {
        let Some(user_settings) = settings.get() else {
            last_applied.set(None);
            return;
        };
        let key = (user_settings.user_id.clone(), user_settings.locale.clone());
        if last_applied.peek().as_ref() == Some(&key) {
            return;
        }
        last_applied.set(Some(key));

        // Never override an explicit `?lang=` dev/E2E query parameter.
        if ui::parse_locale_query_param().is_some() {
            return;
        }

        match user_settings
            .locale
            .as_deref()
            .and_then(Locale::from_bcp47)
            .filter(|loc| !loc.is_pseudo())
        {
            Some(loc) => {
                ui::write_stored_locale(Some(loc));
                locale_ctx.set_preference(Some(loc));
            }
            None => {
                ui::write_stored_locale(None);
                locale_ctx.set_preference(None);
            }
        }
    });

    rsx! {}
}

fn is_login_route(route: &Route) -> bool {
    matches!(
        route,
        Route::LoginPage {}
            | Route::LoginReturnPage { .. }
            | Route::LoginErrorPage { .. }
            | Route::LoginErrorReturnPage { .. }
    )
}

fn auth_guard_redirect_pending(is_logged_in: bool, route: &Route) -> bool {
    is_logged_in == is_login_route(route)
}

fn auth_guard_return_to(route: &Route) -> Option<ReturnTo> {
    let raw = route.to_string();
    let target = raw.trim_end_matches('?');
    ReturnTo::from_accepted_path(target)
}

/// For what the listener has to hear after signing out, when the player and its notices are gone.
#[derive(Clone, Copy)]
struct AfterSignOut(ui::Notices);

#[component]
fn AuthGuard() -> Element {
    let auth = use_auth();
    let notices = ui::use_notices();
    use_context_provider(|| AfterSignOut(notices));
    let nav = use_navigator();
    let current = use_route::<Route>();
    let redirect_pending = auth_guard_redirect_pending(auth.is_logged_in(), &current);

    // The open page belongs to whoever was here before, for example their playlist.
    let mut listener = use_hook(|| CopyValue::new(auth.peek_user_id()));
    use_effect(move || {
        let now = auth.user_id();
        let before = listener.replace(now.clone());
        if before.is_some() && now.is_some() && before != now {
            nav.replace(Route::HomePage {});
        }
    });

    use_effect(use_reactive(&current, move |route| {
        match (auth.is_logged_in(), &route) {
            (false, r) if is_login_route(r) => {}
            (false, Route::ShareCapturePage { .. } | Route::SharedBatchPage { .. }) => {
                if let Some(return_to) = auth_guard_return_to(&route) {
                    nav.replace(Route::LoginReturnPage { return_to });
                } else {
                    nav.replace(Route::LoginPage {});
                }
            }
            (false, _) => {
                nav.replace(Route::LoginPage {});
            }
            (true, Route::LoginPage {} | Route::LoginErrorPage { .. }) => leave_login(nav, None),
            // Back to the request that asked for sign-in
            (
                true,
                Route::LoginReturnPage { return_to }
                | Route::LoginErrorReturnPage { return_to, .. },
            ) => leave_login(nav, return_to.accepted()),
            (true, _) => {}
        }
    }));

    if redirect_pending {
        return rsx! {
            div { class: "min-h-dvh bg-beet-canvas" }
        };
    }

    rsx! {
        ui::FloatingNotice { notices }
        if auth.is_admin() {
            views::setup::SourceGate { key: "{auth.user_id().unwrap_or_default()}",
                Outlet::<Route> {}
            }
        } else {
            Outlet::<Route> {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SENT: &str =
        "/login/return?return_to=%2Foauth%2Fauthorize%3Fclient_id%3Ddcr_e2e%26state%3Da%2526b";
    const BACK: &str = "/oauth/authorize?client_id=dcr_e2e&state=a%26b";

    #[test]
    fn a_refused_or_missing_navidrome_password_leads_to_connect_navidrome() {
        for status in [
            NavidromeStatus::InvalidCredentials,
            NavidromeStatus::NotLinked,
        ] {
            let (_, message, connect) = navidrome_banner(status).unwrap();
            assert!(connect, "{status:?}");
            assert!(message.contains("Connect Navidrome"), "{message}");
        }
        assert!(!navidrome_banner(NavidromeStatus::Offline).unwrap().2);
        assert_eq!(navidrome_banner(NavidromeStatus::Connected), None);
    }

    fn return_to_of(route: &Route) -> Option<&str> {
        match route {
            Route::LoginReturnPage { return_to } => return_to.accepted(),
            other => panic!("not the login return page: {other:?}"),
        }
    }

    #[test]
    fn the_login_return_route_carries_the_request_exactly() {
        let route: Route = SENT.parse().unwrap();
        assert_eq!(return_to_of(&route), Some(BACK));
        // The router replaces the address with this when it differs, so it
        // must keep the request as sent.
        assert_eq!(route.to_string(), SENT);
        assert_eq!(
            route.to_string(),
            shared::oauth::login_return_location(BACK)
        );
    }

    #[test]
    fn a_request_off_the_authorize_path_is_carried_but_refused() {
        let sent = shared::oauth::login_return_location("//evil.example/oauth/authorize");
        let route: Route = sent.parse().unwrap();
        assert_eq!(return_to_of(&route), None);
        assert_eq!(route.to_string(), sent);
    }

    #[test]
    fn a_single_sign_on_link_comes_back_to_its_result_page() {
        use api::auth::SsoLinkResult;
        let route: Route = SsoLinkResult::IdentityTaken.location().parse().unwrap();
        assert_eq!(
            route,
            Route::SsoLinkResultPage {
                code: "identity_taken".into()
            }
        );
    }

    #[test]
    fn a_failed_single_sign_on_keeps_the_request_it_was_for() {
        use api::auth::SsoError;
        let sent = SsoError::Denied.location(Some(BACK));
        let route: Route = sent.parse().unwrap();
        match &route {
            Route::LoginErrorReturnPage { code, return_to } => {
                assert_eq!(code, "denied");
                assert_eq!(return_to.accepted(), Some(BACK));
            }
            other => panic!("not the error page with a request: {other:?}"),
        }
        assert_eq!(route.to_string(), sent);

        // A crafted error address cannot send the browser off the
        // authorize path once signed in.
        let crafted = SsoError::Failed.location(Some("//evil.example/oauth/authorize"));
        match crafted.parse::<Route>().unwrap() {
            Route::LoginErrorReturnPage { return_to, .. } => assert_eq!(return_to.accepted(), None),
            other => panic!("not the error page with a request: {other:?}"),
        }

        // Without one, the error page keeps its bare address.
        let sent = SsoError::Denied.location(None);
        let route: Route = sent.parse().unwrap();
        assert_eq!(
            route,
            Route::LoginErrorPage {
                code: "denied".into()
            }
        );
        assert_eq!(route.to_string(), sent);
    }

    #[test]
    fn the_plain_login_route_keeps_its_bare_address() {
        let route: Route = "/login".parse().unwrap();
        assert_eq!(route, Route::LoginPage {});
        assert_eq!(route.to_string(), "/login");
    }

    #[test]
    fn studio_routes_parse_and_roundtrip_cleanly() {
        for (path, expected) in [
            ("/", Route::HomePage {}),
            ("/discover", Route::DiscoverPage { panel: None }),
            (
                "/discover?panel=taste",
                Route::DiscoverPage {
                    panel: Some("taste".into()),
                },
            ),
            (
                "/search",
                Route::SearchPage {
                    query: SearchRouteQuery::default(),
                },
            ),
            ("/library", Route::LibraryPage { tab: None }),
            (
                "/library?tab=care",
                Route::LibraryPage {
                    tab: Some("care".into()),
                },
            ),
            ("/activity", Route::ActivityPage { tab: None }),
            (
                "/activity?tab=imports",
                Route::ActivityPage {
                    tab: Some("imports".into()),
                },
            ),
            ("/dashboard", Route::DashboardPage {}),
            (
                "/settings",
                Route::SettingsPage {
                    query: SettingsQuery::default(),
                },
            ),
            ("/settings?tab=library", Route::settings("library", None)),
            (
                "/settings?focus=history&tab=advanced",
                Route::settings("advanced", Some("history")),
            ),
            (
                "/share-capture",
                Route::ShareCapturePage {
                    query: ShareCaptureQuery::default(),
                },
            ),
        ] {
            let parsed: Route = path.parse().unwrap();
            assert_eq!(parsed, expected, "path={path}");
            let reparsed: Route = parsed.to_string().parse().unwrap();
            assert_eq!(reparsed, expected, "display={parsed}");
        }
    }

    #[test]
    fn settings_links_keep_legacy_tab_addresses_and_optional_targets() {
        for tab in [
            "general",
            "library",
            "discovery",
            "account",
            "users",
            "connections",
            "system",
            "advanced",
        ] {
            let path = format!("/settings?tab={tab}");
            assert_eq!(path.parse::<Route>().unwrap(), Route::settings(tab, None));
            assert_eq!(Route::settings(tab, None).to_string(), path);
        }
        let history = Route::settings("advanced", Some("history"));
        assert_eq!(history.to_string(), "/settings?tab=advanced&focus=history");
        assert_eq!(
            SettingsQuery::from("tab=unknown&focus=playback"),
            SettingsQuery::default()
        );
    }

    #[test]
    fn search_route_roundtrips_special_characters_and_unicode() {
        for sample in [
            "Simon & Garfunkel",
            "AC/DC + Friends",
            "Björk",
            "A=B?C#D",
            "100% Pure & Simple",
        ] {
            let route = Route::SearchPage {
                query: SearchRouteQuery {
                    q: Some(sample.to_string()),
                    tab: Some("tracks".to_string()),
                    mode: None,
                    scope: None,
                },
            };
            let encoded = route.to_string();
            let parsed: Route = encoded.parse().unwrap();
            assert_eq!(parsed, route, "encoded={encoded}");
        }

        // External form-encoded query with + and %26 also parses cleanly.
        let external: Route = "/search?q=Simon+%26+Garfunkel&tab=tracks".parse().unwrap();
        assert_eq!(
            external,
            Route::SearchPage {
                query: SearchRouteQuery {
                    q: Some("Simon & Garfunkel".into()),
                    tab: Some("tracks".into()),
                    mode: None,
                    scope: None,
                }
            }
        );
    }

    #[test]
    fn share_capture_route_roundtrips_and_survives_login_return() {
        let route = Route::ShareCapturePage {
            query: ShareCaptureQuery {
                title: Some("Digital Love".into()),
                text: Some("Check out https://open.spotify.com/track/4cOdK2wGLETKBW3PvgPWqT?si=abc&utm=1".into()),
                url: Some("https://open.spotify.com/track/4cOdK2wGLETKBW3PvgPWqT?si=abc&utm=1".into()),
            },
        };
        let encoded = route.to_string();
        let reparsed: Route = encoded.parse().unwrap();
        assert_eq!(reparsed, route, "encoded={encoded}");

        // AuthGuard wraps `/share-capture?...` into `/login/return?return_to=...` safely.
        let return_to = ReturnTo::from_accepted_path(&encoded).expect("accepted share target");
        let login_route = Route::LoginReturnPage { return_to };
        let login_str = login_route.to_string();
        let parsed_login: Route = login_str.parse().unwrap();
        assert_eq!(return_to_of(&parsed_login), Some(encoded.as_str()));
    }

    #[test]
    fn auth_guard_marks_redirect_pending_only_when_auth_and_route_mismatch() {
        let login_routes = [
            Route::LoginPage {},
            Route::LoginReturnPage {
                return_to: ReturnTo::default(),
            },
            Route::LoginErrorPage {
                code: "denied".into(),
            },
            Route::LoginErrorReturnPage {
                code: "denied".into(),
                return_to: ReturnTo::default(),
            },
        ];
        for route in &login_routes {
            assert!(is_login_route(route), "{route:?}");
            assert!(!auth_guard_redirect_pending(false, route), "{route:?}");
            assert!(auth_guard_redirect_pending(true, route), "{route:?}");
        }

        let protected_routes = [
            Route::HomePage {},
            Route::settings("advanced", Some("history")),
            Route::ShareCapturePage {
                query: ShareCaptureQuery {
                    title: Some("Digital Love".into()),
                    text: None,
                    url: Some("https://open.spotify.com/track/4cOdK2wGLETKBW3PvgPWqT".into()),
                },
            },
            Route::SsoLinkResultPage {
                code: "linked".into(),
            },
            Route::NotFoundPage {
                segments: vec!["missing".into()],
            },
        ];
        for route in &protected_routes {
            assert!(!is_login_route(route), "{route:?}");
            assert!(auth_guard_redirect_pending(false, route), "{route:?}");
            assert!(!auth_guard_redirect_pending(true, route), "{route:?}");
        }
    }

    #[cfg(feature = "server")]
    #[tokio::test]
    async fn share_history_server_fn_parses_query_params_on_get() {
        use axum::body::{to_bytes, Body};
        use axum::http::{Method, Request, StatusCode};
        use axum::Router;
        use dioxus::server::{DioxusRouterExt, FullstackState, ServerFunction};
        use tower::ServiceExt;

        let registered = ServerFunction::collect()
            .into_iter()
            .any(|sf| sf.method() == Method::GET && sf.path() == "/api/shares/history");
        assert!(
            registered,
            "expected GET /api/shares/history to be registered as a Dioxus server function"
        );

        let app = Router::new()
            .register_server_functions()
            .with_state(FullstackState::headless());

        // Valid query parameters and omitted query parameters must both pass
        // query extraction on GET with an empty body and reach AuthSession (401).
        for uri in [
            "/api/shares/history?direction=incoming&limit=10&offset=0",
            "/api/shares/history?direction=outgoing&limit=25&offset=5",
            "/api/shares/history?direction=all",
            "/api/shares/history",
        ] {
            let resp = app
                .clone()
                .oneshot(Request::get(uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            let status = resp.status();
            let body = to_bytes(resp.into_body(), usize::MAX).await.unwrap();
            let text = String::from_utf8_lossy(&body);
            assert_eq!(
                status, StatusCode::UNAUTHORIZED,
                "expected {uri} to pass query extraction and reach AuthSession (401), got {status}: {text}"
            );
        }

        // Invalid query parameters must fail query extraction before AuthSession,
        // proving direction/limit/offset are extracted from the URL query string.
        for uri in [
            "/api/shares/history?direction=bogus",
            "/api/shares/history?limit=notanumber",
            "/api/shares/history?offset=notanumber",
        ] {
            let resp = app
                .clone()
                .oneshot(Request::get(uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            let status = resp.status();
            let body = to_bytes(resp.into_body(), usize::MAX).await.unwrap();
            let text = String::from_utf8_lossy(&body);
            assert_ne!(
                status, StatusCode::UNAUTHORIZED,
                "expected {uri} to fail query deserialization before AuthSession, got {status}: {text}"
            );
            assert!(
                !status.is_success(),
                "expected {uri} to fail query deserialization, got {status}: {text}"
            );
        }
    }

    #[cfg(feature = "server")]
    #[tokio::test]
    async fn share_recipients_endpoint_accepts_optional_target_query_params() {
        use axum::body::{to_bytes, Body};
        use axum::http::{Method, Request, StatusCode};
        use axum::Router;
        use dioxus::server::{DioxusRouterExt, FullstackState, ServerFunction};
        use tower::ServiceExt;

        let registered = ServerFunction::collect()
            .into_iter()
            .any(|sf| sf.method() == Method::GET && sf.path() == "/api/shares/recipients");
        assert!(
            registered,
            "expected GET /api/shares/recipients to be registered as a Dioxus server function"
        );

        let app = Router::new()
            .register_server_functions()
            .with_state(FullstackState::headless());

        for uri in [
            "/api/shares/recipients",
            "/api/shares/recipients?song_id=s-123",
            "/api/shares/recipients?album_id=alb-456",
            "/api/shares/recipients?song_id=s-123&album_id=alb-456",
            "/api/shares/recipients?song_id=&album_id=",
            "/api/shares/recipients?song_id=s-123&album_id=",
        ] {
            let resp = app
                .clone()
                .oneshot(Request::get(uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            let status = resp.status();
            let body = to_bytes(resp.into_body(), usize::MAX).await.unwrap();
            let text = String::from_utf8_lossy(&body);
            assert_eq!(
                status, StatusCode::UNAUTHORIZED,
                "expected {uri} to pass query extraction and reach AuthSession (401), got {status}: {text}"
            );
        }
    }

    #[cfg(feature = "server")]
    #[tokio::test]
    async fn proxy_login_and_editions_endpoints_are_registered_and_connect_info_reaches_peer_extractor() {
        use axum::http::Method;
        use axum::routing::get;
        use axum::Router;
        use dioxus::server::ServerFunction;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let fns: Vec<(Method, String)> = ServerFunction::collect()
            .into_iter()
            .map(|sf| (sf.method(), sf.path().to_string()))
            .collect();
        assert!(
            fns.iter()
                .any(|(m, p)| *m == Method::POST && p == "/api/auth/proxy-login"),
            "expected POST /api/auth/proxy-login to be registered"
        );
        assert!(
            fns.iter()
                .any(|(m, p)| *m == Method::POST && p == "/api/metadata/editions"),
            "expected POST /api/metadata/editions to be registered"
        );

        let app = Router::new().route(
            "/peer",
            get(|peer: api::server_fns::auth::OptionalPeerAddr| async move {
                peer.0
                    .map(|addr| addr.ip().to_string())
                    .unwrap_or_else(|| "none".to_string())
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(
                listener,
                app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
            )
            .await
            .unwrap();
        });

        let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        stream
            .write_all(b"GET /peer HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).await.unwrap();
        server.abort();

        assert!(
            response.ends_with("127.0.0.1"),
            "expected ConnectInfo<SocketAddr> to populate OptionalPeerAddr with 127.0.0.1, got: {response}"
        );
    }

    #[cfg(feature = "server")]
    #[test]
    fn security_headers_sets_defaults_preserves_custom_csp_and_gates_hsts() {
        use axum::http::header::{
            HeaderValue, CONTENT_SECURITY_POLICY, REFERRER_POLICY, STRICT_TRANSPORT_SECURITY,
            X_CONTENT_TYPE_OPTIONS,
        };
        use axum::http::StatusCode;
        use axum::response::IntoResponse;

        let resp_http = apply_security_headers(StatusCode::OK.into_response(), false);
        assert_eq!(resp_http.headers()[X_CONTENT_TYPE_OPTIONS], "nosniff");
        assert_eq!(resp_http.headers()[REFERRER_POLICY], "same-origin");
        assert_eq!(
            resp_http.headers()[CONTENT_SECURITY_POLICY],
            "frame-ancestors 'none'"
        );
        assert!(resp_http.headers().get(STRICT_TRANSPORT_SECURITY).is_none());

        let resp_https = apply_security_headers(StatusCode::OK.into_response(), true);
        assert_eq!(
            resp_https.headers()[STRICT_TRANSPORT_SECURITY],
            "max-age=31536000"
        );

        let custom_csp = (
            StatusCode::OK,
            [(
                CONTENT_SECURITY_POLICY,
                HeaderValue::from_static("default-src 'none'; sandbox"),
            )],
        )
            .into_response();
        let preserved = apply_security_headers(custom_csp, false);
        assert_eq!(
            preserved.headers()[CONTENT_SECURITY_POLICY],
            "default-src 'none'; sandbox"
        );
    }

    #[cfg(feature = "server")]
    #[tokio::test]
    async fn pwa_assets_router_serves_manifest_and_png_icons() {
        use axum::body::to_bytes;
        use axum::http::{header::CONTENT_TYPE, Request, StatusCode};
        use tower::ServiceExt;

        let app = pwa_assets_router();

        let manifest_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/manifest.webmanifest")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(manifest_resp.status(), StatusCode::OK);
        assert!(manifest_resp.headers()[CONTENT_TYPE]
            .to_str()
            .unwrap()
            .contains("application/manifest+json"));
        let manifest_bytes = to_bytes(manifest_resp.into_body(), 64 * 1024).await.unwrap();
        let manifest_json: serde_json::Value = serde_json::from_slice(&manifest_bytes).unwrap();
        assert_eq!(manifest_json["display"], "standalone");
        assert_eq!(manifest_json["icons"].as_array().unwrap().len(), 2);

        let engine_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/audio_engine.js")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(engine_resp.status(), StatusCode::OK);
        assert!(engine_resp.headers()[CONTENT_TYPE]
            .to_str()
            .unwrap()
            .contains("application/javascript"));
        let engine_bytes = to_bytes(engine_resp.into_body(), 256 * 1024).await.unwrap();
        assert!(std::str::from_utf8(&engine_bytes)
            .unwrap()
            .contains("__soulbeetAudio"));

        for icon_path in ["/apple-touch-icon.png", "/icon-192.png", "/icon-512.png"] {
            let resp = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(icon_path)
                        .body(axum::body::Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::OK, "icon {icon_path} must return 200");
            assert_eq!(resp.headers()[CONTENT_TYPE], "image/png");
            let bytes = to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
            assert!(
                bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
                "icon {icon_path} must be a valid PNG"
            );
        }

        let sw_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/sw.js")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(sw_resp.status(), StatusCode::OK);
        assert_eq!(
            sw_resp.headers()[CONTENT_TYPE],
            "application/javascript; charset=utf-8"
        );
        assert_eq!(
            sw_resp.headers()[axum::http::header::CACHE_CONTROL],
            "no-cache"
        );
        assert_eq!(sw_resp.headers()["service-worker-allowed"], "/");
        let sw_bytes = to_bytes(sw_resp.into_body(), 64 * 1024).await.unwrap();
        assert!(std::str::from_utf8(&sw_bytes)
            .unwrap()
            .contains("OPEN_SHARED_BATCH"));

        let push_resp = app
            .oneshot(
                Request::builder()
                    .uri("/push_client.js")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(push_resp.status(), StatusCode::OK);
        assert_eq!(
            push_resp.headers()[CONTENT_TYPE],
            "application/javascript; charset=utf-8"
        );
        assert_eq!(
            push_resp.headers()[axum::http::header::CACHE_CONTROL],
            "no-cache"
        );
        let push_bytes = to_bytes(push_resp.into_body(), 64 * 1024).await.unwrap();
        assert!(std::str::from_utf8(&push_bytes)
            .unwrap()
            .contains("SoulbeetPush"));
    }

    #[test]
    fn shared_batch_route_parses_round_trips_and_preserves_return_to() {
        let with_notif: Route = "/shared/batch_123?notif=notif_456".parse().unwrap();
        assert_eq!(
            with_notif,
            Route::SharedBatchPage {
                batch_id: "batch_123".into(),
                query: SharedBatchQuery {
                    notif: Some("notif_456".into()),
                },
            }
        );
        let serialized = with_notif.to_string();
        assert_eq!(serialized, "/shared/batch_123?notif=notif_456");
        let return_to = ReturnTo::from_accepted_path(&serialized).expect("return_to accepted");
        assert_eq!(return_to.accepted(), Some("/shared/batch_123?notif=notif_456"));

        let bare: Route = "/shared/batch_abc".parse().unwrap();
        assert_eq!(
            bare,
            Route::SharedBatchPage {
                batch_id: "batch_abc".into(),
                query: SharedBatchQuery { notif: None },
            }
        );
        // Dioxus formats empty `?:..query` as `/shared/batch_abc?` or `/shared/batch_abc`;
        // `auth_guard_return_to` must preserve bare `/shared/:batch_id` routes across login.
        let bare_return = auth_guard_return_to(&bare).expect("bare shared batch preserved");
        assert_eq!(bare_return.accepted(), Some("/shared/batch_abc"));
        let with_notif_return =
            auth_guard_return_to(&with_notif).expect("notif shared batch preserved");
        assert_eq!(
            with_notif_return.accepted(),
            Some("/shared/batch_123?notif=notif_456")
        );
    }

    #[test]
    fn oled_prepaint_script_includes_every_selectable_locale() {
        for loc in Locale::selectable() {
            let code = loc.bcp47();
            let entry = format!("{code}: '{code}'");
            assert!(
                OLED_PREPAINT_SCRIPT.contains(&entry),
                "OLED_PREPAINT_SCRIPT missing selectable locale entry `{entry}`"
            );
        }
    }
}
