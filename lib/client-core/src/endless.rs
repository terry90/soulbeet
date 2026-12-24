use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use shared::endless::{EndlessFeel, EndlessRequest, EndlessResponse, EndlessTrack};
use shared::recommendation::{SeedRadioRequest, SeedRadioResponse, SeedRadioTrack};
use shared::replaygain::ReplayGainInfo;
use soulbeet_i18n::{Locale, Translator};
use sqlx::SqlitePool;
use tokio::sync::{Mutex, RwLock};

use crate::audio_storage::AudioStorage;
use crate::db;
use crate::error::{CoreError, CoreResult};
use crate::locale::LocaleState;
use crate::models::{LocalTrack, SoulbeetAuth};
use crate::sync;

/// Cursor key persisting cached [`EndlessSettings`] as JSON for instant offline reads.
pub const CURSOR_ENDLESS_SETTINGS_JSON: &str = "endless_settings_json";

const ONLINE_ENDLESS_TIMEOUT: Duration = Duration::from_millis(1500);
const SETTINGS_HTTP_TIMEOUT: Duration = Duration::from_secs(3);

const RECENCY_WEIGHTS: [f32; 5] = [1.0, 0.55, 0.30, 0.15, 0.08];
const SKIP_SONIC_REPULSION: f32 = 0.35;
const SKIP_ARTIST_PENALTY: f32 = 0.35;

const ARTIST_COOLDOWN_WINDOW: usize = 4;
const ALBUM_COOLDOWN_WINDOW: usize = 6;

const DEFAULT_BATCH_SIZE: u32 = 5;
const MIN_BATCH_SIZE: u32 = 1;
const MAX_BATCH_SIZE: u32 = 20;

const DEFAULT_TRIGGER_REMAINING: u32 = 2;
const MIN_TRIGGER_REMAINING: u32 = 1;
const MAX_TRIGGER_REMAINING: u32 = 10;

/// User preferences controlling Endless playback continuation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EndlessSettings {
    pub enabled: bool,
    pub feel: EndlessFeel,
    pub batch_size: u32,
    pub trigger_remaining: u32,
    pub include_discovery: bool,
}

impl Default for EndlessSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            feel: EndlessFeel::Balanced,
            batch_size: DEFAULT_BATCH_SIZE,
            trigger_remaining: DEFAULT_TRIGGER_REMAINING,
            include_discovery: false,
        }
    }
}

