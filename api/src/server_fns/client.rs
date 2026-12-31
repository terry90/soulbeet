use dioxus::prelude::*;
use shared::client::{
    AlbumCurationResult, AlbumDeleteGuardPreview, ClientBootstrap, CurationResult,
    DeleteGuardPreview, DiscoveryPlayOutcome, DiscoveryPlayRequest, DropAlbumRequest,
    DropTrackRequest, KeepTrackRequest, RateTrackRequest, StarTrackRequest, TrackLyrics,
};

#[cfg(feature = "server")]
pub(crate) mod discovery_play;

#[cfg(feature = "server")]
use std::collections::HashMap;
#[cfg(feature = "server")]
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
#[cfg(feature = "server")]
use std::time::{Duration, Instant};

#[cfg(feature = "server")]
static LRCLIB_FETCHER: LazyLock<Arc<LiveExtrasFetcher>> =
    LazyLock::new(|| Arc::new(LiveExtrasFetcher::new()));

#[cfg(feature = "server")]
const CURATION_IDEMPOTENCY_TTL: Duration = Duration::from_secs(300);
#[cfg(feature = "server")]
const CURATION_IDEMPOTENCY_MAX: usize = 4096;

#[cfg(feature = "server")]
type CurationIdempotencyKey = (String, &'static str, String);

#[cfg(feature = "server")]
type CurationIdempotencyMap = HashMap<CurationIdempotencyKey, (Instant, CurationResult)>;

#[cfg(feature = "server")]
static CURATION_IDEMPOTENCY: LazyLock<Mutex<CurationIdempotencyMap>> =
    LazyLock::new(Default::default);

#[cfg(feature = "server")]
type AlbumCurationIdempotencyMap =
    HashMap<CurationIdempotencyKey, (Instant, AlbumCurationResult)>;

#[cfg(feature = "server")]
static ALBUM_CURATION_IDEMPOTENCY: LazyLock<Mutex<AlbumCurationIdempotencyMap>> =
    LazyLock::new(Default::default);

#[cfg(feature = "server")]
fn extract_idempotency_key(headers: &axum::http::HeaderMap) -> Option<String> {
    headers
        .get("x-idempotency-key")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|k| !k.is_empty() && k.len() <= 128)
        .map(str::to_string)
}

#[cfg(feature = "server")]
fn cached_idempotent_curation(
    user_id: &str,
    action: &'static str,
    key: &str,
) -> Option<CurationResult> {
    let now = Instant::now();
    let mut cache = CURATION_IDEMPOTENCY
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    cache.retain(|_, (at, _)| now.saturating_duration_since(*at) < CURATION_IDEMPOTENCY_TTL);
    cache
        .get(&(user_id.to_string(), action, key.to_string()))
        .map(|(_, result)| result.clone())
}

#[cfg(feature = "server")]
fn store_idempotent_curation(
    user_id: &str,
    action: &'static str,
    key: String,
    result: &CurationResult,
) {
    let now = Instant::now();
    let mut cache = CURATION_IDEMPOTENCY
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if cache.len() >= CURATION_IDEMPOTENCY_MAX {
        cache.retain(|_, (at, _)| now.saturating_duration_since(*at) < CURATION_IDEMPOTENCY_TTL);
        if cache.len() >= CURATION_IDEMPOTENCY_MAX {
            if let Some(oldest) = cache
                .iter()
                .min_by_key(|(_, (at, _))| *at)
                .map(|(k, _)| k.clone())
            {
                cache.remove(&oldest);
            }
        }
    }
    cache.insert((user_id.to_string(), action, key), (now, result.clone()));
}

#[cfg(feature = "server")]
fn cached_idempotent_album_curation(
    user_id: &str,
    action: &'static str,
    key: &str,
) -> Option<AlbumCurationResult> {
    let now = Instant::now();
    let mut cache = ALBUM_CURATION_IDEMPOTENCY
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    cache.retain(|_, (at, _)| now.saturating_duration_since(*at) < CURATION_IDEMPOTENCY_TTL);
    cache
        .get(&(user_id.to_string(), action, key.to_string()))
        .map(|(_, result)| result.clone())
}

#[cfg(feature = "server")]
fn store_idempotent_album_curation(
    user_id: &str,
    action: &'static str,
    key: String,
    result: &AlbumCurationResult,
) {
    let now = Instant::now();
    let mut cache = ALBUM_CURATION_IDEMPOTENCY
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if cache.len() >= CURATION_IDEMPOTENCY_MAX {
        cache.retain(|_, (at, _)| now.saturating_duration_since(*at) < CURATION_IDEMPOTENCY_TTL);
        if cache.len() >= CURATION_IDEMPOTENCY_MAX {
            if let Some(oldest) = cache
                .iter()
                .min_by_key(|(_, (at, _))| *at)
                .map(|(k, _)| k.clone())
            {
                cache.remove(&oldest);
            }
        }
    }
    cache.insert((user_id.to_string(), action, key), (now, result.clone()));
}