impl EndlessSettings {
    pub fn sanitized(mut self) -> Self {
        self.batch_size = self.batch_size.clamp(MIN_BATCH_SIZE, MAX_BATCH_SIZE);
        self.trigger_remaining = self
            .trigger_remaining
            .clamp(MIN_TRIGGER_REMAINING, MAX_TRIGGER_REMAINING);
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiEndlessSync {
    Current,
    Offline,
    Failed,
    Conflict,
    Unavailable,
    Loading,
}

pub use FfiEndlessSync as EndlessSync;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndlessState {
    pub settings: EndlessSettings,
    pub sync: EndlessSync,
}

#[derive(Debug, Deserialize)]
struct ServerEndlessSettingsWire {
    user_id: String,
    #[serde(default)]
    supports_settings_preconditions: bool,
    endless_enabled: bool,
    endless_feel: EndlessFeel,
    endless_batch_size: u32,
    endless_trigger_remaining: u32,
    endless_include_discovery: bool,
}

impl ServerEndlessSettingsWire {
    fn settings(&self) -> EndlessSettings {
        EndlessSettings {
            enabled: self.endless_enabled,
            feel: self.endless_feel,
            batch_size: self.endless_batch_size,
            trigger_remaining: self.endless_trigger_remaining,
            include_discovery: self.endless_include_discovery,
        }
        .sanitized()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct EndlessCache {
    base: EndlessSettings,
    local: EndlessSettings,
}

impl EndlessCache {
    fn confirmed(settings: EndlessSettings) -> Self {
        Self {
            base: settings.clone(),
            local: settings,
        }
    }

    fn state(&self, sync: EndlessSync) -> EndlessState {
        EndlessState {
            settings: self.local.clone(),
            sync,
        }
    }

    // Only the fields the listener touched belong to this edit. A queued edit can
    // arrive with a stale snapshot of every other field.
    fn apply(&mut self, before: &EndlessSettings, after: EndlessSettings) {
        let after = after.sanitized();
        macro_rules! field {
            ($name:ident) => {
                if before.$name != after.$name {
                    if self.local.$name == self.base.$name {
                        self.base.$name = before.$name;
                    }
                    self.local.$name = after.$name;
                }
            };
        }
        field!(enabled);
        field!(feel);
        field!(batch_size);
        field!(trigger_remaining);
        field!(include_discovery);
    }

    // Keep the original base for a conflict until the listener chooses a side.
    fn reconcile(
        &mut self,
        remote: &ServerEndlessSettingsWire,
        use_local: Option<bool>,
    ) -> (serde_json::Value, bool) {
        let mut update = json!({});
        let mut conflict = false;
        let server = remote.settings();
        macro_rules! field {
            ($name:ident) => {{
                let local = self.local.$name;
                let base = self.base.$name;
                let current = server.$name;
                if local == base
                    || local == current
                    || (base != current && use_local == Some(false))
                {
                    self.local.$name = current;
                    self.base.$name = current;
                } else if base != current && use_local.is_none() {
                    conflict = true;
                } else {
                    self.base.$name = current;
                    update[concat!("endless_", stringify!($name))] = json!(local);
                    if remote.supports_settings_preconditions {
                        update[concat!("expected_endless_", stringify!($name))] = json!(current);
                    }
                }
            }};
        }
        field!(enabled);
        field!(feel);
        field!(batch_size);
        field!(trigger_remaining);
        field!(include_discovery);
        (update, conflict)
    }
}

/// Hybrid online + offline Endless continuation, Seed Radio, and Endless settings engine.
#[derive(Clone)]
pub struct EndlessEngine {
    pool: SqlitePool,
    audio_storage: AudioStorage,
    locale: Arc<LocaleState>,
    http: Client,
    soulbeet_base_url: Option<String>,
    soulbeet_auth: Arc<RwLock<Option<SoulbeetAuth>>>,
    settings_lock: Arc<Mutex<()>>,
    offline_only: Arc<AtomicBool>,
    playback_mirror: Arc<RwLock<Option<(String, EndlessSettings)>>>,
}

impl EndlessEngine {
    pub fn new(
        pool: SqlitePool,
        http: Client,
        soulbeet_base_url: Option<String>,
        soulbeet_auth: Arc<RwLock<Option<SoulbeetAuth>>>,
    ) -> Self {
        Self {
            pool,
            audio_storage: AudioStorage::default(),
            locale: Arc::new(LocaleState::default()),
            http,
            soulbeet_base_url,
            soulbeet_auth,
            settings_lock: Arc::new(Mutex::new(())),
            offline_only: Arc::new(AtomicBool::new(false)),
            playback_mirror: Arc::new(RwLock::new(None)),
        }
    }

    pub(crate) fn with_offline_only(mut self, flag: Arc<AtomicBool>) -> Self {
        self.offline_only = flag;
        self
    }

    pub(crate) fn with_audio_storage(mut self, audio_storage: AudioStorage) -> Self {
        self.audio_storage = audio_storage;
        self
    }

    pub(crate) fn with_locale_state(mut self, locale: Arc<LocaleState>) -> Self {
        self.locale = locale;
        self
    }

    pub fn active_locale(&self) -> soulbeet_i18n::Locale {
        self.locale.active()
    }

    fn base_url(&self) -> Option<&str> {
        self.soulbeet_base_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.trim_end_matches('/'))
    }

    async fn attach_auth(&self, req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        if let Some(auth) = self.soulbeet_auth.read().await.as_ref() {
            let (name, val) = auth.header_name_and_value();
            req.header(name, val)
        } else {
            req
        }
    }

    fn cursor_key(&self, kind: &str, identity: &str) -> String {
        let mut hash = Sha256::new();
        hash.update(self.base_url().unwrap_or_default());
        hash.update([0]);
        hash.update(identity);
        format!("endless_{kind}_{:x}", hash.finalize())
    }

    async fn load_account_cache(&self, user: &str) -> CoreResult<Option<EndlessCache>> {
        db::get_cursor(&self.pool, &self.cursor_key("account", user))
            .await?
            .map(|value| serde_json::from_str(&value).map_err(Into::into))
            .transpose()
    }

    async fn load_cached_settings(&self) -> CoreResult<EndlessSettings> {
        if self.base_url().is_some() {
            if let Some(auth) = self.soulbeet_auth.read().await.as_ref() {
                let key = self.cursor_key("session", &auth.header_name_and_value().1);
                if let Some(user) = db::get_cursor(&self.pool, &key).await? {
                    if let Some(cache) = self.load_account_cache(&user).await? {
                        return Ok(cache.local);
                    }
                }
                if let Some((owner, previous)) = self.playback_mirror.read().await.as_ref() {
                    if owner == &key {
                        return Ok(previous.clone());
                    }
                }
            }
            return Ok(EndlessSettings::default());
        }
        if let Some(settings) = self.direct_settings().await? {
            return Ok(settings);
        }
        Ok(self
            .playback_mirror
            .read()
            .await
            .as_ref()
            .map(|(_, settings)| settings.clone())
            .unwrap_or_default())
    }

    async fn direct_settings(&self) -> CoreResult<Option<EndlessSettings>> {
        db::get_cursor(&self.pool, CURSOR_ENDLESS_SETTINGS_JSON)
            .await?
            .map(|raw| {
                serde_json::from_str::<EndlessSettings>(&raw)
                    .map(EndlessSettings::sanitized)
                    .map_err(Into::into)
            })
            .transpose()
    }

    /// Generates the next batch of Endless tracks.
    ///
    /// When online and configured against a Soulbeet server, attempts `POST /api/endless/next`
    /// with a 1.5-second timeout; on timeout, network error, non-2xx HTTP status, or offline mode,
    /// runs [`endless_next_local`] directly against the local SQLite mirror. A clean HTTP 200
    /// response is returned as-is even when `tracks` is empty.
    pub async fn endless_next(
        &self,
        req: EndlessRequest,
        offline_only: bool,
    ) -> CoreResult<EndlessResponse> {
        let mut locally_excluded = db::locally_dropped_song_ids(&self.pool)
            .await
            .unwrap_or_default();
        if let Ok(disliked) = db::locally_disliked_song_ids(&self.pool).await {
            locally_excluded.extend(disliked);
        }

        if !offline_only {
            if let Some(base) = self.base_url() {
                let mut online_req = req.clone();
                if !locally_excluded.is_empty() {
                    let mut existing: HashSet<String> =
                        online_req.exclude_song_ids.iter().cloned().collect();
                    for excluded_id in &locally_excluded {
                        if existing.insert(excluded_id.clone()) {
                            online_req.exclude_song_ids.push(excluded_id.clone());
                        }
                    }
                }
                let url = format!("{base}/api/endless/next");
                let builder = self
                    .http
                    .post(&url)
                    .timeout(ONLINE_ENDLESS_TIMEOUT)
                    .json(&json!({ "req": &online_req }));
                let auth_req = self.attach_auth(builder).await;
                match auth_req.send().await {
                    Ok(resp) if resp.status().is_success() => {
                        match resp.json::<EndlessResponse>().await {
                            Ok(mut parsed) => {
                                if !locally_excluded.is_empty() {
                                    parsed
                                        .tracks
                                        .retain(|t| !locally_excluded.contains(&t.song_id));
                                }
                                return Ok(parsed);
                            }
                            Err(err) => {
                                tracing::debug!(
                                    "failed to parse /api/endless/next response; falling back to local: {err}"
                                );
                            }
                        }
                    }
                    Ok(resp) => {
                        tracing::debug!(
                            status = resp.status().as_u16(),
                            "online /api/endless/next returned non-success; falling back to local"
                        );
                    }
                    Err(err) => {
                        tracing::debug!(
                            "online /api/endless/next timed out or failed; falling back to local: {err}"
                        );
                    }
                }
            }
        }

        let cached = self.load_cached_settings().await.unwrap_or_default();
        let mut local_req = req;
        if local_req.feel.is_none() {
            local_req.feel = Some(cached.feel);
        }
        if local_req.count.is_none() {
            local_req.count = Some(cached.batch_size as usize);
        }
        if local_req.include_discovery.is_none() {
            local_req.include_discovery = Some(cached.include_discovery);
        }

        let excluded = self
            .audio_storage
            .offline_exclusions(&self.pool, offline_only)
            .await?;
        endless_next_filtered(
            &self.pool,
            excluded.as_deref(),
            local_req,
            self.active_locale(),
        )
        .await
    }

    /// Starts an instant radio station from either a seed track ID or a seed artist name.
    ///
    /// Online (1.5s timeout): calls `POST /api/radio/start` and maps `owned_tracks` into
    /// `Vec<EndlessTrack>`. A successful empty station stays empty, since the server
    /// may have excluded a song still eligible in the local mirror.
    /// Offline / fallback: seeds [`endless_next_local`] from the song ID or up to 3 local tracks
    /// by the artist (respecting `user_rating != 1` and `offline_only`).
    pub async fn start_radio(
        &self,
        seed_song_id: Option<String>,
        seed_artist: Option<String>,
        limit: usize,
        offline_only: bool,
    ) -> CoreResult<Vec<EndlessTrack>> {
        let normalized_song = seed_song_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let normalized_artist = seed_artist
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);

        if normalized_song.is_none() && normalized_artist.is_none() {
            return Err(CoreError::InvalidInput(
                "either seed_song_id or seed_artist must be provided".into(),
            ));
        }

        let effective_limit = if limit == 0 { 20 } else { limit.clamp(1, 50) };
        let mut locally_excluded = db::locally_dropped_song_ids(&self.pool)
            .await
            .unwrap_or_default();
        if let Ok(disliked) = db::locally_disliked_song_ids(&self.pool).await {
            locally_excluded.extend(disliked);
        }

        let t = Translator(self.active_locale());
        if !offline_only {
            if let Some(base) = self.base_url() {
                let url = format!("{base}/api/radio/start");
                let payload = SeedRadioRequest {
                    seed_song_id: normalized_song.clone(),
                    seed_artist: normalized_artist.clone(),
                    seed_track: None,
                    seed_artist_mbid: None,
                    limit: Some(effective_limit),
                };
                let builder = self
                    .http
                    .post(&url)
                    .timeout(ONLINE_ENDLESS_TIMEOUT)
                    .json(&json!({ "req": payload }));
                let auth_req = self.attach_auth(builder).await;
                match auth_req.send().await {
                    Ok(resp) if resp.status().is_success() => {
                        match resp.json::<SeedRadioResponse>().await {
                            Ok(parsed) => {
                                let filtered: Vec<EndlessTrack> = parsed
                                    .owned_tracks
                                    .into_iter()
                                    .filter(|t| !locally_excluded.contains(&t.song_id))
                                    .take(effective_limit)
                                    .map(|track| seed_radio_track_to_endless(track, t))
                                    .collect();
                                return Ok(filtered);
                            }
                            Err(err) => {
                                tracing::debug!(
                                    "failed to parse /api/radio/start response; falling back to local: {err}"
                                );
                            }
                        }
                    }
                    Ok(resp) => {
                        tracing::debug!(
                            status = resp.status().as_u16(),
                            "online /api/radio/start returned non-success; falling back to local"
                        );
                    }
                    Err(err) => {
                        tracing::debug!(
                            "online /api/radio/start timed out or failed; falling back to local: {err}"
                        );
                    }
                }
            }
        }

        let settings = self.load_cached_settings().await.unwrap_or_default();
        let excluded = self
            .audio_storage
            .offline_exclusions(&self.pool, offline_only)
            .await?;

        if let Some(song_id) = normalized_song {
            let eligible_seed = load_eligible_track_by_id(
                &self.pool,
                &song_id,
                excluded.as_deref(),
                settings.include_discovery,
            )
            .await?;

            let mut out = Vec::with_capacity(effective_limit);
            if let Some(seed_track) = eligible_seed {
                out.push(local_track_to_endless(
                    &seed_track,
                    t.endless_reason_radio_seed(),
                    1.0,
                ));
            }
            let remaining = effective_limit.saturating_sub(out.len());
            if remaining > 0 {
                let resp = endless_next_filtered(
                    &self.pool,
                    excluded.as_deref(),
                    EndlessRequest {
                        recent_played_ids: vec![song_id],
                        recent_skipped_ids: Vec::new(),
                        exclude_song_ids: Vec::new(),
                        feel: Some(settings.feel),
                        count: Some(remaining),
                        include_discovery: Some(settings.include_discovery),
                    },
                    self.active_locale(),
                )
                .await?;
                out.extend(resp.tracks);
            }
            out.truncate(effective_limit);
            return Ok(out);
        }

        let artist_name = normalized_artist.expect("checked non-empty above");
        let artist_seeds = load_artist_seed_tracks(
            &self.pool,
            &artist_name,
            excluded.as_deref(),
            settings.include_discovery,
            3,
        )
        .await?;
        if artist_seeds.is_empty() {
            return Ok(Vec::new());
        }

        let seed_ids: Vec<String> = artist_seeds.iter().map(|t| t.id.clone()).collect();
        let mut out = Vec::with_capacity(effective_limit);
        let mut seen_ids = HashSet::with_capacity(effective_limit);

        if let Some(first) = artist_seeds.first() {
            seen_ids.insert(first.id.clone());
            out.push(local_track_to_endless(
                first,
                t.endless_reason_artist_radio(),
                1.0,
            ));
        }

        let remaining = effective_limit.saturating_sub(out.len());
        if remaining > 0 {
            let resp = endless_next_filtered(
                &self.pool,
                excluded.as_deref(),
                EndlessRequest {
                    recent_played_ids: seed_ids,
                    recent_skipped_ids: Vec::new(),
                    exclude_song_ids: Vec::new(),
                    feel: Some(settings.feel),
                    count: Some(remaining),
                    include_discovery: Some(settings.include_discovery),
                },
                self.active_locale(),
            )
            .await?;
            for track in resp.tracks {
                if seen_ids.insert(track.song_id.clone()) {
                    out.push(track);
                }
            }
        }

        // On tiny libraries where few non-seed tracks exist, backfill with the remaining
        // eligible seed tracks from the requested artist so the station stays populated.
        if out.len() < effective_limit {
            for extra in artist_seeds.iter().skip(1) {
                if out.len() >= effective_limit {
                    break;
                }
                if seen_ids.insert(extra.id.clone()) {
                    out.push(local_track_to_endless(
                        extra,
                        t.endless_reason_artist_radio(),
                        0.9,
                    ));
                }
            }
        }

        out.truncate(effective_limit);
        Ok(out)
    }

    /// Reads never submit a pending edit. Reconnect and explicit retries opt in to replay.
    pub async fn sync_endless_settings(
        &self,
        previous: EndlessSettings,
        edit: Option<EndlessSettings>,
        replay: bool,
        use_local: Option<bool>,
        offline_only: bool,
    ) -> CoreResult<EndlessState> {
        let original_auth = self.soulbeet_auth.read().await.clone();
        let _guard = self.settings_lock.lock().await;
        let previous = previous.sanitized();
        let Some(base) = self.base_url() else {
            let settings = self
                .direct_settings()
                .await?
                .unwrap_or_else(|| previous.clone());
            let mut cache = EndlessCache::confirmed(settings);
            if let Some(next) = edit {
                cache.apply(&previous, next);
                if cache.local != cache.base {
                    db::set_cursor(
                        &self.pool,
                        CURSOR_ENDLESS_SETTINGS_JSON,
                        &serde_json::to_string(&cache.local)?,
                    )
                    .await?;
                }
            }
            *self.playback_mirror.write().await = Some((String::new(), cache.local.clone()));
            return Ok(cache.state(EndlessSync::Current));
        };

        // Pin both requests to the same credential, including during password rotation.
        let auth = self.soulbeet_auth.read().await;
        let unavailable = EndlessState {
            settings: previous.clone(),
            sync: EndlessSync::Unavailable,
        };
        if *auth != original_auth {
            return Ok(unavailable);
        }
        let Some(auth) = auth.as_ref() else {
            return Ok(unavailable);
        };
        let (header, token) = auth.header_name_and_value();
        let session = self.cursor_key("session", &token);
        let known_user = db::get_cursor(&self.pool, &session).await?;
        let mut cached = match &known_user {
            Some(user) => self.load_account_cache(user).await?,
            None => None,
        };
        // An older installation can start offline before its first account-bound
        // read. Use the platform mirror for playback without guessing a server base.
        if cached.is_none() {
            *self.playback_mirror.write().await = Some((session.clone(), previous.clone()));
        }
        let url = format!("{base}/api/settings");
        let request = |req: reqwest::RequestBuilder| {
            req.header(header, &token).timeout(SETTINGS_HTTP_TIMEOUT)
        };
        let send = edit.is_some() || replay || use_local.is_some();
        if let (Some(user), Some(cache), Some(next)) = (&known_user, &mut cached, &edit) {
            let old = cache.clone();
            cache.apply(&previous, next.clone());
            if *cache != old {
                db::set_cursor(
                    &self.pool,
                    &self.cursor_key("account", user),
                    &serde_json::to_string(cache)?,
                )
                .await?;
            }
        }
        if offline_only || self.offline_only.load(Ordering::SeqCst) {
            return Ok(cached
                .map(|cache| cache.state(EndlessSync::Offline))
                .unwrap_or(unavailable));
        }

        let fetch = async {
            request(self.http.get(&url))
                .send()
                .await?
                .error_for_status()?
                .json::<ServerEndlessSettingsWire>()
                .await
        };
        let remote = match fetch.await {
            Ok(remote) if !remote.user_id.is_empty() => remote,
            _ => {
                return Ok(cached
                    .map(|cache| cache.state(EndlessSync::Failed))
                    .unwrap_or(unavailable))
            }
        };
        if known_user
            .as_ref()
            .is_some_and(|user| user != &remote.user_id)
        {
            return Ok(unavailable);
        }
        let key = self.cursor_key("account", &remote.user_id);
        if known_user.is_none() {
            cached = self.load_account_cache(&remote.user_id).await?;
            db::set_cursor(&self.pool, &session, &remote.user_id).await?;
        }
        let mut cache = cached
            .clone()
            .unwrap_or_else(|| EndlessCache::confirmed(remote.settings()));
        if known_user.is_none() || cached.is_none() {
            if let Some(next) = edit {
                cache.apply(&previous, next);
            }
        }
        let (mut update, conflict) = cache.reconcile(&remote, use_local);
        if cached.as_ref() != Some(&cache) {
            db::set_cursor(&self.pool, &key, &serde_json::to_string(&cache)?).await?;
        }
        if conflict {
            return Ok(cache.state(EndlessSync::Conflict));
        }
        if cache.base == cache.local {
            return Ok(cache.state(EndlessSync::Current));
        }
        if !send {
            return Ok(cache.state(EndlessSync::Failed));
        }

        if self.offline_only.load(Ordering::SeqCst) {
            return Ok(cache.state(EndlessSync::Offline));
        }
        update["expected_user_id"] = json!(remote.user_id);
        let response = request(self.http.post(url))
            .json(&json!({ "update": update }))
            .send()
            .await;
        let response = match response {
            Ok(r) if r.status().is_success() => r,
            Ok(r) if r.status() == reqwest::StatusCode::CONFLICT => {
                return Ok(cache.state(EndlessSync::Conflict));
            }
            _ => return Ok(cache.state(EndlessSync::Failed)),
        };
        let Ok(saved) = response.json::<ServerEndlessSettingsWire>().await else {
            return Ok(cache.state(EndlessSync::Failed));
        };
        if saved.user_id != remote.user_id {
            return Ok(cache.state(EndlessSync::Failed));
        }
        cache.reconcile(&saved, None);
        if cache.base != cache.local {
            return Ok(cache.state(EndlessSync::Failed));
        }
        db::set_cursor(&self.pool, &key, &serde_json::to_string(&cache)?).await?;
        Ok(cache.state(EndlessSync::Current))
    }

    /// Reports whether sonic analysis / offline sonic neighbor data is available.
    pub async fn is_sonic_available(&self) -> CoreResult<bool> {
        if let Some(raw) = db::get_cursor(&self.pool, sync::CURSOR_SONIC_AVAILABLE).await? {
            let trimmed = raw.trim();
            if trimmed == "1" || trimmed.eq_ignore_ascii_case("true") {
                return Ok(true);
            }
            if trimmed == "0" || trimmed.eq_ignore_ascii_case("false") {
                return Ok(false);
            }
        }
        db::has_any_sonic_neighbors(&self.pool).await
    }
}

/// Offline-first local Endless continuation engine backed by SQLite `tracks`,
/// `offline_downloads`, `discovery_tracks`, `track_sonic_neighbors`, and `track_sonic_meta`.
pub async fn endless_next_local(
    pool: &SqlitePool,
    offline_only: bool,
    req: EndlessRequest,
) -> CoreResult<EndlessResponse> {
    let excluded = AudioStorage::default()
        .offline_exclusions(pool, offline_only)
        .await?;
    endless_next_filtered(pool, excluded.as_deref(), req, Locale::En).await
}

async fn endless_next_filtered(
    pool: &SqlitePool,
    offline_exclusions: Option<&str>,
    req: EndlessRequest,
    locale: Locale,
) -> CoreResult<EndlessResponse> {
    let seed = {
        let bytes = uuid::Uuid::new_v4().as_u128();
        let mixed = (bytes as u64) ^ ((bytes >> 64) as u64);
        if mixed == 0 {
            0x9E37_79B9_7F4A_7C15
        } else {
            mixed
        }
    };
    endless_next_local_with_seed_and_locale(pool, offline_exclusions, req, seed, locale).await
}

#[cfg(test)]
async fn endless_next_local_with_seed(
    pool: &SqlitePool,
    offline_exclusions: Option<&str>,
    req: EndlessRequest,
    rng_seed: u64,
) -> CoreResult<EndlessResponse> {
    endless_next_local_with_seed_and_locale(pool, offline_exclusions, req, rng_seed, Locale::En)
        .await
}

async fn endless_next_local_with_seed_and_locale(
    pool: &SqlitePool,
    offline_exclusions: Option<&str>,
    req: EndlessRequest,
    rng_seed: u64,
    locale: Locale,
) -> CoreResult<EndlessResponse> {
    let t = Translator(locale);
    let feel = req.feel.unwrap_or(EndlessFeel::Balanced);
    let requested_count = req.count.unwrap_or(DEFAULT_BATCH_SIZE as usize);
    if requested_count == 0 {
        return Ok(EndlessResponse {
            tracks: Vec::new(),
            feel,
            used_sonic: false,
        });
    }
    let count = requested_count.clamp(1, 50);
    let include_discovery = req.include_discovery.unwrap_or(false);

    // 1. Load all local candidate tracks (joining offline_downloads when offline_only == true)
    //    and hydrate pending discovery flags across tracks/discovery_tracks/paths.
    let mut all_tracks = load_candidate_tracks(pool, offline_exclusions).await?;
    db::hydrate_tracks_discovery_flags(pool, &mut all_tracks).await?;

    // Compute per-artist library affinity from non-1-star tracks before filtering exclusions.
    let artist_affinity = compute_artist_affinity(&all_tracks);

    // 2. Build hard exclusion set (never relaxed).
    let mut exclude_ids: HashSet<String> = HashSet::with_capacity(
        req.exclude_song_ids.len() + req.recent_played_ids.len() + req.recent_skipped_ids.len(),
    );
    for id in req
        .exclude_song_ids
        .iter()
        .chain(req.recent_played_ids.iter())
        .chain(req.recent_skipped_ids.iter())
    {
        let trimmed = id.trim();
        if !trimmed.is_empty() {
            exclude_ids.insert(trimmed.to_string());
        }
    }
    exclude_ids.extend(db::locally_dropped_song_ids(pool).await?);
    exclude_ids.extend(db::locally_disliked_song_ids(pool).await?);

    let candidates: Vec<LocalTrack> = all_tracks
        .into_iter()
        .filter(|t| {
            t.user_rating != 1
                && !exclude_ids.contains(&t.id)
                && (include_discovery || !t.is_discovery)
        })
        .collect();

    if candidates.is_empty() {
        return Ok(EndlessResponse {
            tracks: Vec::new(),
            feel,
            used_sonic: false,
        });
    }

    // 3. Load seed tracks (recent played + recent skipped) for metadata, cooldowns, and sonic lookup.
    let recent_played_window: Vec<String> = req
        .recent_played_ids
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .take(RECENCY_WEIGHTS.len())
        .map(ToString::to_string)
        .collect();
    let recent_skipped_window: Vec<String> = req
        .recent_skipped_ids
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .take(5)
        .map(ToString::to_string)
        .collect();

    let mut seed_lookup_ids: Vec<String> =
        Vec::with_capacity(recent_played_window.len() + recent_skipped_window.len());
    seed_lookup_ids.extend(recent_played_window.iter().cloned());
    seed_lookup_ids.extend(recent_skipped_window.iter().cloned());

    let seed_tracks_list = db::get_tracks_by_ids(pool, &seed_lookup_ids).await?;
    let seed_tracks_by_id: HashMap<String, LocalTrack> = seed_tracks_list
        .into_iter()
        .map(|t| (t.id.clone(), t))
        .collect();

    // 4. Load sonic neighbor edges for recent played & skipped seeds.
    let neighbors_map = db::get_sonic_neighbors_for_songs(pool, &seed_lookup_ids).await?;

    let mut pos_sonic_accum: HashMap<String, f32> = HashMap::new();
    let mut pos_weight_sum: f32 = 0.0;
    for (idx, played_id) in recent_played_window.iter().enumerate() {
        let w = RECENCY_WEIGHTS[idx];
        if let Some(edges) = neighbors_map.get(played_id) {
            if !edges.is_empty() {
                pos_weight_sum += w;
                for (neighbor_id, sim) in edges {
                    if sim.is_finite() {
                        *pos_sonic_accum.entry(neighbor_id.clone()).or_insert(0.0) +=
                            w * sim.clamp(-1.0, 1.0);
                    }
                }
            }
        }
    }

    let mut neg_sonic_accum: HashMap<String, f32> = HashMap::new();
    for skipped_id in &recent_skipped_window {
        if let Some(edges) = neighbors_map.get(skipped_id) {
            for (neighbor_id, sim) in edges {
                if sim.is_finite() && *sim > 0.0 {
                    *neg_sonic_accum.entry(neighbor_id.clone()).or_insert(0.0) +=
                        SKIP_SONIC_REPULSION * sim.clamp(0.0, 1.0);
                }
            }
        }
    }

    let candidate_ids_set: HashSet<&str> = candidates.iter().map(|c| c.id.as_str()).collect();
    let used_sonic = pos_weight_sum > 0.0
        && pos_sonic_accum
            .keys()
            .any(|nid| candidate_ids_set.contains(nid.as_str()));

    // 5. Load sonic metadata (BPM, Camelot key, energy) for primary seed + candidates.
    let primary_seed_id = recent_played_window.first().cloned();
    let sonic_meta_map = if let Some(ref primary_id) = primary_seed_id {
        let mut meta_ids = Vec::with_capacity(candidates.len() + 1);
        meta_ids.push(primary_id.clone());
        meta_ids.extend(candidates.iter().map(|c| c.id.clone()));
        db::get_sonic_meta_for_songs(pool, &meta_ids).await?
    } else {
        HashMap::new()
    };
    let primary_meta = primary_seed_id
        .as_deref()
        .and_then(|id| sonic_meta_map.get(id));

    // 6. Build seed genre profile, weighted average year, and skipped-artist cooldown set.
    let mut seed_genres: HashMap<String, f32> = HashMap::new();
    let mut seed_genre_weight_total: f32 = 0.0;
    let mut year_weighted_sum: f64 = 0.0;
    let mut year_weight_total: f64 = 0.0;
    for (idx, played_id) in recent_played_window.iter().enumerate() {
        let w = RECENCY_WEIGHTS[idx];
        if let Some(track) = seed_tracks_by_id.get(played_id) {
            if let Some(genre) = track.genre.as_deref() {
                let tokens = tokenize_genre(genre);
                if !tokens.is_empty() {
                    seed_genre_weight_total += w;
                    for tok in tokens {
                        *seed_genres.entry(tok).or_insert(0.0) += w;
                    }
                }
            }
            if let Some(y) = track.year.filter(|&y| (1900..=2100).contains(&y)) {
                year_weighted_sum += (y as f64) * (w as f64);
                year_weight_total += w as f64;
            }
        }
    }
    let avg_seed_year = if year_weight_total > 0.0 {
        Some((year_weighted_sum / year_weight_total) as f32)
    } else {
        None
    };

    let mut skipped_artists: HashSet<String> = HashSet::new();
    for skipped_id in &recent_skipped_window {
        if let Some(track) = seed_tracks_by_id.get(skipped_id) {
            let norm = normalize_key(&track.artist_name);
            if !norm.is_empty() {
                skipped_artists.insert(norm);
            }
        }
    }

    // 7. Score every eligible candidate.
    let mut scored: Vec<ScoredCandidate> = Vec::with_capacity(candidates.len());
    for track in candidates {
        let raw_sonic = if used_sonic {
            (pos_sonic_accum.get(&track.id).copied().unwrap_or(0.0) / pos_weight_sum)
                .clamp(0.0, 1.0)
        } else {
            0.0
        };
        let skip_repulsion = neg_sonic_accum.get(&track.id).copied().unwrap_or(0.0);

        let flow_score = primary_meta.and_then(|seed_m| {
            sonic_meta_map
                .get(&track.id)
                .and_then(|cand_m| compute_flow_score(seed_m, cand_m))
        });

        let genre_score = if seed_genre_weight_total > 0.0 {
            track
                .genre
                .as_deref()
                .map(|g| compute_genre_score(g, &seed_genres, seed_genre_weight_total))
                .unwrap_or(0.0)
        } else {
            0.0
        };

        let artist_norm = normalize_key(&track.artist_name);
        let is_skipped_artist = !artist_norm.is_empty() && skipped_artists.contains(&artist_norm);
        let artist_score = artist_affinity.get(&artist_norm).copied().unwrap_or(0.0);

        let era_score = match (avg_seed_year, track.year) {
            (Some(seed_y), Some(cand_y)) if (1900..=2100).contains(&cand_y) => {
                compute_era_score(seed_y, cand_y as f32)
            }
            _ => 0.0,
        };

        let taste_score = compute_taste_score(&track, feel);

        let mut base_score = blend_scores(
            used_sonic,
            raw_sonic,
            flow_score,
            genre_score,
            artist_score,
            era_score,
            taste_score,
        );
        base_score -= skip_repulsion;
        if is_skipped_artist {
            base_score -= SKIP_ARTIST_PENALTY;
        }

        let reason_label = pick_reason_label(
            used_sonic,
            raw_sonic,
            flow_score.unwrap_or(0.0),
            genre_score,
            era_score,
            &track,
            t,
        );

        scored.push(ScoredCandidate {
            artist_key: artist_norm,
            album_key: normalize_key(&track.album_name),
            is_skipped_artist,
            score: base_score,
            reason_label,
            track,
        });
    }

    // Sort descending by score (deterministic tie-break on track.id).
    scored.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| a.track.id.cmp(&b.track.id))
    });

    // 8. Initialize artist & album cooldown windows from recent_played_ids.
    //    `front` is most recent; we check the first N entries.
    let mut recent_artists: VecDeque<String> = VecDeque::with_capacity(ARTIST_COOLDOWN_WINDOW);
    let mut recent_albums: VecDeque<String> = VecDeque::with_capacity(ALBUM_COOLDOWN_WINDOW);
    for played_id in req.recent_played_ids.iter().take(ALBUM_COOLDOWN_WINDOW) {
        if let Some(t) = seed_tracks_by_id.get(played_id.trim()) {
            let ak = normalize_key(&t.artist_name);
            if !ak.is_empty() && recent_artists.len() < ARTIST_COOLDOWN_WINDOW {
                recent_artists.push_back(ak);
            }
            let alb = normalize_key(&t.album_name);
            if !alb.is_empty() && recent_albums.len() < ALBUM_COOLDOWN_WINDOW {
                recent_albums.push_back(alb);
            }
        }
    }

    let (top_k, temperature) = feel_sampling_params(feel);
    let mut rng = XorShift64::new(rng_seed);
    let mut picked_indices: HashSet<usize> = HashSet::with_capacity(count);
    let mut selected: Vec<EndlessTrack> = Vec::with_capacity(count);

    for _ in 0..count {
        let pool_indices = select_pool_with_cooldown_relaxation(
            &scored,
            &picked_indices,
            &recent_artists,
            &recent_albums,
            top_k,
        );
        if pool_indices.is_empty() {
            break;
        }
        let chosen_idx = sample_softmax(&scored, &pool_indices, temperature, &mut rng);
        picked_indices.insert(chosen_idx);

        let chosen = &scored[chosen_idx];
        if !chosen.artist_key.is_empty() {
            recent_artists.push_front(chosen.artist_key.clone());
            recent_artists.truncate(ARTIST_COOLDOWN_WINDOW);
        }
        if !chosen.album_key.is_empty() {
            recent_albums.push_front(chosen.album_key.clone());
            recent_albums.truncate(ALBUM_COOLDOWN_WINDOW);
        }

        selected.push(local_track_to_endless(
            &chosen.track,
            chosen.reason_label,
            chosen.score,
        ));
    }

    Ok(EndlessResponse {
        tracks: selected,
        feel,
        used_sonic,
    })
}

struct ScoredCandidate {
    track: LocalTrack,
    artist_key: String,
    album_key: String,
    is_skipped_artist: bool,
    score: f32,
    reason_label: &'static str,
}

fn select_pool_with_cooldown_relaxation(
    scored: &[ScoredCandidate],
    picked: &HashSet<usize>,
    recent_artists: &VecDeque<String>,
    recent_albums: &VecDeque<String>,
    top_k: usize,
) -> Vec<usize> {
    // Progressive relaxation levels:
    // (artist_window, album_window, enforce_skipped_artist)
    const PASSES: [(usize, usize, bool); 5] = [
        (ARTIST_COOLDOWN_WINDOW, ALBUM_COOLDOWN_WINDOW, true),
        (ARTIST_COOLDOWN_WINDOW, 2, true),
        (2, 0, true),
        (1, 0, false),
        (0, 0, false),
    ];

    for (artist_win, album_win, check_skipped) in PASSES {
        let mut pool = Vec::with_capacity(top_k.min(scored.len()));
        for (idx, cand) in scored.iter().enumerate() {
            if picked.contains(&idx) {
                continue;
            }
            if check_skipped && cand.is_skipped_artist {
                continue;
            }
            if artist_win > 0
                && !cand.artist_key.is_empty()
                && recent_artists
                    .iter()
                    .take(artist_win)
                    .any(|a| a == &cand.artist_key)
            {
                continue;
            }
            if album_win > 0
                && !cand.album_key.is_empty()
                && recent_albums
                    .iter()
                    .take(album_win)
                    .any(|al| al == &cand.album_key)
            {
                continue;
            }
            pool.push(idx);
            if pool.len() >= top_k {
                break;
            }
        }
        if !pool.is_empty() {
            return pool;
        }
    }
    Vec::new()
}