#[cfg(feature = "server")]
fn looks_like_internal_navidrome_url(raw: &str) -> bool {
    let Ok(parsed) = url::Url::parse(raw) else {
        return false;
    };
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let lower = host.to_ascii_lowercase();
    if lower == "host.docker.internal" || lower.ends_with(".internal") || lower.ends_with(".svc") {
        return true;
    }
    // Single-label non-localhost hostnames (e.g. `http://navidrome:4533`) are typically
    // Docker/compose internal service names that external browsers and phones cannot route to.
    !lower.contains('.') && !lower.contains(':') && lower != "localhost"
}

/// The public override applies only to users with direct Subsonic credentials.
#[cfg(feature = "server")]
fn resolve_bootstrap_navidrome_base_url(public_override: Option<&str>) -> String {
    match public_override.map(str::trim).filter(|u| !u.is_empty()) {
        Some(url) => {
            let trimmed = url.trim_end_matches('/').to_string();
            if looks_like_internal_navidrome_url(&trimmed) {
                tracing::warn!(
                    "NAVIDROME_PUBLIC_URL '{}' looks like an internal hostname; external \
                     browsers and phones may not reach it directly. Leave NAVIDROME_PUBLIC_URL \
                     unset to proxy Subsonic traffic through Soulbeet.",
                    trimmed
                );
            }
            trimmed
        }
        None => crate::navidrome_proxy::PROXY_BASE_PATH.to_string(),
    }
}

#[cfg(feature = "server")]
fn bootstrap_navidrome_session(
    client: &soulbeet::NavidromeClient,
    public_override: Option<&str>,
    server_version: Option<String>,
) -> NavidromeSessionInfo {
    let (subsonic_salt, subsonic_token) = client.subsonic_credentials();
    let base_url =
        resolve_bootstrap_navidrome_base_url(public_override.filter(|_| !client.is_proxy_auth()));
    NavidromeSessionInfo {
        base_url,
        username: client.username().to_string(),
        subsonic_salt,
        subsonic_token,
        api_version: SUBSONIC_API_VERSION.to_string(),
        client_name: SUBSONIC_CLIENT_NAME.to_string(),
        server_version,
    }
}

#[cfg(feature = "server")]
use shared::client::{NavidromeSessionInfo, ServerCapabilities};
#[cfg(feature = "server")]
use shared::failure::Stage;
#[cfg(feature = "server")]
use soulbeet::navidrome::{SUBSONIC_API_VERSION, SUBSONIC_CLIENT_NAME};

#[cfg(feature = "server")]
use super::{failure_error, forbidden_error, is_cross_site_fetch, server_error};
#[cfg(feature = "server")]
use crate::core::curation::{
    album_guard_preview_in, drop_album_with_outcome_in, drop_track_with_outcome_in,
    guard_preview_in, keep_track_in, rate_track_in, star_track_in, LiveCurationNavidrome,
};
#[cfg(feature = "server")]
use crate::core::delete_guard::{paths, rules, Guard};
#[cfg(feature = "server")]
use crate::core::discovery::DiscoveryEffects;
#[cfg(feature = "server")]
use crate::core::index::ServerNavidrome;
#[cfg(feature = "server")]
use crate::core::library::{navidrome_failure, navidrome_for};
#[cfg(feature = "server")]
use crate::core::tracks::extras::{parse_lrc, write_new_file, ExtrasFetcher, LiveExtrasFetcher};
#[cfg(feature = "server")]
use crate::core::tracks::{is_inside_discovery, word_lyrics};
#[cfg(feature = "server")]
use crate::folder_policy::PolicyRows;
#[cfg(feature = "server")]
use crate::import_queue::IMPORT_QUEUE;
#[cfg(feature = "server")]
use crate::models::discovery_playlist::DiscoveryTrackRow;
#[cfg(feature = "server")]
use crate::models::user_settings::UserSettings;
#[cfg(feature = "server")]
use crate::server_fns::discovery::LiveDiscovery;
#[cfg(feature = "server")]
use crate::AuthSession;

/// Builds a `ClientBootstrap` payload for `user`, shared by `GET /api/client/bootstrap`
/// and single-round-trip device handoff exchanges (QR pairing and native OIDC).
#[cfg(feature = "server")]
pub(crate) async fn build_client_bootstrap_for_user(
    user: &crate::auth::UserCtx,
) -> Result<ClientBootstrap, ServerFnError> {
    let settings = UserSettings::get(&user.user_id)
        .await
        .map_err(server_error)?;

    let navidrome = match crate::services::navidrome_client_for_user(&user.user_id).await {
        Ok(client) => {
            let version_check = tokio::time::timeout(
                std::time::Duration::from_secs(3),
                client.server_version(),
            )
            .await;
            match version_check {
                Ok(Err(ref e)) if e.is_wrong_credentials() => {
                    tracing::warn!(
                        "Navidrome credentials rejected during client bootstrap for user {}: {}",
                        user.user_id,
                        e
                    );
                    None
                }
                other => {
                    let server_version = match other {
                        Ok(Ok(version)) => version,
                        Ok(Err(e)) => {
                            tracing::warn!(
                                "Navidrome server_version probe failed during bootstrap for user {}: {}",
                                user.user_id,
                                e
                            );
                            None
                        }
                        Err(_) => {
                            tracing::warn!(
                                "Navidrome server_version probe timed out during bootstrap for user {}",
                                user.user_id
                            );
                            None
                        }
                    };
                    Some(bootstrap_navidrome_session(
                        &client,
                        crate::config::CONFIG.navidrome_public_url(),
                        server_version,
                    ))
                }
            }
        }
        Err(_) => None,
    };

    let acquire_and_play = crate::services::can_acquire_and_play().await;
    let lyrics_fetch = navidrome.is_some();

    let active_culture_profile = crate::core::contextual::get_culture_profile_in(
        &crate::db::DB,
        &user.user_id,
    )
    .await
    .ok()
    .map(|cp| shared::client::CultureProfileSummary {
        home_country: cp.effective_country().unwrap_or("").to_string(),
        primary_languages: cp.preferred_languages,
        local_culture_ratio: cp.local_culture_ratio,
        weather_city: cp.weather_city,
    });

    // Only surface non-empty active seasonal mixes; fail gracefully to empty if Navidrome is
    // unlinked, unreachable, or slow so bootstrap stays fast.
    let active_seasonal_packs = if navidrome.is_some() && settings.discovery_seasonal_enabled {
        let seasonal_fut = crate::core::contextual::list_active_seasonal_packs_in(
            &crate::db::DB,
            &ServerNavidrome,
            crate::config::CONFIG.navidrome_music_path(),
            user,
            chrono::Utc::now(),
        );
        match tokio::time::timeout(std::time::Duration::from_secs(3), seasonal_fut).await {
            Ok(Ok(packs)) => packs,
            Ok(Err(e)) => {
                tracing::warn!(
                    "Could not load active seasonal packs during bootstrap for user {}: {}",
                    user.user_id,
                    crate::core::logged(&e)
                );
                Vec::new()
            }
            Err(_) => {
                tracing::warn!(
                    "Timed out loading active seasonal packs during bootstrap for user {}",
                    user.user_id
                );
                Vec::new()
            }
        }
    } else {
        Vec::new()
    };

    // Without it a client goes by the address, so a failure here is no reason to refuse the sign-in.
    let account_key = crate::services::instance_id()
        .await
        .inspect_err(|e| tracing::warn!("Could not read the id of this install: {e}"))
        .ok()
        .map(|install| account_key(&install, &user.user_id));

    Ok(ClientBootstrap {
        user_id: user.user_id.clone(),
        username: user.username.clone(),
        is_admin: user.role.is_admin(),
        navidrome,
        capabilities: ServerCapabilities {
            acquire_and_play,
            connect_ws: true,
            lyrics_fetch,
            discovery: settings.discovery_enabled,
            multi_listener_guard: true,
            sonic_analysis: crate::core::sonic::SONIC.is_available(),
            navidrome_missing: crate::config::CONFIG.navidrome_url().is_none(),
            catalog_covers: true,
        },
        promote_threshold: settings.discovery_promote_threshold,
        auto_delete_enabled: settings.auto_delete_enabled,
        discovery_enabled: settings.discovery_enabled,
        scrobble_discovery_previews: Some(settings.scrobble_discovery_previews),
        scrobble_discovery_generation: Some(settings.scrobble_discovery_generation),
        active_culture_profile,
        active_seasonal_packs,
        locale: settings.locale,
        account_key,
        clips: crate::core::clips::are_on().await,
    })
}