fn feel_sampling_params(feel: EndlessFeel) -> (usize, f32) {
    match feel {
        EndlessFeel::Tight => (12, 0.08),
        EndlessFeel::Balanced => (30, 0.22),
        EndlessFeel::Adventurous => (60, 0.45),
    }
}

fn sample_softmax(
    scored: &[ScoredCandidate],
    pool_indices: &[usize],
    temperature: f32,
    rng: &mut XorShift64,
) -> usize {
    if pool_indices.len() == 1 {
        return pool_indices[0];
    }
    let max_score = pool_indices
        .iter()
        .map(|&i| scored[i].score)
        .fold(f32::NEG_INFINITY, f32::max);
    let temp = temperature.max(1e-3);

    let mut weights: Vec<f64> = Vec::with_capacity(pool_indices.len());
    let mut total: f64 = 0.0;
    for &idx in pool_indices {
        let delta = ((scored[idx].score - max_score) / temp).clamp(-40.0, 0.0) as f64;
        let w = delta.exp();
        total += w;
        weights.push(w);
    }

    if !total.is_finite() || total <= 0.0 {
        return pool_indices[0];
    }

    let mut draw = rng.next_f64() * total;
    for (&idx, &w) in pool_indices.iter().zip(weights.iter()) {
        draw -= w;
        if draw <= 0.0 {
            return idx;
        }
    }
    *pool_indices.last().unwrap_or(&pool_indices[0])
}

fn blend_scores(
    used_sonic: bool,
    raw_sonic: f32,
    flow_score: Option<f32>,
    genre_score: f32,
    artist_score: f32,
    era_score: f32,
    taste_score: f32,
) -> f32 {
    let mut weighted_sum = 0.0f32;
    let mut weight_total = 0.0f32;

    if used_sonic {
        weighted_sum += 0.52 * raw_sonic;
        weight_total += 0.52;
        if let Some(flow) = flow_score {
            weighted_sum += 0.14 * flow;
            weight_total += 0.14;
        }
        weighted_sum += 0.14 * genre_score;
        weight_total += 0.14;
        weighted_sum += 0.06 * artist_score;
        weight_total += 0.06;
        weighted_sum += 0.06 * era_score;
        weight_total += 0.06;
        weighted_sum += 0.08 * taste_score;
        weight_total += 0.08;
    } else {
        if let Some(flow) = flow_score {
            weighted_sum += 0.15 * flow;
            weight_total += 0.15;
        }
        weighted_sum += 0.40 * genre_score;
        weight_total += 0.40;
        weighted_sum += 0.15 * artist_score;
        weight_total += 0.15;
        weighted_sum += 0.15 * era_score;
        weight_total += 0.15;
        weighted_sum += 0.15 * taste_score;
        weight_total += 0.15;
    }

    if weight_total > 0.0 {
        weighted_sum / weight_total
    } else {
        0.0
    }
}

fn pick_reason_label(
    used_sonic: bool,
    raw_sonic: f32,
    flow_score: f32,
    genre_score: f32,
    era_score: f32,
    track: &LocalTrack,
    t: Translator,
) -> &'static str {
    if used_sonic && raw_sonic >= 0.72 {
        t.endless_reason_sonic_match()
    } else if used_sonic && raw_sonic >= 0.35 {
        t.endless_reason_similar_vibe()
    } else if flow_score >= 0.78 {
        t.endless_reason_smooth_tempo()
    } else if genre_score >= 0.65 {
        t.endless_reason_same_genre()
    } else if track.starred || track.user_rating >= 4 {
        t.endless_reason_from_favorites()
    } else if era_score >= 0.70 {
        t.endless_reason_same_era()
    } else if used_sonic && raw_sonic > 0.0 {
        t.endless_reason_similar_vibe()
    } else if genre_score > 0.0 {
        t.endless_reason_same_genre()
    } else {
        t.endless_reason_similar_vibe()
    }
}

fn compute_artist_affinity(tracks: &[LocalTrack]) -> HashMap<String, f32> {
    let mut stats: HashMap<String, (u32, u32, u32, u64)> = HashMap::new();
    for track in tracks {
        if track.user_rating == 1 {
            continue;
        }
        let key = normalize_key(&track.artist_name);
        if key.is_empty() {
            continue;
        }
        let entry = stats.entry(key).or_insert((0, 0, 0, 0));
        entry.0 += 1;
        if track.starred {
            entry.1 += 1;
        }
        if track.user_rating >= 4 {
            entry.2 += 1;
        }
        entry.3 += track.play_count.max(0) as u64;
    }

    stats
        .into_iter()
        .map(|(artist, (count, starred, high_rated, plays))| {
            let denom = count.max(1) as f32;
            let fav_ratio = ((starred + high_rated) as f32 / (denom * 2.0)).min(1.0);
            let play_signal = ((plays as f32).ln_1p() / 5.0).min(1.0);
            let score = (0.65 * fav_ratio + 0.35 * play_signal).clamp(0.0, 1.0);
            (artist, score)
        })
        .collect()
}

fn compute_genre_score(
    cand_genre: &str,
    seed_genres: &HashMap<String, f32>,
    seed_weight_total: f32,
) -> f32 {
    if seed_weight_total <= 0.0 {
        return 0.0;
    }
    let cand_tokens = tokenize_genre(cand_genre);
    if cand_tokens.is_empty() {
        return 0.0;
    }

    let mut best = 0.0f32;
    for (seed_tok, &w) in seed_genres {
        let norm_w = (w / seed_weight_total).clamp(0.0, 1.0);
        for cand_tok in &cand_tokens {
            let m = if cand_tok == seed_tok {
                1.0
            } else if cand_tok.contains(seed_tok.as_str()) || seed_tok.contains(cand_tok.as_str()) {
                0.55
            } else {
                0.0
            };
            best = best.max(m * (0.5 + 0.5 * norm_w));
        }
    }
    best.clamp(0.0, 1.0)
}

fn compute_era_score(seed_year: f32, cand_year: f32) -> f32 {
    let diff = (cand_year - seed_year).abs();
    if diff <= 3.0 {
        1.0
    } else if diff <= 8.0 {
        0.75
    } else if diff <= 15.0 {
        0.45
    } else if diff <= 25.0 {
        0.20
    } else {
        0.0
    }
}

fn compute_taste_score(track: &LocalTrack, feel: EndlessFeel) -> f32 {
    let mut score = 0.0f32;
    if track.starred {
        score += 0.45;
    }
    score += match track.user_rating {
        5 => 0.45,
        4 => 0.30,
        3 => 0.10,
        2 => -0.30,
        _ => 0.0,
    };
    let play_factor = match feel {
        EndlessFeel::Tight => 0.06,
        EndlessFeel::Balanced => 0.04,
        EndlessFeel::Adventurous => 0.015,
    };
    score += ((track.play_count.max(0) as f32).ln_1p() * play_factor).min(0.15);
    score.clamp(-0.35, 1.0)
}

fn compute_flow_score(
    seed: &(Option<f32>, Option<String>, Option<f32>),
    cand: &(Option<f32>, Option<String>, Option<f32>),
) -> Option<f32> {
    let mut sum = 0.0f32;
    let mut weight = 0.0f32;

    if let (Some(sb), Some(cb)) = (seed.0, cand.0) {
        let c = bpm_compatibility(sb, cb);
        sum += 0.50 * c;
        weight += 0.50;
    }
    if let (Some(sk), Some(ck)) = (seed.1.as_deref(), cand.1.as_deref()) {
        if let Some(c) = camelot_compatibility(sk, ck) {
            sum += 0.30 * c;
            weight += 0.30;
        }
    }
    if let (Some(se), Some(ce)) = (seed.2, cand.2) {
        if se.is_finite() && ce.is_finite() {
            let c = (1.0 - (se - ce).abs()).clamp(0.0, 1.0);
            sum += 0.20 * c;
            weight += 0.20;
        }
    }

    if weight > 0.0 {
        Some((sum / weight).clamp(0.0, 1.0))
    } else {
        None
    }
}

/// Computes symmetric tempo compatibility in `[0.0, 1.0]` between two BPM values.
///
/// Delegates to [`shared::bpm::bpm_compatibility`].
pub fn bpm_compatibility(a: f32, b: f32) -> f32 {
    shared::bpm::bpm_compatibility(a, b)
}

/// Harmonic mixing compatibility score in `[0.0, 1.0]` between two Camelot/OpenKey/musical key strings.
pub fn camelot_compatibility(a: &str, b: &str) -> Option<f32> {
    let (num_a, minor_a) = parse_camelot_key(a)?;
    let (num_b, minor_b) = parse_camelot_key(b)?;
    let diff = (num_a as i8 - num_b as i8).abs();
    let steps = diff.min(12 - diff);
    let same_mode = minor_a == minor_b;
    let score = match (steps, same_mode) {
        (0, true) => 1.0,
        (0, false) | (1, true) => 0.9,
        (2, true) | (1, false) => 0.5,
        _ => 0.0,
    };
    Some(score)
}

fn parse_camelot_key(raw: &str) -> Option<(u8, bool)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let normalized: String = trimmed
        .chars()
        .map(|c| match c {
            '♯' => '#',
            '♭' => 'b',
            _ => c,
        })
        .collect();
    let s = normalized.trim();

    if s.as_bytes().first().is_some_and(u8::is_ascii_digit) {
        let compact: String = s.chars().filter(|c| !c.is_whitespace()).collect();
        if compact.len() < 2 {
            return None;
        }
        let suffix = compact.chars().last()?;
        let num_str = &compact[..compact.len() - suffix.len_utf8()];
        let num: u8 = num_str.parse().ok()?;
        if !(1..=12).contains(&num) {
            return None;
        }
        return match suffix.to_ascii_lowercase() {
            'a' => Some((num, true)),
            'b' => Some((num, false)),
            'm' => Some((((num + 6) % 12) + 1, true)),
            'd' => Some((((num + 6) % 12) + 1, false)),
            _ => None,
        };
    }

    let mut chars = s.chars().peekable();
    let root = chars.next()?.to_ascii_uppercase();
    let base_pc: i8 = match root {
        'C' => 0,
        'D' => 2,
        'E' => 4,
        'F' => 5,
        'G' => 7,
        'A' => 9,
        'B' => 11,
        _ => return None,
    };
    let mut accidental: i8 = 0;
    if let Some(&next) = chars.peek() {
        match next {
            '#' => {
                accidental = 1;
                chars.next();
            }
            'b' => {
                accidental = -1;
                chars.next();
            }
            _ => {}
        }
    }
    let rest: String = chars.collect();
    let rest = rest.trim();
    let is_minor = if rest.is_empty() || rest == "M" {
        false
    } else {
        match rest.to_ascii_lowercase().as_str() {
            "maj" | "major" | "dur" => false,
            "m" | "min" | "minor" | "-" | "moll" => true,
            _ => return None,
        }
    };
    let pc = (base_pc + accidental).rem_euclid(12) as u8;
    let num = if is_minor {
        match pc {
            8 => 1,
            3 => 2,
            10 => 3,
            5 => 4,
            0 => 5,
            7 => 6,
            2 => 7,
            9 => 8,
            4 => 9,
            11 => 10,
            6 => 11,
            1 => 12,
            _ => return None,
        }
    } else {
        match pc {
            11 => 1,
            6 => 2,
            1 => 3,
            8 => 4,
            3 => 5,
            10 => 6,
            5 => 7,
            0 => 8,
            7 => 9,
            2 => 10,
            9 => 11,
            4 => 12,
            _ => return None,
        }
    };
    Some((num, is_minor))
}

fn normalize_key(s: &str) -> String {
    s.trim().to_ascii_lowercase()
}

fn tokenize_genre(raw: &str) -> Vec<String> {
    raw.split([',', ';', '/', '|'])
        .map(|part| part.trim().to_ascii_lowercase())
        .filter(|part| !part.is_empty())
        .collect()
}

async fn load_candidate_tracks(
    pool: &SqlitePool,
    offline_exclusions: Option<&str>,
) -> CoreResult<Vec<LocalTrack>> {
    let tracks = if let Some(excluded) = offline_exclusions {
        sqlx::query_as::<_, LocalTrack>(
            r#"
            SELECT t.*
            FROM tracks t
            INNER JOIN offline_downloads od ON od.track_id = t.id
            WHERE t.user_rating != 1
              AND od.track_id NOT IN (SELECT value FROM json_each(?))
              AND NOT EXISTS (
                  SELECT 1 FROM discovery_tracks dt
                  WHERE dt.song_id = t.id
                    AND LOWER(dt.status) IN ('removed', 'removing', 'expired')
              )
              AND NOT EXISTS (
                  SELECT 1 FROM mutation_outbox mo
                  WHERE mo.song_id = t.id
                    AND mo.dead_letter = 0
                    AND mo.kind = 'drop'
              )
              AND NOT EXISTS (
                  SELECT 1 FROM dropped_song_tombstones dst
                  WHERE dst.song_id = t.id
              )
            "#,
        )
        .bind(excluded)
        .fetch_all(pool)
        .await?
    } else {
        sqlx::query_as::<_, LocalTrack>(
            r#"
            SELECT t.*
            FROM tracks t
            WHERE t.user_rating != 1
              AND NOT EXISTS (
                  SELECT 1 FROM discovery_tracks dt
                  WHERE dt.song_id = t.id
                    AND LOWER(dt.status) IN ('removed', 'removing', 'expired')
              )
              AND NOT EXISTS (
                  SELECT 1 FROM mutation_outbox mo
                  WHERE mo.song_id = t.id
                    AND mo.dead_letter = 0
                    AND mo.kind = 'drop'
              )
              AND NOT EXISTS (
                  SELECT 1 FROM dropped_song_tombstones dst
                  WHERE dst.song_id = t.id
              )
            "#,
        )
        .fetch_all(pool)
        .await?
    };
    Ok(tracks)
}

async fn load_eligible_track_by_id(
    pool: &SqlitePool,
    song_id: &str,
    offline_exclusions: Option<&str>,
    include_discovery: bool,
) -> CoreResult<Option<LocalTrack>> {
    let mut track = if let Some(excluded) = offline_exclusions {
        sqlx::query_as::<_, LocalTrack>(
            r#"
            SELECT t.*
            FROM tracks t
            INNER JOIN offline_downloads od ON od.track_id = t.id
            WHERE t.id = ?
              AND od.track_id NOT IN (SELECT value FROM json_each(?))
              AND t.user_rating != 1
              AND NOT EXISTS (
                  SELECT 1 FROM discovery_tracks dt
                  WHERE dt.song_id = t.id
                    AND LOWER(dt.status) IN ('removed', 'removing', 'expired')
              )
              AND NOT EXISTS (
                  SELECT 1 FROM mutation_outbox mo
                  WHERE mo.song_id = t.id
                    AND mo.dead_letter = 0
                    AND mo.kind = 'drop'
              )
              AND NOT EXISTS (
                  SELECT 1 FROM dropped_song_tombstones dst
                  WHERE dst.song_id = t.id
              )
            LIMIT 1
            "#,
        )
        .bind(song_id)
        .bind(excluded)
        .fetch_optional(pool)
        .await?
    } else {
        sqlx::query_as::<_, LocalTrack>(
            r#"
            SELECT t.*
            FROM tracks t
            WHERE t.id = ?
              AND t.user_rating != 1
              AND NOT EXISTS (
                  SELECT 1 FROM discovery_tracks dt
                  WHERE dt.song_id = t.id
                    AND LOWER(dt.status) IN ('removed', 'removing', 'expired')
              )
              AND NOT EXISTS (
                  SELECT 1 FROM mutation_outbox mo
                  WHERE mo.song_id = t.id
                    AND mo.dead_letter = 0
                    AND mo.kind = 'drop'
              )
              AND NOT EXISTS (
                  SELECT 1 FROM dropped_song_tombstones dst
                  WHERE dst.song_id = t.id
              )
            LIMIT 1
            "#,
        )
        .bind(song_id)
        .fetch_optional(pool)
        .await?
    };

    if let Some(ref mut t) = track {
        db::hydrate_tracks_discovery_flags(pool, std::slice::from_mut(t)).await?;
        if !include_discovery && t.is_discovery {
            return Ok(None);
        }
    }
    Ok(track)
}

async fn load_artist_seed_tracks(
    pool: &SqlitePool,
    artist_name: &str,
    offline_exclusions: Option<&str>,
    include_discovery: bool,
    limit: usize,
) -> CoreResult<Vec<LocalTrack>> {
    let mut rows = if let Some(excluded) = offline_exclusions {
        sqlx::query_as::<_, LocalTrack>(
            r#"
            SELECT t.*
            FROM tracks t
            INNER JOIN offline_downloads od ON od.track_id = t.id
            WHERE LOWER(TRIM(t.artist_name)) = LOWER(TRIM(?))
              AND od.track_id NOT IN (SELECT value FROM json_each(?))
              AND t.user_rating != 1
              AND NOT EXISTS (
                  SELECT 1 FROM discovery_tracks dt
                  WHERE dt.song_id = t.id
                    AND LOWER(dt.status) IN ('removed', 'removing', 'expired')
              )
              AND NOT EXISTS (
                  SELECT 1 FROM mutation_outbox mo
                  WHERE mo.song_id = t.id
                    AND mo.dead_letter = 0
                    AND mo.kind = 'drop'
              )
              AND NOT EXISTS (
                  SELECT 1 FROM dropped_song_tombstones dst
                  WHERE dst.song_id = t.id
              )
            ORDER BY t.starred DESC, t.user_rating DESC, t.play_count DESC, t.id ASC
            "#,
        )
        .bind(artist_name)
        .bind(excluded)
        .fetch_all(pool)
        .await?
    } else {
        sqlx::query_as::<_, LocalTrack>(
            r#"
            SELECT t.*
            FROM tracks t
            WHERE LOWER(TRIM(t.artist_name)) = LOWER(TRIM(?))
              AND t.user_rating != 1
              AND NOT EXISTS (
                  SELECT 1 FROM discovery_tracks dt
                  WHERE dt.song_id = t.id
                    AND LOWER(dt.status) IN ('removed', 'removing', 'expired')
              )
              AND NOT EXISTS (
                  SELECT 1 FROM mutation_outbox mo
                  WHERE mo.song_id = t.id
                    AND mo.dead_letter = 0
                    AND mo.kind = 'drop'
              )
              AND NOT EXISTS (
                  SELECT 1 FROM dropped_song_tombstones dst
                  WHERE dst.song_id = t.id
              )
            ORDER BY t.starred DESC, t.user_rating DESC, t.play_count DESC, t.id ASC
            "#,
        )
        .bind(artist_name)
        .fetch_all(pool)
        .await?
    };

    db::hydrate_tracks_discovery_flags(pool, &mut rows).await?;
    rows.retain(|t| include_discovery || !t.is_discovery);
    rows.truncate(limit);
    Ok(rows)
}

fn local_track_to_endless(track: &LocalTrack, reason_label: &str, score: f32) -> EndlessTrack {
    let replay_gain = ReplayGainInfo {
        track_gain: track.rg_track_gain,
        album_gain: track.rg_album_gain,
        track_peak: track.rg_track_peak,
        album_peak: track.rg_album_peak,
    }
    .sanitized();

    EndlessTrack {
        song_id: track.id.clone(),
        title: track.title.clone(),
        artist: track.artist_name.clone(),
        album: if track.album_name.trim().is_empty() {
            None
        } else {
            Some(track.album_name.clone())
        },
        album_id: track.album_id.clone(),
        cover_art_id: track.cover_art_id.clone(),
        duration: track.duration_secs,
        rating: track.user_rating.clamp(0, 5) as u8,
        starred: track.starred,
        is_discovery: track.is_discovery,
        reason_label: reason_label.to_string(),
        replay_gain,
        score,
        suffix: track.suffix.clone(),
        content_type: track.content_type.clone(),
    }
}

fn seed_radio_track_to_endless(track: SeedRadioTrack, t: Translator) -> EndlessTrack {
    let reason_label = track
        .reason_label
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| t.endless_reason_similar_vibe())
        .to_string();

    EndlessTrack {
        song_id: track.song_id,
        title: track.title,
        artist: track.artist,
        album: track.album,
        album_id: track.album_id,
        cover_art_id: track.cover_art_id,
        duration: track.duration.map(i64::from).unwrap_or(0),
        rating: track.rating.unwrap_or(0).min(5),
        starred: track.starred,
        is_discovery: false,
        reason_label,
        replay_gain: track.replay_gain.and_then(ReplayGainInfo::sanitized),
        score: 1.0,
        suffix: track.suffix,
        content_type: track.content_type,
    }
}

/// Lightweight deterministic xorshift64* PRNG (zero extra crate dependencies).
struct XorShift64 {
    state: u64,
}