/// Tells a client whether two addresses lead to the same account, without telling the id itself.
#[cfg(feature = "server")]
fn account_key(install: &str, user_id: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(format!("soulbeet account\n{install}\n{user_id}"))
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Returns client bootstrap coordinates: scoped OpenSubsonic credentials (salt + MD5 token,
/// never the plaintext password), curation settings, active discovery context, and capabilities.
///
/// Proxy-authenticated users always use the built-in proxy. Users with direct Subsonic
/// credentials may use `NAVIDROME_PUBLIC_URL` when set.
#[get("/api/client/bootstrap", auth: AuthSession)]
pub async fn get_client_bootstrap() -> Result<ClientBootstrap, ServerFnError> {
    build_client_bootstrap_for_user(&auth.0).await
}

/// The phone constructs the receiver URL from its own server address, including any base path.
#[post("/api/client/cast", auth: AuthSession, cookies: tower_cookies::Cookies, headers: axum::http::HeaderMap)]
pub async fn cast_track(song_id: String, raw: bool) -> Result<serde_json::Value, ServerFnError> {
    if is_cross_site_fetch(&headers) {
        return Err(forbidden_error("Cross-site requests are not allowed."));
    }
    if !discovery_play::valid_id(&song_id) {
        return Err(super::bad_request_error("Invalid song"));
    }
    let token = super::guard::extract_session_token(Some(&cookies), &headers).unwrap_or_default();
    let claims = crate::auth::verify_token(crate::secret_key::current(), &token)
        .map_err(|_| super::unauthorized_error("Session expired"))?;
    if claims.sub != auth.0.user_id {
        return Err(forbidden_error("Account changed"));
    }
    use axum::http::{header, HeaderValue};
    let response = dioxus::fullstack::FullstackContext::current()
        .ok_or_else(|| server_error("No response context"))?;
    response.add_response_header(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    let ticket = crate::navidrome_proxy::cast::issue(claims, song_id, raw);
    Ok(serde_json::json!({ "ticket": ticket }))
}

/// A live announcement expires with this request. Permanent plays use the normal outbox.
#[post("/api/client/cast/playing", auth: AuthSession, headers: axum::http::HeaderMap)]
pub async fn cast_playing(song_id: String) -> Result<(), ServerFnError> {
    if is_cross_site_fetch(&headers) {
        return Err(forbidden_error("Cross-site requests are not allowed."));
    }
    if discovery_play::classify(
        &crate::db::DB,
        &ServerNavidrome,
        crate::config::CONFIG.navidrome_music_path(),
        &auth.0,
        song_id.clone(),
        &auth.0.user_id,
    )
    .await
        == Some(false)
    {
        let navi = navidrome_for(&ServerNavidrome, &auth.0, Stage::LibraryCheck)
            .await
            .map_err(failure_error)?;
        navi.scrobble(&song_id, false, None)
            .await
            .map_err(|_| server_error("Could not announce this song"))?;
    }
    Ok(())
}

/// Resolves an unknown song while Discovery IDs are missing during a scan.
#[get("/api/client/discovery-classification?song_id&expected_user_id", auth: AuthSession, headers: axum::http::HeaderMap)]
pub async fn classify_discovery_song(
    song_id: String,
    expected_user_id: String,
) -> Result<Option<bool>, ServerFnError> {
    if is_cross_site_fetch(&headers) {
        return Err(forbidden_error("Cross-site requests are not allowed."));
    }
    Ok(discovery_play::classify(
        &crate::db::DB,
        &ServerNavidrome,
        crate::config::CONFIG.navidrome_music_path(),
        &auth.0,
        song_id,
        &expected_user_id,
    )
    .await)
}

/// Submits a qualifying preview without announcing live playback.
#[post("/api/client/discovery-play", auth: AuthSession, headers: axum::http::HeaderMap)]
pub async fn submit_discovery_play(
    req: DiscoveryPlayRequest,
) -> Result<DiscoveryPlayOutcome, ServerFnError> {
    if is_cross_site_fetch(&headers) {
        return Err(forbidden_error("Cross-site requests are not allowed."));
    }
    let result = discovery_play::submit(
        &crate::db::DB,
        &ServerNavidrome,
        crate::config::CONFIG.navidrome_music_path(),
        &auth.0,
        &req,
    )
    .await;
    Ok(match result {
        Ok(()) => DiscoveryPlayOutcome::Forwarded,
        Err(outcome) => outcome,
    })
}

/// Fetches structured (synced) lyrics for `song_id` via OpenSubsonic `getLyricsBySongId`
/// (with legacy `getLyrics` fallback), and falls back to LRCLIB when Navidrome returns no lyrics.
/// When LRCLIB returns lyrics and the audio file resolves inside one of the caller's library
/// folders without an existing `.lrc` sidecar, saves the sidecar best-effort so Navidrome serves
/// it natively on future plays. Looking up extra word times for existing lyrics requires the
/// listener's permission. Newly written sidecars keep line timing for other Subsonic players.
#[get("/api/client/lyrics?song_id&artist&title", auth: AuthSession, headers: axum::http::HeaderMap)]
pub async fn get_track_lyrics(
    song_id: String,
    artist: Option<String>,
    title: Option<String>,
) -> Result<Vec<TrackLyrics>, ServerFnError> {
    let navi = navidrome_for(&ServerNavidrome, &auth.0, Stage::LibraryCheck)
        .await
        .map_err(failure_error)?;
    read_lyrics(
        &navi,
        &LRCLIB_FETCHER,
        (!is_cross_site_fetch(&headers)).then_some(&auth.0),
        async {
            UserSettings::get(&auth.0.user_id)
                .await
                .is_ok_and(|s| s.lrclib_word_timing)
        },
        song_id,
        artist,
        title,
    )
    .await
}

#[cfg(all(test, feature = "server"))]
mod lyrics_tests;

#[cfg(feature = "server")]
async fn read_lyrics(
    navi: &soulbeet::navidrome::NavidromeClient,
    fetcher: &Arc<LiveExtrasFetcher>,
    sidecar: Option<&crate::auth::UserCtx>,
    allow_timing_lookup: impl std::future::Future<Output = bool>,
    song_id: String,
    artist: Option<String>,
    title: Option<String>,
) -> Result<Vec<TrackLyrics>, ServerFnError> {
    let lyrics = navi
        .get_song_lyrics(&song_id, artist.as_deref(), title.as_deref())
        .await
        .map_err(|e| failure_error(navidrome_failure(Stage::LibraryCheck, &e)))?;

    let mut mapped: Vec<TrackLyrics> = lyrics
        .into_iter()
        .map(word_lyrics::from_navidrome)
        .filter(|entry| !entry.lines.is_empty())
        .collect();

    if !mapped.is_empty() {
        if word_lyrics::wants_words(&mapped) {
            let enrich = async {
                if !allow_timing_lookup.await {
                    return;
                }
                let Ok(Some(song)) = navi.get_native_song(&song_id).await else {
                    return;
                };
                word_lyrics::add_published_words(
                    fetcher,
                    &mut mapped,
                    &song.artist,
                    &song.title,
                    Some(song.duration.round() as u32),
                    false,
                )
                .await;
            };
            let _ = tokio::time::timeout(word_lyrics::WAIT, enrich).await;
        }
        return Ok(mapped);
    }

    // For LRCLIB: native Navidrome track metadata (or query params).
    let native_song = navi.get_native_song(&song_id).await.ok().flatten();
    let eff_artist = native_song
        .as_ref()
        .map(|s| s.artist.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            artist
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        });
    let eff_title = native_song
        .as_ref()
        .map(|s| s.title.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            title
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        });
    let eff_album = native_song
        .as_ref()
        .map(|s| s.album.trim().to_string())
        .filter(|s| !s.is_empty());
    let eff_duration_s = native_song
        .as_ref()
        .filter(|s| s.duration > 0.0)
        .map(|s| s.duration.round() as u32);

    let (Some(eff_artist), Some(eff_title)) = (eff_artist, eff_title) else {
        return Ok(mapped);
    };

    let fetched = match fetcher
        .fetch_lyrics(
            &eff_artist,
            &eff_title,
            eff_album.as_deref(),
            eff_duration_s,
        )
        .await
    {
        Ok(Some(f)) => f,
        Ok(None) => return Ok(vec![]),
        Err(e) => {
            tracing::warn!("LRCLIB fallback failed for song {song_id}: {e}");
            return Ok(vec![]);
        }
    };

    let mut parsed = parse_lrc(
        &fetched.content,
        fetched.synced,
        Some(eff_artist.clone()),
        Some(eff_title.clone()),
    );
    if parsed.lines.is_empty() {
        return Ok(vec![]);
    }

    // Best-effort: cache the .lrc sidecar next to the audio file when safely inside the user's
    // own library folder and not already present. Skip disk writes on cross-site GET requests.
    // Never fail the HTTP response.
    if let Some(ctx) = sidecar {
        if let Some(native) = native_song {
            cache_lrc_sidecar_best_effort(ctx, &native, fetched.content).await;
        }
    }

    if parsed.synced
        && !word_lyrics::apply_lyricsfile(
            &mut parsed,
            fetched.lyricsfile.as_deref(),
            eff_duration_s,
        )
    {
        let enrich = async {
            if allow_timing_lookup.await {
                word_lyrics::add_published_words(
                    fetcher,
                    std::slice::from_mut(&mut parsed),
                    &eff_artist,
                    &eff_title,
                    eff_duration_s,
                    true,
                )
                .await;
            }
        };
        let _ = tokio::time::timeout(word_lyrics::WAIT, enrich).await;
    }
    Ok(vec![parsed])
}

#[cfg(feature = "server")]
async fn cache_lrc_sidecar_best_effort(
    ctx: &crate::auth::UserCtx,
    native: &soulbeet::navidrome::models::NativeSong,
    content: String,
) {
    let user = ctx.id();
    let Ok((audio_path, _)) = paths::local_file_learning(
        &crate::db::DB,
        native,
        crate::config::CONFIG.navidrome_music_path(),
        &user,
    )
    .await
    else {
        return;
    };
    if rules::audio_file(&audio_path).is_err() {
        return;
    }
    let Ok(rows) = PolicyRows::load_in(&crate::db::DB).await else {
        return;
    };
    let (policy_folders, _) = rows.inputs();
    if rules::owning_folders(&audio_path, &policy_folders, &user).is_err() {
        return;
    }
    if is_inside_discovery(&audio_path, &policy_folders) {
        return;
    }
    let pending = DiscoveryTrackRow::pending_for_user_in(&crate::db::DB, &ctx.user_id)
        .await
        .unwrap_or_default();
    for track in &pending {
        if track.song_id.as_deref() == Some(native.id.as_str()) {
            return;
        }
        if tokio::fs::canonicalize(&track.path)
            .await
            .is_ok_and(|p| p == audio_path)
        {
            return;
        }
    }
    let lrc_path = audio_path.with_extension("lrc");
    // Use symlink_metadata (does not follow symlinks) so even a dangling symlink is never
    // overwritten or followed.
    if tokio::fs::symlink_metadata(&lrc_path).await.is_ok() {
        return;
    }
    let write_path = lrc_path.clone();
    let bytes = content.into_bytes();
    match tokio::task::spawn_blocking(move || write_new_file(&write_path, &bytes)).await {
        Ok(Ok(())) => {
            tracing::info!("Cached fetched LRCLIB sidecar at {}", lrc_path.display());
        }
        Ok(Err(e)) => {
            tracing::debug!(
                "Skipped caching LRCLIB sidecar at {}: {}",
                lrc_path.display(),
                e
            );
        }
        Err(e) => {
            tracing::debug!("LRCLIB sidecar write task failed: {}", e);
        }
    }
}

/// Promotes a Pending Discovery track to the permanent library (raising rating >= promote
/// threshold), or affirms a permanent library track.
///
/// Note: `/api/curation/*` endpoints are Dioxus `#[post]` server functions taking a single `req`
/// parameter, so external HTTP clients must send JSON wrapped as `{"req": { ... }}`.
#[post("/api/curation/keep", auth: AuthSession, headers: axum::http::HeaderMap)]
pub async fn curation_keep(req: KeepTrackRequest) -> Result<CurationResult, ServerFnError> {
    let idempotency_key = extract_idempotency_key(&headers);
    if let Some(ref key) = idempotency_key {
        if let Some(cached) = cached_idempotent_curation(&auth.0.user_id, "keep", key) {
            return Ok(cached);
        }
    }
    let guard = Guard::live();
    let effects: Arc<dyn DiscoveryEffects> = Arc::new(LiveDiscovery);
    let result = keep_track_in(&guard, &LiveCurationNavidrome(&ServerNavidrome), &effects, &IMPORT_QUEUE, &auth.0, &req)
        .await
        .map_err(failure_error)?;
    if let Some(key) = idempotency_key {
        store_idempotent_curation(&auth.0.user_id, "keep", key, &result);
    }
    Ok(result)
}

/// Stars or unstars a track. Starring a Pending Discovery track automatically promotes it into
/// the permanent library.
#[post("/api/curation/star", auth: AuthSession, headers: axum::http::HeaderMap)]
pub async fn curation_star(req: StarTrackRequest) -> Result<CurationResult, ServerFnError> {
    let idempotency_key = extract_idempotency_key(&headers);
    if let Some(ref key) = idempotency_key {
        if let Some(cached) = cached_idempotent_curation(&auth.0.user_id, "star", key) {
            return Ok(cached);
        }
    }
    let guard = Guard::live();
    let effects: Arc<dyn DiscoveryEffects> = Arc::new(LiveDiscovery);
    let result = star_track_in(&guard, &LiveCurationNavidrome(&ServerNavidrome), &effects, &IMPORT_QUEUE, &auth.0, &req)
        .await
        .map_err(failure_error)?;
    if let Some(key) = idempotency_key {
        store_idempotent_curation(&auth.0.user_id, "star", key, &result);
    }
    Ok(result)
}

/// Sets a 0–5★ rating on a track, promoting Pending Discovery tracks at or above the promote
/// threshold and removing them at 1★.
#[post("/api/curation/rate", auth: AuthSession, headers: axum::http::HeaderMap)]
pub async fn curation_rate(req: RateTrackRequest) -> Result<CurationResult, ServerFnError> {
    let idempotency_key = extract_idempotency_key(&headers);
    if let Some(ref key) = idempotency_key {
        if let Some(cached) = cached_idempotent_curation(&auth.0.user_id, "rate", key) {
            return Ok(cached);
        }
    }
    let guard = Guard::live();
    let effects: Arc<dyn DiscoveryEffects> = Arc::new(LiveDiscovery);
    let result = rate_track_in(&guard, &LiveCurationNavidrome(&ServerNavidrome), &effects, &IMPORT_QUEUE, &auth.0, &req)
        .await
        .map_err(failure_error)?;
    if let Some(key) = idempotency_key {
        store_idempotent_curation(&auth.0.user_id, "rate", key, &result);
    }
    Ok(result)
}

/// Drops a Pending Discovery track or removes/protects a Permanent Library track through
/// Soulbeet's Multi-Listener Delete Guard.
#[post("/api/curation/drop", auth: AuthSession, headers: axum::http::HeaderMap)]
pub async fn curation_drop(req: DropTrackRequest) -> Result<CurationResult, ServerFnError> {
    let idempotency_key = extract_idempotency_key(&headers);
    if let Some(ref key) = idempotency_key {
        if let Some(cached) = cached_idempotent_curation(&auth.0.user_id, "drop", key) {
            return Ok(cached);
        }
    }
    let guard = Guard::live();
    let outcome =
        drop_track_with_outcome_in(&guard, &LiveCurationNavidrome(&ServerNavidrome), &IMPORT_QUEUE, &auth.0, &req)
            .await
            .map_err(failure_error)?;
    if outcome.result.deleted_from_disk {
        crate::core::scan::spawn_quick_scan(auth.0.id());
    }
    if let Some(pack_slug) = outcome.dropped_seasonal_pack_slug {
        crate::server_fns::discovery::schedule_seasonal_refill(auth.0.user_id.clone(), pack_slug);
    }
    if let Some(key) = idempotency_key {
        store_idempotent_curation(&auth.0.user_id, "drop", key, &outcome.result);
    }
    Ok(outcome.result)
}

/// Previews Soulbeet's Multi-Listener Delete Guard verdict for `song_id` without mutating state.
#[get("/api/curation/guard-preview/{song_id}", auth: AuthSession)]
pub async fn curation_guard_preview(song_id: String) -> Result<DeleteGuardPreview, ServerFnError> {
    let guard = Guard::live();
    guard_preview_in(&guard, &auth.0, &song_id)
        .await
        .map_err(failure_error)
}

/// Previews Soulbeet's Multi-Listener Delete Guard verdict across every track in `album_id`
/// without mutating disk or Navidrome state.
#[get("/api/curation/album-guard-preview/{album_id}", auth: AuthSession)]
pub async fn curation_album_guard_preview(
    album_id: String,
) -> Result<AlbumDeleteGuardPreview, ServerFnError> {
    let guard = Guard::live();
    album_guard_preview_in(&guard, &LiveCurationNavidrome(&ServerNavidrome), &auth.0, &album_id)
        .await
        .map_err(failure_error)
}

/// Deletes an album's tracks from disk and beets through Soulbeet's Multi-Listener Delete Guard.
/// Tracks protected by other household listeners are kept on disk and unstarred/rated 1★ for the
/// caller. Triggers a best-effort Navidrome rescan when any file is removed.
#[post("/api/curation/drop-album", auth: AuthSession, headers: axum::http::HeaderMap)]
pub async fn curation_drop_album(
    req: DropAlbumRequest,
) -> Result<AlbumCurationResult, ServerFnError> {
    let idempotency_key = extract_idempotency_key(&headers);
    if let Some(ref key) = idempotency_key {
        if let Some(cached) = cached_idempotent_album_curation(&auth.0.user_id, "drop-album", key) {
            return Ok(cached);
        }
    }
    let guard = Guard::live();
    let outcome = drop_album_with_outcome_in(
        &guard,
        &LiveCurationNavidrome(&ServerNavidrome),
        &IMPORT_QUEUE,
        &auth.0,
        &req,
    )
    .await
    .map_err(failure_error)?;
    if outcome.result.deleted_tracks > 0 || outcome.result.dropped_discovery_tracks > 0 {
        crate::core::scan::spawn_quick_scan(auth.0.id());
    }
    for pack_slug in outcome.dropped_seasonal_pack_slugs {
        crate::server_fns::discovery::schedule_seasonal_refill(auth.0.user_id.clone(), pack_slug);
    }
    if let Some(key) = idempotency_key {
        store_idempotent_album_curation(&auth.0.user_id, "drop-album", key, &outcome.result);
    }
    Ok(outcome.result)
}

#[cfg(feature = "server")]
mod resume;

#[get("/api/client/resume?expected_user_id", auth: AuthSession)]
pub async fn get_resume_points(
    expected_user_id: String,
) -> Result<Vec<shared::resume::ResumePoint>, ServerFnError> {
    if expected_user_id != auth.0.user_id {
        return Err(forbidden_error("Account changed"));
    }
    let mut conn = crate::db::DB.acquire().await.map_err(server_error)?;
    resume::read(&mut conn, &auth.0.user_id)
        .await
        .map_err(server_error)
}

#[post("/api/client/resume", auth: AuthSession, headers: axum::http::HeaderMap)]
pub async fn save_resume_points(
    expected_user_id: String,
    points: Vec<shared::resume::ResumePoint>,
) -> Result<Vec<shared::resume::ResumePoint>, ServerFnError> {
    if is_cross_site_fetch(&headers) || expected_user_id != auth.0.user_id {
        return Err(forbidden_error("Account changed"));
    }
    let now = chrono::Utc::now().timestamp_millis();
    if points.is_empty()
        || points.len() > shared::resume::CAPACITY
        || points
            .iter()
            .any(|p| !p.valid() || p.played_at_ms > now + 60_000)
    {
        return Err(crate::server_fns::bad_request_error(
            "Invalid playback position",
        ));
    }
    resume::save(&crate::db::DB, &auth.0.user_id, points)
        .await
        .map_err(server_error)
}

#[cfg(all(test, feature = "server"))]
mod tests {
    use super::*;

    #[test]
    fn bootstrap_routes_users_by_auth_even_with_a_public_navidrome_url() {
        let upstream = "http://navidrome:4533";
        let public = Some("https://music.example.com/");
        let proxy =
            soulbeet::NavidromeClient::with_proxy_user(upstream, "Remote-User", "alice").unwrap();
        let password = soulbeet::NavidromeClientBuilder::new()
            .base_url(upstream)
            .username("bob")
            .password("test-pass")
            .build()
            .unwrap();

        let alice = bootstrap_navidrome_session(&proxy, public, None);
        assert_eq!(alice.base_url, crate::navidrome_proxy::PROXY_BASE_PATH);
        assert_eq!(alice.username, "alice");
        assert!(alice.subsonic_token.is_empty() && alice.subsonic_salt.is_empty());

        let bob = bootstrap_navidrome_session(&password, public, None);
        assert_eq!(bob.base_url, "https://music.example.com");
        assert_eq!(bob.username, "bob");
        assert!(!bob.subsonic_token.is_empty() && !bob.subsonic_salt.is_empty());
    }

    #[tokio::test]
    async fn an_account_keeps_its_key_across_restarts_and_shares_it_with_nobody() {
        let install = || async {
            let db = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
            sqlx::query("CREATE TABLE app_config (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
                .execute(&db)
                .await
                .unwrap();
            db
        };
        let (home, other) = (install().await, install().await);
        let id = crate::services::instance_id_in(&home).await.unwrap();
        let anna = account_key(&id, "1");
        let again = crate::services::instance_id_in(&home).await.unwrap();
        assert_eq!(account_key(&again, "1"), anna);
        assert_ne!(account_key(&id, "2"), anna);
        let other = crate::services::instance_id_in(&other).await.unwrap();
        assert_ne!(account_key(&other, "1"), anna, "the first user has the same id everywhere");
        assert!(!anna.contains(&id));
    }

    #[test]
    fn bootstrap_defaults_to_same_origin_proxy_when_public_url_unset() {
        assert_eq!(
            resolve_bootstrap_navidrome_base_url(None),
            "/api/navidrome-proxy"
        );
        assert_eq!(
            resolve_bootstrap_navidrome_base_url(Some("")),
            "/api/navidrome-proxy"
        );
        assert_eq!(
            resolve_bootstrap_navidrome_base_url(Some("   ")),
            "/api/navidrome-proxy"
        );
    }

    #[test]
    fn bootstrap_returns_trimmed_navidrome_public_url_when_configured() {
        assert_eq!(
            resolve_bootstrap_navidrome_base_url(Some("https://music.example.com/")),
            "https://music.example.com"
        );
        assert_eq!(
            resolve_bootstrap_navidrome_base_url(Some("  http://192.168.1.50:4533/nav/  ")),
            "http://192.168.1.50:4533/nav"
        );
    }

    #[test]
    fn detects_internal_navidrome_hostnames() {
        assert!(looks_like_internal_navidrome_url("http://navidrome:4533"));
        assert!(looks_like_internal_navidrome_url(
            "http://host.docker.internal:4533"
        ));
        assert!(looks_like_internal_navidrome_url(
            "http://navidrome.music.svc:4533"
        ));
        assert!(!looks_like_internal_navidrome_url(
            "https://music.example.com"
        ));
        assert!(!looks_like_internal_navidrome_url("http://localhost:4533"));
        assert!(!looks_like_internal_navidrome_url(
            "http://192.168.1.50:4533"
        ));
    }

    #[test]
    fn detects_cross_site_fetch_header_for_lyrics_sidecar_guard() {
        let mut headers = axum::http::HeaderMap::new();
        assert!(!is_cross_site_fetch(&headers));

        for val in ["cross-site", "Cross-Site", "  CROSS-SITE  "] {
            headers.insert("sec-fetch-site", val.parse().unwrap());
            assert!(is_cross_site_fetch(&headers), "expected cross-site for {val}");
        }

        for val in ["same-origin", "same-site", "none", ""] {
            headers.insert("sec-fetch-site", val.parse().unwrap());
            assert!(
                !is_cross_site_fetch(&headers),
                "expected non-cross-site for {val}"
            );
        }
    }
}