impl XorShift64 {
    fn new(seed: u64) -> Self {
        Self {
            state: if seed == 0 {
                0x9E37_79B9_7F4A_7C15
            } else {
                seed
            },
        }
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.state = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn next_f64(&mut self) -> f64 {
        // Uniform in [0, 1) using top 53 bits.
        ((self.next_u64() >> 11) as f64) * (1.0 / ((1u64 << 53) as f64))
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use axum::routing::{get, post};
    use axum::{Json, Router};
    use shared::endless::{SonicNeighborEdge, SonicNeighborsEntry};
    use tokio::net::TcpListener;

    use super::*;
    use crate::models::LocalDiscoveryTrack;

    async fn setup_pool() -> SqlitePool {
        db::open_pool(Path::new(":memory:")).await.unwrap()
    }

    fn make_track(
        id: &str,
        title: &str,
        artist: &str,
        album: &str,
        genre: Option<&str>,
        year: Option<i64>,
    ) -> LocalTrack {
        LocalTrack {
            id: id.to_string(),
            title: title.to_string(),
            artist_id: Some(format!("ar-{artist}")),
            artist_name: artist.to_string(),
            album_id: Some(format!("al-{album}")),
            album_name: album.to_string(),
            track_number: Some(1),
            disc_number: Some(1),
            duration_secs: 210,
            year,
            genre: genre.map(ToString::to_string),
            bit_rate: Some(900),
            suffix: Some("flac".to_string()),
            content_type: Some("audio/flac".to_string()),
            size_bytes: Some(20_000_000),
            cover_art_id: Some(format!("cov-{id}")),
            path: Some(format!("{artist}/{album}/{title}.flac")),
            starred: false,
            starred_at: None,
            user_rating: 0,
            play_count: 0,
            last_played_at: None,
            musicbrainz_id: None,
            is_discovery: false,
            is_seasonal: false,
            created_at: None,
            rg_track_gain: Some(-6.5),
            rg_album_gain: None,
            rg_track_peak: Some(0.95),
            rg_album_peak: None,
            updated_at: db::now_unix(),
        }
    }

    async fn mark_offline(pool: &SqlitePool, dir: &Path, track_id: &str) {
        let now = db::now_unix();
        let file_path = dir.join(format!("{track_id}.flac"));
        tokio::fs::write(&file_path, vec![0u8; 1000]).await.unwrap();
        sqlx::query(
            "INSERT INTO offline_downloads (track_id, local_path, format, size_bytes, pinned, downloaded_at, last_accessed_at) \
             VALUES (?, ?, 'flac', 1000, 1, ?, ?)",
        )
        .bind(track_id)
        .bind(file_path.to_string_lossy().as_ref())
        .bind(now)
        .bind(now)
        .execute(pool)
        .await
        .unwrap();
    }

    #[test]
    fn bpm_and_camelot_compatibility_helpers() {
        assert!((bpm_compatibility(120.0, 120.0) - 1.0).abs() < 1e-5);
        assert!(bpm_compatibility(120.0, 126.0) > 0.5);
        assert!(bpm_compatibility(120.0, 60.0) > 0.8);
        assert!(bpm_compatibility(120.0, 240.0) > 0.8);
        assert_eq!(bpm_compatibility(120.0, 170.0), 0.0);
        assert_eq!(bpm_compatibility(0.0, 120.0), 0.0);
        assert_eq!(bpm_compatibility(f32::NAN, 120.0), 0.0);

        assert_eq!(camelot_compatibility("8A", "8A"), Some(1.0));
        assert_eq!(camelot_compatibility("8A", "8B"), Some(0.9));
        assert_eq!(camelot_compatibility("8A", "7A"), Some(0.9));
        assert_eq!(camelot_compatibility("12A", "1A"), Some(0.9));
        assert_eq!(camelot_compatibility("8A", "6A"), Some(0.5));
        assert_eq!(camelot_compatibility("8A", "9B"), Some(0.5));
        assert_eq!(camelot_compatibility("8A", "2A"), Some(0.0));
        assert_eq!(camelot_compatibility("Am", "C major"), Some(0.9));
        assert_eq!(camelot_compatibility("1m", "8A"), Some(1.0));
        assert_eq!(camelot_compatibility("bad", "8A"), None);
    }

    #[tokio::test]
    async fn offline_sonic_neighbor_ranking_and_skip_repulsion() {
        let pool = setup_pool().await;
        for (id, artist, album) in [
            ("seed-1", "ArtistSeed", "AlbSeed"),
            ("skip-1", "ArtistSkip", "AlbSkip"),
            ("near-good", "ArtistGood", "AlbGood"),
            ("near-skip", "ArtistBadVibe", "AlbBadVibe"),
            ("neutral", "ArtistNeutral", "AlbNeutral"),
        ] {
            let t = make_track(id, id, artist, album, Some("Electronic"), Some(2020));
            db::upsert_track(&pool, &t, false).await.unwrap();
        }

        db::replace_sonic_neighbors_tx(
            &pool,
            &[
                SonicNeighborsEntry {
                    song_id: "seed-1".into(),
                    bpm: Some(124.0),
                    camelot_key: Some("8A".into()),
                    energy: Some(0.75),
                    neighbors: vec![
                        SonicNeighborEdge {
                            neighbor_song_id: "near-good".into(),
                            similarity: 0.94,
                        },
                        SonicNeighborEdge {
                            neighbor_song_id: "near-skip".into(),
                            similarity: 0.55,
                        },
                    ],
                },
                SonicNeighborsEntry {
                    song_id: "skip-1".into(),
                    bpm: Some(128.0),
                    camelot_key: Some("8A".into()),
                    energy: Some(0.85),
                    neighbors: vec![SonicNeighborEdge {
                        neighbor_song_id: "near-skip".into(),
                        similarity: 0.98,
                    }],
                },
                SonicNeighborsEntry {
                    song_id: "near-good".into(),
                    bpm: Some(125.0),
                    camelot_key: Some("8A".into()),
                    energy: Some(0.76),
                    neighbors: vec![],
                },
                SonicNeighborsEntry {
                    song_id: "near-skip".into(),
                    bpm: Some(125.0),
                    camelot_key: Some("8A".into()),
                    energy: Some(0.76),
                    neighbors: vec![],
                },
            ],
        )
        .await
        .unwrap();

        let resp = endless_next_local_with_seed(
            &pool,
            None,
            EndlessRequest {
                recent_played_ids: vec!["seed-1".into()],
                recent_skipped_ids: vec!["skip-1".into()],
                exclude_song_ids: vec![],
                feel: Some(EndlessFeel::Tight),
                count: Some(3),
                include_discovery: Some(false),
            },
            42,
        )
        .await
        .unwrap();

        assert!(resp.used_sonic);
        assert_eq!(resp.feel, EndlessFeel::Tight);
        assert_eq!(resp.tracks.len(), 3);
        assert_eq!(resp.tracks[0].song_id, "near-good");
        assert_eq!(resp.tracks[0].reason_label, "Similar sound");
        assert!(resp.tracks[0].replay_gain.is_some());
        // The track strongly similar to the skipped track must score lower than near-good.
        let good_score = resp
            .tracks
            .iter()
            .find(|t| t.song_id == "near-good")
            .unwrap()
            .score;
        let skip_vibe_score = resp
            .tracks
            .iter()
            .find(|t| t.song_id == "near-skip")
            .unwrap()
            .score;
        assert!(good_score > skip_vibe_score + 0.25);
    }

    #[tokio::test]
    async fn non_sonic_metadata_fallback_ranks_by_genre_era_and_taste() {
        let pool = setup_pool().await;
        let seed = make_track("seed", "Seed", "ArtistA", "AlbA", Some("Jazz"), Some(1965));
        let mut jazz_fav = make_track(
            "jazz-fav",
            "Jazz Fav",
            "ArtistB",
            "AlbB",
            Some("Jazz"),
            Some(1966),
        );
        jazz_fav.starred = true;
        jazz_fav.user_rating = 5;

        let mut metal_low = make_track(
            "metal-low",
            "Metal Low",
            "ArtistC",
            "AlbC",
            Some("Heavy Metal"),
            Some(2024),
        );
        metal_low.user_rating = 2;

        for t in [seed, jazz_fav, metal_low] {
            db::upsert_track(&pool, &t, false).await.unwrap();
        }

        let resp = endless_next_local_with_seed(
            &pool,
            None,
            EndlessRequest {
                recent_played_ids: vec!["seed".into()],
                feel: Some(EndlessFeel::Tight),
                count: Some(2),
                ..Default::default()
            },
            7,
        )
        .await
        .unwrap();

        assert!(!resp.used_sonic);
        assert_eq!(resp.tracks.len(), 2);
        assert_eq!(resp.tracks[0].song_id, "jazz-fav");
        assert_eq!(resp.tracks[0].reason_label, "Same genre");
        assert!(resp.tracks[0].score > resp.tracks[1].score);
    }

    #[tokio::test]
    async fn offline_only_strictly_returns_cached_downloads_only() {
        let dir = tempfile::TempDir::new().unwrap();
        let pool = setup_pool().await;
        for (id, artist, cached) in [
            ("seed", "Artist0", true),
            ("cached-1", "Artist1", true),
            ("cached-2", "Artist2", true),
            ("remote-1", "Artist3", false),
            ("remote-2", "Artist4", false),
        ] {
            let t = make_track(id, id, artist, id, Some("Ambient"), Some(2021));
            db::upsert_track(&pool, &t, false).await.unwrap();
            if cached {
                mark_offline(&pool, dir.path(), id).await;
            }
        }

        let resp = endless_next_local(
            &pool,
            true,
            EndlessRequest {
                recent_played_ids: vec!["seed".into()],
                count: Some(10),
                ..Default::default()
            },
        )
        .await
        .unwrap();

        let ids: HashSet<&str> = resp.tracks.iter().map(|t| t.song_id.as_str()).collect();
        assert_eq!(ids.len(), 2);
        assert!(ids.contains("cached-1"));
        assert!(ids.contains("cached-2"));
        assert!(!ids.contains("remote-1"));
        assert!(!ids.contains("remote-2"));
    }

    #[tokio::test]
    async fn one_star_hard_exclusion_even_on_tiny_two_track_library() {
        let pool = setup_pool().await;
        let seed = make_track("seed", "Seed", "Artist1", "Alb1", Some("Rock"), Some(2000));
        let mut hated = make_track("hated", "Hated", "Artist2", "Alb2", Some("Rock"), Some(2000));
        hated.user_rating = 1;

        db::upsert_track(&pool, &seed, false).await.unwrap();
        db::upsert_track(&pool, &hated, false).await.unwrap();

        let resp = endless_next_local(
            &pool,
            false,
            EndlessRequest {
                recent_played_ids: vec!["seed".into()],
                count: Some(5),
                ..Default::default()
            },
        )
        .await
        .unwrap();

        assert!(
            resp.tracks.is_empty(),
            "1-star track must never be returned even on tiny 2-track library"
        );
    }

    #[tokio::test]
    async fn pending_discovery_excluded_by_default_and_included_on_opt_in() {
        let pool = setup_pool().await;
        let seed = make_track("seed", "Seed", "Artist1", "Alb1", Some("Indie"), Some(2022));
        let owned = make_track("owned", "Owned", "Artist2", "Alb2", Some("Indie"), Some(2022));
        let pending = make_track(
            "disc-1",
            "Discovery Pick",
            "Artist3",
            "Alb3",
            Some("Indie"),
            Some(2022),
        );

        for t in [seed, owned, pending] {
            db::upsert_track(&pool, &t, false).await.unwrap();
        }
        db::upsert_discovery_track(
            &pool,
            &LocalDiscoveryTrack {
                id: "dt-1".into(),
                song_id: Some("disc-1".into()),
                artist: "Artist3".into(),
                title: "Discovery Pick".into(),
                album: Some("Alb3".into()),
                folder_path: Some("Discovery/Balanced/disc-1.flac".into()),
                profile_slug: Some("Balanced".into()),
                mix_slug: None,
                status: "pending".into(),
                created_at: None,
                expires_at: None,
                reason_json: None,
                exclude_from_core_taste: false,
                updated_at: db::now_unix(),
            },
            false,
        )
        .await
        .unwrap();

        let default_resp = endless_next_local(
            &pool,
            false,
            EndlessRequest {
                recent_played_ids: vec!["seed".into()],
                count: Some(5),
                include_discovery: Some(false),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(default_resp.tracks.len(), 1);
        assert_eq!(default_resp.tracks[0].song_id, "owned");

        let opt_in_resp = endless_next_local(
            &pool,
            false,
            EndlessRequest {
                recent_played_ids: vec!["seed".into()],
                count: Some(5),
                include_discovery: Some(true),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let ids: HashSet<&str> = opt_in_resp
            .tracks
            .iter()
            .map(|t| t.song_id.as_str())
            .collect();
        assert_eq!(ids.len(), 2);
        assert!(ids.contains("owned"));
        assert!(ids.contains("disc-1"));
        assert!(
            opt_in_resp
                .tracks
                .iter()
                .find(|t| t.song_id == "disc-1")
                .unwrap()
                .is_discovery
        );
    }

    #[tokio::test]
    async fn artist_and_album_cooldown_and_tiny_library_relaxation() {
        let pool = setup_pool().await;
        // 1. Cooldown enforcement when diverse artists exist.
        let seed = make_track("seed", "Seed", "SameArtist", "SameAlbum", Some("Pop"), Some(2020));
        let same_artist_high = make_track(
            "same-ar",
            "Same Artist Track",
            "SameArtist",
            "OtherAlbum",
            Some("Pop"),
            Some(2020),
        );
        let other_artist = make_track(
            "other-ar",
            "Other Artist Track",
            "FreshArtist",
            "FreshAlbum",
            Some("Pop"),
            Some(2020),
        );
        for t in [seed, same_artist_high, other_artist] {
            db::upsert_track(&pool, &t, false).await.unwrap();
        }
        db::replace_sonic_neighbors_tx(
            &pool,
            &[SonicNeighborsEntry {
                song_id: "seed".into(),
                bpm: None,
                camelot_key: None,
                energy: None,
                neighbors: vec![
                    SonicNeighborEdge {
                        neighbor_song_id: "same-ar".into(),
                        similarity: 0.99,
                    },
                    SonicNeighborEdge {
                        neighbor_song_id: "other-ar".into(),
                        similarity: 0.80,
                    },
                ],
            }],
        )
        .await
        .unwrap();

        let resp = endless_next_local_with_seed(
            &pool,
            None,
            EndlessRequest {
                recent_played_ids: vec!["seed".into()],
                feel: Some(EndlessFeel::Tight),
                count: Some(2),
                ..Default::default()
            },
            99,
        )
        .await
        .unwrap();

        // First pick MUST respect artist cooldown (FreshArtist before SameArtist).
        assert_eq!(resp.tracks.len(), 2);
        assert_eq!(resp.tracks[0].song_id, "other-ar");
        // Second pick relaxes cooldown on tiny library instead of returning an empty slot,
        // while never duplicating "other-ar".
        assert_eq!(resp.tracks[1].song_id, "same-ar");
    }

    #[tokio::test]
    async fn start_radio_honors_an_empty_online_station_despite_a_stale_local_seed() {
        let dir = tempfile::TempDir::new().unwrap();
        let pool = setup_pool().await;
        let mut seed = make_track("seed", "First", "Band", "LP", None, None);
        seed.user_rating = 5;
        db::upsert_track(&pool, &seed, false).await.unwrap();
        mark_offline(&pool, dir.path(), "seed").await;

        // The listener has since given the only song one star on another device.
        let app = Router::new().route(
            "/api/radio/start",
            post(|| async {
                Json(SeedRadioResponse {
                    radio_id: "radio".into(),
                    seed_label: "Band".into(),
                    owned_tracks: Vec::new(),
                    prefetch_candidates: Vec::new(),
                })
            }),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let engine = EndlessEngine::new(
            pool,
            crate::test_http_client(),
            Some(format!("http://{addr}")),
            Arc::new(RwLock::new(Some(SoulbeetAuth::Bearer("tok".into())))),
        );

        for (song, artist) in [(Some(seed.id), None), (None, Some(seed.artist_name))] {
            let local = engine
                .start_radio(song.clone(), artist.clone(), 1, true)
                .await
                .unwrap();
            assert_eq!(local[0].song_id, "seed");
            let online = engine.start_radio(song, artist, 1, false).await.unwrap();
            assert!(online.is_empty());
        }
        server.abort();
    }

    #[tokio::test]
    async fn start_radio_offline_fallback_by_song_id_and_by_artist_name() {
        let dir = tempfile::TempDir::new().unwrap();
        let pool = setup_pool().await;
        let mut ar1 = make_track("a1", "A1", "Boards of Canada", "MHTRTC", Some("IDM"), Some(1998));
        ar1.starred = true;
        let mut ar2 = make_track("a2", "A2", "Boards of Canada", "Geogaddi", Some("IDM"), Some(2002));
        ar2.user_rating = 1; // 1-star must be filtered out!
        let other = make_track("b1", "B1", "Aphex Twin", "SAW", Some("IDM"), Some(1992));
        let remote_only = make_track("c1", "C1", "Autechre", "Amber", Some("IDM"), Some(1994));

        for t in [ar1, ar2, other, remote_only] {
            db::upsert_track(&pool, &t, false).await.unwrap();
        }
        mark_offline(&pool, dir.path(), "a1").await;
        mark_offline(&pool, dir.path(), "a2").await;
        mark_offline(&pool, dir.path(), "b1").await;

        let engine = EndlessEngine::new(
            pool.clone(),
            crate::test_http_client(),
            None,
            Arc::new(RwLock::new(None)),
        );

        // Start radio by song ID in offline_only mode.
        let by_song = engine
            .start_radio(Some("a1".into()), None, 5, true)
            .await
            .unwrap();
        let song_ids: Vec<&str> = by_song.iter().map(|t| t.song_id.as_str()).collect();
        assert_eq!(song_ids, vec!["a1", "b1"]);

        // Start radio by artist name in offline_only mode.
        let by_artist = engine
            .start_radio(None, Some("boards of canada".into()), 5, true)
            .await
            .unwrap();
        let artist_ids: Vec<&str> = by_artist.iter().map(|t| t.song_id.as_str()).collect();
        assert_eq!(artist_ids, vec!["a1", "b1"]);
        assert!(!artist_ids.contains(&"a2"));
        assert!(!artist_ids.contains(&"c1"));
    }

    #[tokio::test]
    async fn sonic_neighbors_db_replace_tx_and_pruning() {
        let pool = setup_pool().await;
        for id in ["t1", "t2", "t3"] {
            let t = make_track(id, id, "Art", "Alb", Some("House"), Some(2020));
            db::upsert_track(&pool, &t, false).await.unwrap();
        }

        assert!(!db::has_any_sonic_neighbors(&pool).await.unwrap());

        db::replace_sonic_neighbors_tx(
            &pool,
            &[
                SonicNeighborsEntry {
                    song_id: "t1".into(),
                    bpm: Some(122.0),
                    camelot_key: Some("8A".into()),
                    energy: Some(0.8),
                    neighbors: vec![
                        SonicNeighborEdge {
                            neighbor_song_id: "t2".into(),
                            similarity: 0.91,
                        },
                        SonicNeighborEdge {
                            neighbor_song_id: "t3".into(),
                            similarity: 0.77,
                        },
                    ],
                },
                SonicNeighborsEntry {
                    song_id: "t2".into(),
                    bpm: Some(124.0),
                    camelot_key: Some("9A".into()),
                    energy: Some(0.7),
                    neighbors: vec![SonicNeighborEdge {
                        neighbor_song_id: "t1".into(),
                        similarity: 0.91,
                    }],
                },
            ],
        )
        .await
        .unwrap();

        assert!(db::has_any_sonic_neighbors(&pool).await.unwrap());
        let neighbors = db::get_sonic_neighbors_for_songs(&pool, &["t1".into()])
            .await
            .unwrap();
        assert_eq!(neighbors["t1"].len(), 2);
        assert_eq!(neighbors["t1"][0].0, "t2");

        let meta = db::get_sonic_meta_for_songs(&pool, &["t1".into(), "t2".into()])
            .await
            .unwrap();
        assert_eq!(meta["t1"].0, Some(122.0));
        assert_eq!(meta["t1"].1.as_deref(), Some("8A"));

        // Deleting t2 must prune both its own rows AND incoming edges pointing to t2!
        db::delete_tracks_local(&pool, &["t2".into()])
            .await
            .unwrap();
        let neighbors_after =
            db::get_sonic_neighbors_for_songs(&pool, &["t1".into(), "t2".into()])
                .await
                .unwrap();
        assert_eq!(neighbors_after["t1"].len(), 1);
        assert_eq!(neighbors_after["t1"][0].0, "t3");
        assert!(!neighbors_after.contains_key("t2"));

        let meta_after = db::get_sonic_meta_for_songs(&pool, &["t1".into(), "t2".into()])
            .await
            .unwrap();
        assert!(meta_after.contains_key("t1"));
        assert!(!meta_after.contains_key("t2"));

        // Replacing with empty slice clears everything atomically.
        db::replace_sonic_neighbors_tx(&pool, &[]).await.unwrap();
        assert!(!db::has_any_sonic_neighbors(&pool).await.unwrap());
    }

    #[tokio::test]
    async fn endless_next_uses_online_endpoint_and_falls_back_on_error() {
        let pool = setup_pool().await;
        for id in ["seed", "local-1"] {
            let t = make_track(id, id, id, id, Some("Synthwave"), Some(2019));
            db::upsert_track(&pool, &t, false).await.unwrap();
        }

        let app = Router::new().route(
            "/api/endless/next",
            post(|| async {
                Json(EndlessResponse {
                    tracks: vec![EndlessTrack {
                        song_id: "remote-pick".into(),
                        title: "Remote Pick".into(),
                        artist: "Remote Artist".into(),
                        album: Some("Remote Album".into()),
                        album_id: None,
                        cover_art_id: None,
                        duration: 240,
                        rating: 5,
                        starred: true,
                        is_discovery: false,
                        reason_label: "Similar sound".into(),
                        replay_gain: None,
                        score: 0.95,
                        suffix: None,
                        content_type: None,
                    }],
                    feel: EndlessFeel::Balanced,
                    used_sonic: true,
                })
            }),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let engine = EndlessEngine::new(
            pool.clone(),
            crate::test_http_client(),
            Some(format!("http://{addr}")),
            Arc::new(RwLock::new(Some(SoulbeetAuth::Bearer("tok".into())))),
        );

        let online_resp = engine
            .endless_next(
                EndlessRequest {
                    recent_played_ids: vec!["seed".into()],
                    ..Default::default()
                },
                false,
            )
            .await
            .unwrap();
        assert_eq!(online_resp.tracks[0].song_id, "remote-pick");
        assert!(online_resp.used_sonic);

        // Offline mode bypasses server and runs locally.
        let dir = tempfile::TempDir::new().unwrap();
        mark_offline(&pool, dir.path(), "local-1").await;
        let offline_resp = engine
            .endless_next(
                EndlessRequest {
                    recent_played_ids: vec!["seed".into()],
                    ..Default::default()
                },
                true,
            )
            .await
            .unwrap();
        assert_eq!(offline_resp.tracks[0].song_id, "local-1");
        assert!(!offline_resp.used_sonic);

        server.abort();
    }

    #[tokio::test]
    async fn endless_next_honors_online_http_200_empty_batch_and_falls_back_on_http_error() {
        use axum::http::StatusCode;

        let pool = setup_pool().await;
        for id in ["seed", "local-1"] {
            let t = make_track(id, id, id, id, Some("Ambient"), Some(2020));
            db::upsert_track(&pool, &t, false).await.unwrap();
        }

        let fail_mode = Arc::new(AtomicBool::new(false));
        let fail_flag = Arc::clone(&fail_mode);
        let app = Router::new().route(
            "/api/endless/next",
            post(move || {
                let fail_flag = Arc::clone(&fail_flag);
                async move {
                    if fail_flag.load(Ordering::SeqCst) {
                        return (
                            StatusCode::INTERNAL_SERVER_ERROR,
                            Json(json!({ "error": "boom" })),
                        );
                    }
                    (
                        StatusCode::OK,
                        Json(json!(EndlessResponse {
                            tracks: Vec::new(),
                            feel: EndlessFeel::Balanced,
                            used_sonic: false,
                        })),
                    )
                }
            }),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let engine = EndlessEngine::new(
            pool.clone(),
            crate::test_http_client(),
            Some(format!("http://{addr}")),
            Arc::new(RwLock::new(Some(SoulbeetAuth::Bearer("tok".into())))),
        );

        // Clean HTTP 200 with empty tracks must be returned as-is (do NOT fall back to local SQLite).
        let empty_resp = engine
            .endless_next(
                EndlessRequest {
                    recent_played_ids: vec!["seed".into()],
                    ..Default::default()
                },
                false,
            )
            .await
            .unwrap();
        assert!(empty_resp.tracks.is_empty());

        // Non-2xx HTTP status must fall back to local SQLite.
        fail_mode.store(true, Ordering::SeqCst);
        let fallback_resp = engine
            .endless_next(
                EndlessRequest {
                    recent_played_ids: vec!["seed".into()],
                    ..Default::default()
                },
                false,
            )
            .await
            .unwrap();
        assert_eq!(fallback_resp.tracks.len(), 1);
        assert_eq!(fallback_resp.tracks[0].song_id, "local-1");

        server.abort();
    }

    #[tokio::test]
    async fn endless_settings_direct_connection_keeps_desktop_config_without_a_cursor() {
        let pool = setup_pool().await;
        let engine = EndlessEngine::new(
            pool.clone(),
            crate::test_http_client(),
            None,
            Arc::new(RwLock::new(None)),
        );
        let config = EndlessSettings {
            batch_size: 13,
            trigger_remaining: 6,
            include_discovery: true,
            ..Default::default()
        };
        let state = engine
            .sync_endless_settings(config.clone(), None, true, None, false)
            .await
            .unwrap();
        assert_eq!(state.settings, config);
        assert_eq!(engine.load_cached_settings().await.unwrap(), config);
        assert!(db::get_cursor(&pool, CURSOR_ENDLESS_SETTINGS_JSON)
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn endless_settings_direct_connection_keeps_legacy_values_and_sparse_edits() {
        let pool = setup_pool().await;
        let raw = r#"{"enabled":false,"feel":"tight","batch_size":8,"trigger_remaining":3,"include_discovery":true}"#;
        db::set_cursor(&pool, CURSOR_ENDLESS_SETTINGS_JSON, raw)
            .await
            .unwrap();
        let engine = EndlessEngine::new(
            pool,
            crate::test_http_client(),
            None,
            Arc::new(RwLock::new(None)),
        );
        let before = EndlessSettings::default();
        let edit = EndlessSettings {
            batch_size: 99,
            trigger_remaining: 0,
            ..before.clone()
        };
        let saved = engine
            .sync_endless_settings(before, Some(edit), false, None, true)
            .await
            .unwrap();
        assert_eq!(saved.sync, EndlessSync::Current);
        assert_eq!(saved.settings.batch_size, 20);
        assert_eq!(saved.settings.trigger_remaining, 1);
        assert_eq!(saved.settings.feel, EndlessFeel::Tight);
        assert!(!saved.settings.enabled);
        assert!(saved.settings.include_discovery);
        assert_eq!(engine.load_cached_settings().await.unwrap(), saved.settings);
    }

    #[tokio::test]
    async fn endless_settings_offline_upgrade_preserves_platform_mirror_for_local_radio() {
        let pool = setup_pool().await;
        let auth = Arc::new(RwLock::new(Some(SoulbeetAuth::Bearer("first".into()))));
        let engine = EndlessEngine::new(
            pool,
            crate::test_http_client(),
            Some("https://music.example".into()),
            auth.clone(),
        );
        let previous = EndlessSettings {
            batch_size: 13,
            include_discovery: true,
            ..Default::default()
        };
        let state = engine
            .sync_endless_settings(previous.clone(), None, false, None, true)
            .await
            .unwrap();
        assert_eq!(state.sync, EndlessSync::Unavailable);
        assert_eq!(engine.load_cached_settings().await.unwrap(), previous);
        *auth.write().await = Some(SoulbeetAuth::Bearer("second".into()));
        assert_eq!(
            engine.load_cached_settings().await.unwrap(),
            EndlessSettings::default()
        );
    }

    #[tokio::test]
    async fn endless_settings_replay_only_changed_fields_after_offline_restart_and_failed_post() {
        use axum::http::StatusCode;
        let pool = setup_pool().await;
        let remote = Arc::new(Mutex::new(json!({
            "user_id": "first",
            "supports_settings_preconditions": true,
            "endless_enabled": false,
            "endless_feel": "adventurous",
            "endless_batch_size": 8,
            "endless_trigger_remaining": 3,
            "endless_include_discovery": true
        })));
        let posts = Arc::new(Mutex::new(Vec::new()));
        let read = remote.clone();
        let write = remote.clone();
        let requests = posts.clone();
        let offline = Arc::new(AtomicBool::new(false));
        let network = offline.clone();
        let disconnect = Arc::new(AtomicBool::new(false));
        let interrupt = disconnect.clone();
        let app = Router::new().route(
            "/api/settings",
            get(move || async move {
                if interrupt.swap(false, Ordering::SeqCst) {
                    network.store(true, Ordering::SeqCst);
                }
                Json(read.lock().await.clone())
            }).post(
                move |Json(body): Json<serde_json::Value>| async move {
                    let update = body["update"].clone();
                    let mut posts = requests.lock().await;
                    posts.push(update.clone());
                    let mut server = write.lock().await;
                    if posts.len() == 1 {
                        return (StatusCode::FORBIDDEN, Json(json!({})));
                    }
                    server["endless_feel"] = update["endless_feel"].clone();
                    (StatusCode::OK, Json(server.clone()))
                },
            ),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let open = |token: &str| {
            EndlessEngine::new(
                pool.clone(),
                crate::test_http_client(),
                Some(format!("http://{addr}")),
                Arc::new(RwLock::new(Some(SoulbeetAuth::Bearer(token.to_owned())))),
            )
        };
        let original = open("first-session");
        let fetched = original
            .sync_endless_settings(EndlessSettings::default(), None, false, None, false)
            .await
            .unwrap();
        assert_eq!(fetched.sync, EndlessSync::Current);
        let mut next = fetched.settings.clone();
        next.feel = EndlessFeel::Tight;
        let pending = original
            .sync_endless_settings(fetched.settings, Some(next.clone()), false, None, true)
            .await
            .unwrap();
        assert_eq!(pending.sync, EndlessSync::Offline);
        assert_eq!(pending.settings, next);

        let other = open("other-session");
        let unknown = other
            .sync_endless_settings(EndlessSettings::default(), None, true, None, true)
            .await
            .unwrap();
        assert_eq!(unknown.sync, EndlessSync::Unavailable);
        assert_ne!(unknown.settings, next);

        let reopened = open("first-session").with_offline_only(offline.clone());
        remote.lock().await["endless_batch_size"] = json!(17);
        let read = reopened
            .sync_endless_settings(next.clone(), None, false, None, false)
            .await
            .unwrap();
        assert_eq!(read.settings.batch_size, 17);
        assert_eq!(read.settings.feel, EndlessFeel::Tight);
        assert!(posts.lock().await.is_empty());

        disconnect.store(true, Ordering::SeqCst);
        let interrupted = reopened
            .sync_endless_settings(next.clone(), None, true, None, false)
            .await
            .unwrap();
        assert_eq!(interrupted.sync, EndlessSync::Offline);
        assert!(posts.lock().await.is_empty());
        offline.store(false, Ordering::SeqCst);

        let failed = reopened
            .sync_endless_settings(next.clone(), None, true, None, false)
            .await
            .unwrap();
        assert_eq!(failed.sync, EndlessSync::Failed);
        assert_eq!(failed.settings.feel, EndlessFeel::Tight);
        assert_eq!(
            posts.lock().await[0],
            json!({
                "expected_user_id":"first",
                "expected_endless_feel":"adventurous",
                "endless_feel":"tight"
            })
        );
        remote.lock().await["endless_feel"] = json!("balanced");
        let conflict = reopened
            .sync_endless_settings(next.clone(), None, true, None, false)
            .await
            .unwrap();
        assert_eq!(conflict.sync, EndlessSync::Conflict);
        assert_eq!(posts.lock().await.len(), 1);
        let saved = reopened
            .sync_endless_settings(next.clone(), None, true, Some(true), false)
            .await
            .unwrap();
        assert_eq!(saved.sync, EndlessSync::Current);
        assert_eq!(saved.settings.batch_size, 17);
        assert_eq!(saved.settings.feel, EndlessFeel::Tight);
        assert_eq!(posts.lock().await[1]["expected_endless_feel"], "balanced");
        let again = reopened
            .sync_endless_settings(next, None, true, None, false)
            .await
            .unwrap();
        assert_eq!(saved, again);
        assert_eq!(posts.lock().await.len(), 2);
        server.abort();
    }

    #[test]
    fn endless_settings_read_finishing_after_an_edit_still_detects_the_conflict() {
        let before = EndlessSettings::default();
        let server = ServerEndlessSettingsWire {
            user_id: "first".into(),
            supports_settings_preconditions: true,
            endless_enabled: false,
            endless_feel: EndlessFeel::Adventurous,
            endless_batch_size: 11,
            endless_trigger_remaining: 3,
            endless_include_discovery: true,
        };
        let mut cache = EndlessCache::confirmed(server.settings());
        let next = EndlessSettings {
            batch_size: 13,
            ..before.clone()
        };
        cache.apply(&before, next);
        let (patch, conflict) = cache.reconcile(&server, None);
        assert!(conflict);
        assert_eq!(patch, json!({}));
        assert_eq!(cache.local.batch_size, 13);
        assert_eq!(cache.local.feel, EndlessFeel::Adventurous);
        assert_eq!(cache.base.batch_size, 5);
    }

    #[test]
    fn endless_settings_use_server_discards_only_conflicting_fields() {
        let mut cache = EndlessCache::confirmed(EndlessSettings::default());
        cache.local.feel = EndlessFeel::Adventurous;
        cache.local.trigger_remaining = 4;
        let server = ServerEndlessSettingsWire {
            user_id: "first".into(),
            supports_settings_preconditions: true,
            endless_enabled: false,
            endless_feel: EndlessFeel::Tight,
            endless_batch_size: 11,
            endless_trigger_remaining: 2,
            endless_include_discovery: true,
        };
        let (patch, conflict) = cache.reconcile(&server, Some(false));
        assert!(!conflict);
        assert_eq!(cache.local.feel, EndlessFeel::Tight);
        assert_eq!(cache.local.batch_size, 11);
        assert_eq!(
            patch,
            json!({
                "expected_endless_trigger_remaining": 2,
                "endless_trigger_remaining": 4
            })
        );
    }

    #[tokio::test]
    async fn offline_endless_and_radio_localize_reason_labels_for_all_locales() {
        let pool = setup_pool().await;
        let mut seed = make_track("seed", "Aerodynamic", "Daft Punk", "Discovery", Some("Electronic"), Some(2001));
        seed.user_rating = 5;
        let cand_genre = make_track("cand-genre", "Genesis", "Justice", "Cross", Some("Electronic"), Some(2007));
        let mut cand_fav = make_track("cand-fav", "La Femme d'Argent", "Air", "Moon Safari", Some("Ambient"), Some(1998));
        cand_fav.starred = true;
        cand_fav.user_rating = 5;
        for track in [&seed, &cand_genre, &cand_fav] {
            db::upsert_track(&pool, track, false).await.unwrap();
        }

        for locale in [Locale::Fr, Locale::De, Locale::Es, Locale::Ru] {
            let t = Translator(locale);
            let locale_state = Arc::new(LocaleState::new(Some(locale.bcp47().into()), locale));
            let engine = EndlessEngine::new(
                pool.clone(),
                crate::test_http_client(),
                None,
                Arc::new(RwLock::new(None)),
            )
            .with_locale_state(locale_state);

            // Offline endless_next returns localized reason_label matching Translator(locale)
            let resp = engine
                .endless_next(
                    EndlessRequest {
                        recent_played_ids: vec!["seed".into()],
                        count: Some(2),
                        ..Default::default()
                    },
                    false,
                )
                .await
                .unwrap();
            assert_eq!(resp.tracks.len(), 2);
            let by_id: HashMap<&str, &str> = resp
                .tracks
                .iter()
                .map(|tr| (tr.song_id.as_str(), tr.reason_label.as_str()))
                .collect();
            assert_eq!(by_id.get("cand-genre"), Some(&t.endless_reason_same_genre()));
            assert_eq!(by_id.get("cand-fav"), Some(&t.endless_reason_from_favorites()));

            // Offline start_radio (seed track) uses localized Radio seed label
            let radio_seed = engine
                .start_radio(Some("seed".into()), None, 3, false)
                .await
                .unwrap();
            assert_eq!(radio_seed[0].reason_label, t.endless_reason_radio_seed());

            // Offline start_radio (artist) uses localized Artist radio label
            let artist_radio = engine
                .start_radio(None, Some("Daft Punk".into()), 3, false)
                .await
                .unwrap();
            assert_eq!(artist_radio[0].reason_label, t.endless_reason_artist_radio());
        }
    }
}
