//! Typed Rust/WASM bridge to the plain-JS Media Engine (`web/assets/audio_engine.js`).
//!
//! Pure DTOs, artwork URL resolution, next-track pre-resolution, and MediaSession action
//! helpers compile under both `web` and `test` so native `cargo test` validates the full
//! contract without requiring a browser runtime.

use serde::{Deserialize, Serialize};
use shared::client::{ActiveDiscoveryPlay, NavidromeSessionInfo};
use shared::replaygain::compute_replay_gain_linear;
use ui::{
    subsonic_cover_art_url, subsonic_stream_url, subsonic_stream_url_transcode, web_cover_art_url,
    PlaybackStatus, PlayerState, PlayerTrack, RepeatMode,
};

const ARTWORK_SIZES: [u32; 4] = [96, 192, 256, 512];

/// Target format for proactive and runtime web playback transcoding fallback.
pub const WEB_FALLBACK_TRANSCODE_FORMAT: &str = "mp3";
/// Maximum bitrate (kbps) requested from Navidrome for fallback MP3 transcoding.
pub const WEB_FALLBACK_TRANSCODE_BITRATE_KBPS: u32 = 320;

const KNOWN_AUDIO_SUFFIXES: &[&str] = &[
    "flac", "mp3", "m4a", "mp4", "m4b", "aac", "alac", "wav", "aiff", "aif", "ogg", "oga", "opus",
    "webm", "wma", "wv", "ape", "mpc", "dsf", "dff", "tak", "tta", "shn",
];

/// Resolves a normalized lowercase audio file suffix from `track.suffix`, falling back
/// to the first whitespace-separated token of `track.codec_badge` when it matches a known
/// audio extension.
pub fn resolve_track_suffix(track: &PlayerTrack) -> Option<String> {
    if let Some(raw) = track.suffix.as_deref() {
        let cleaned = raw.trim().trim_start_matches('.');
        if !cleaned.is_empty() {
            return Some(cleaned.to_ascii_lowercase());
        }
    }
    let badge = track.codec_badge.as_deref()?;
    let first = badge
        .split_whitespace()
        .next()?
        .trim()
        .trim_start_matches('.')
        .to_ascii_lowercase();
    KNOWN_AUDIO_SUFFIXES
        .contains(&first.as_str())
        .then_some(first)
}

/// Builds a transcoded MP3 fallback stream URL for web playback.
/// Returns `None` for tracks already encoded as MP3 (Navidrome treats MP3 -> MP3 as a no-op
/// raw fallback) or when the track ID is empty.
pub fn build_fallback_stream_url(
    info: &NavidromeSessionInfo,
    track: &PlayerTrack,
) -> Option<String> {
    if track.id.trim().is_empty() {
        return None;
    }
    if resolve_track_suffix(track).as_deref() == Some(WEB_FALLBACK_TRANSCODE_FORMAT) {
        return None;
    }
    Some(subsonic_stream_url_transcode(
        info,
        &track.id,
        WEB_FALLBACK_TRANSCODE_FORMAT,
        WEB_FALLBACK_TRANSCODE_BITRATE_KBPS,
    ))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BridgeArtworkEntry {
    pub src: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sizes: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BridgeMediaActions {
    pub play: bool,
    pub pause: bool,
    pub previoustrack: bool,
    pub nexttrack: bool,
    pub seekto: bool,
    pub stop: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BridgeNextTrackSpec {
    pub track_id: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suffix: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub artwork: Vec<BridgeArtworkEntry>,
    pub duration: f64,
    pub is_discovery: bool,
    pub discovery_track_id: Option<String>,
    pub rg_linear: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BridgeLoadTrackSpec {
    pub track_id: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suffix: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub artwork: Vec<BridgeArtworkEntry>,
    pub duration: f64,
    pub autoplay: bool,
    pub defer_autoplay_until_metadata: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seek_secs: Option<f64>,
    pub is_discovery: bool,
    pub discovery_track_id: Option<String>,
    pub active_play: Option<ActiveDiscoveryPlay>,
    pub restoring: bool,
    pub volume: f32,
    pub muted: bool,
    pub rg_linear: f32,
    pub replay_gain_active: bool,
    pub allow_gain_graph: bool,
    pub repeat_one: bool,
    pub remote_controlled: bool,
    pub next_track: Option<BridgeNextTrackSpec>,
    pub media_actions: BridgeMediaActions,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BridgeGainSpec {
    pub volume: f32,
    pub muted: bool,
    pub rg_linear: f32,
    pub replay_gain_active: bool,
    pub allow_gain_graph: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BridgeMediaTrackMeta {
    pub track_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub artwork: Vec<BridgeArtworkEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BridgeMediaSessionSyncSpec {
    pub remote_controlled: bool,
    pub track: Option<BridgeMediaTrackMeta>,
    pub actions: BridgeMediaActions,
    pub force_position: bool,
    /// The song is on its way. The engine cannot know it while nothing is loaded.
    pub active: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BridgeEngineSnapshot {
    #[serde(default)]
    pub gen: u64,
    #[serde(default)]
    pub track_id: Option<String>,
    #[serde(default)]
    pub next_track_id: Option<String>,
    #[serde(default)]
    pub paused: bool,
    #[serde(default)]
    pub ended: bool,
    #[serde(default, rename = "loop")]
    pub loop_enabled: bool,
    #[serde(default)]
    pub ready_state: u16,
    #[serde(default)]
    pub current_time: f64,
    #[serde(default)]
    pub duration: f64,
    #[serde(default)]
    pub is_ios: bool,
    #[serde(default)]
    pub gain_stage: String,
    #[serde(default)]
    pub scrobble_accum_secs: f64,
    #[serde(default)]
    pub active_play: Option<ActiveDiscoveryPlay>,
    #[serde(default)]
    pub using_fallback: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum AudioEngineEvent {
    #[serde(rename_all = "camelCase")]
    Timeupdate {
        gen: u64,
        track_id: String,
        current_time: f64,
        duration: f64,
    },
    #[serde(rename_all = "camelCase")]
    Loadedmetadata {
        gen: u64,
        track_id: String,
        duration: f64,
        applied_seek: Option<f64>,
        should_auto_resume: bool,
    },
    #[serde(rename_all = "camelCase")]
    Playing {
        gen: u64,
        track_id: String,
        current_time: f64,
        duration: f64,
    },
    #[serde(rename_all = "camelCase")]
    Buffering { gen: u64, track_id: String },
    #[serde(rename_all = "camelCase")]
    Pause {
        gen: u64,
        track_id: String,
        current_time: f64,
        duration: f64,
    },
    #[serde(rename_all = "camelCase")]
    Ended { gen: u64, track_id: String },
    #[serde(rename_all = "camelCase")]
    TrackAdvanced {
        gen: u64,
        from_track_id: String,
        to_track_id: String,
        duration: f64,
        trigger: String,
    },
    #[serde(rename_all = "camelCase")]
    TrackRepeated { gen: u64, track_id: String },
    /// The engine loads the same song again by itself.
    #[serde(rename_all = "camelCase")]
    Recovering { gen: u64, track_id: String },
    #[serde(rename_all = "camelCase")]
    Error { gen: u64, track_id: String },
    #[serde(rename_all = "camelCase")]
    PlayRejected {
        gen: u64,
        track_id: String,
        not_allowed: bool,
        name: String,
        message: String,
    },
    #[serde(rename_all = "camelCase")]
    ScrobbleNowPlaying { track_id: String, user_id: String },
    #[serde(rename_all = "camelCase")]
    ScrobbleSubmit { track_id: String, user_id: String },
    DiscoveryPlay { play: ActiveDiscoveryPlay },
    #[serde(rename_all = "camelCase")]
    ClassifyPlay {
        play_id: String,
        track_id: String,
        user_id: String,
    },
    #[serde(rename_all = "camelCase")]
    MediaAction {
        action: String,
        seek_time: Option<f64>,
    },
    #[serde(rename_all = "camelCase")]
    VisibilitySync {
        gen: u64,
        track_id: String,
        paused: bool,
        ended: bool,
        ready_state: u16,
        current_time: f64,
        duration: f64,
    },
    #[serde(rename_all = "camelCase")]
    PageHide {
        gen: u64,
        track_id: String,
        current_time: f64,
        duration: f64,
    },
    /// Of a song that is not in the library, apart from everything above.
    Clip { attempt: u64, state: ClipSaid },
}

/// What the engine tells of a clip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ClipSaid {
    Ready,
    Sounding,
    Ended,
    Failed,
    Interrupted,
    /// The page is out of sight.
    Left,
}

pub fn resolve_absolute_url(raw: &str, origin: Option<&str>) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with("https://")
        || trimmed.starts_with("http://")
        || trimmed.starts_with("data:")
        || trimmed.starts_with("blob:")
    {
        return Some(trimmed.to_string());
    }
    if trimmed.starts_with('/') && !trimmed.starts_with("//") {
        if let Some(orig) = origin.map(str::trim).filter(|o| !o.is_empty()) {
            return Some(format!("{}{trimmed}", orig.trim_end_matches('/')));
        }
        return Some(trimmed.to_string());
    }
    None
}

fn has_subsonic_query_auth(nav: &NavidromeSessionInfo) -> bool {
    !nav.subsonic_token.trim().is_empty() && !nav.subsonic_salt.trim().is_empty()
}

fn extract_cover_art_id(track: &PlayerTrack) -> Option<String> {
    if let Some(cid) = track
        .cover_art_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(cid.to_string());
    }
    let raw = track.cover_art_url.as_deref()?.trim();
    let rest = raw.strip_prefix("/api/cover-art/")?;
    let base = rest.split('?').next().unwrap_or("").trim();
    if base.is_empty() {
        None
    } else {
        Some(base.to_string())
    }
}

/// Builds MediaSession artwork URLs. When Subsonic `u/t/s` credentials are available,
/// prefers `getCoverArt.view` URLs so iOS Lock Screen artwork fetches succeed even when
/// iOS isolates `HttpOnly` session cookies from background media artwork fetchers.
pub fn build_bridge_artwork_entries(
    track: &PlayerTrack,
    nav: Option<&NavidromeSessionInfo>,
    origin: Option<&str>,
) -> Vec<BridgeArtworkEntry> {
    if let Some(cid) = extract_cover_art_id(track) {
        if let Some(info) = nav.filter(|n| has_subsonic_query_auth(n)) {
            return ARTWORK_SIZES
                .into_iter()
                .filter_map(|size| {
                    let path = subsonic_cover_art_url(info, &cid, size);
                    let src = resolve_absolute_url(&path, origin)?;
                    Some(BridgeArtworkEntry {
                        src,
                        sizes: Some(format!("{size}x{size}")),
                    })
                })
                .collect();
        }
        return ARTWORK_SIZES
            .into_iter()
            .filter_map(|size| {
                let path = web_cover_art_url(&cid, size);
                let src = resolve_absolute_url(&path, origin)?;
                Some(BridgeArtworkEntry {
                    src,
                    sizes: Some(format!("{size}x{size}")),
                })
            })
            .collect();
    }

    let Some(raw_url) = track
        .cover_art_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return Vec::new();
    };
    resolve_absolute_url(raw_url, origin)
        .map(|src| vec![BridgeArtworkEntry { src, sizes: None }])
        .unwrap_or_default()
}

pub fn build_media_track_meta(
    track: &PlayerTrack,
    nav: Option<&NavidromeSessionInfo>,
    origin: Option<&str>,
) -> BridgeMediaTrackMeta {
    BridgeMediaTrackMeta {
        track_id: track.id.clone(),
        title: track.title.trim().to_string(),
        artist: track.artist.trim().to_string(),
        album: track
            .album
            .as_deref()
            .map(str::trim)
            .unwrap_or_default()
            .to_string(),
        artwork: build_bridge_artwork_entries(track, nav, origin),
    }
}

/// What the lock screen and the media keys panel show. The reason of a failure stands in the
/// artist's place, as in the player bar.
pub fn build_media_session(
    state: &PlayerState,
    t: ui::Translator,
    nav: Option<&NavidromeSessionInfo>,
    origin: Option<&str>,
    remote_controlled: bool,
) -> BridgeMediaSessionSyncSpec {
    let track = state.current_track.as_ref().filter(|_| !remote_controlled).map(|track| {
        let mut meta = build_media_track_meta(track, nav, origin);
        if let Some(notice) = state.playback_notice().filter(|notice| notice.failure().is_some()) {
            meta.artist = ui::playback_notice_label(t, notice).to_string();
        }
        meta
    });
    BridgeMediaSessionSyncSpec {
        remote_controlled,
        track,
        actions: build_media_actions(state, remote_controlled),
        force_position: false,
        active: state.status.is_active(),
    }
}

/// Returns `true` when the engine should loop the active track in place without
/// re-opening the HTTP stream (`RepeatMode::One` or a single-track `RepeatMode::All` queue).
pub fn should_repeat_one(state: &PlayerState) -> bool {
    state.current_track.is_some()
        && (state.repeat == RepeatMode::One
            || (state.repeat == RepeatMode::All && state.queue.len() == 1))
}

pub fn compute_track_rg_linear(track: &PlayerTrack, state: &PlayerState) -> f32 {
    compute_replay_gain_linear(
        track.replay_gain.as_ref(),
        state.replay_gain_mode,
        state.replay_gain_preamp_db,
        state.is_album_context(),
        true,
    )
}

/// Builds the pre-resolved next-track spec for `audio_engine.js` so track transitions
/// execute synchronously in JS without waiting on WASM, Dioxus renders, or network RPCs.
pub fn build_next_track_spec<F>(
    state: &PlayerState,
    nav: Option<&NavidromeSessionInfo>,
    origin: Option<&str>,
    is_pending_discovery: F,
) -> Option<BridgeNextTrackSpec>
where
    F: Fn(&str) -> bool,
{
    if state.remote_device_id.is_some() || should_repeat_one(state) {
        return None;
    }
    let info = nav?;
    let next = state.peek_next_track()?;
    if next.id.trim().is_empty() {
        return None;
    }
    if state.offline_only && !next.is_offline_cached {
        return None;
    }
    let url = subsonic_stream_url(info, &next.id);
    let fallback_url = build_fallback_stream_url(info, next);
    let suffix = resolve_track_suffix(next);
    let content_type = next
        .content_type
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    Some(BridgeNextTrackSpec {
        track_id: next.id.clone(),
        url,
        fallback_url,
        suffix,
        content_type,
        title: next.title.trim().to_string(),
        artist: next.artist.trim().to_string(),
        album: next
            .album
            .as_deref()
            .map(str::trim)
            .unwrap_or_default()
            .to_string(),
        artwork: build_bridge_artwork_entries(next, Some(info), origin),
        duration: next.duration_secs.map(f64::from).unwrap_or(0.0),
        is_discovery: next.is_discovery || is_pending_discovery(&next.id),
        discovery_track_id: next.discovery_track_id.clone(),
        rg_linear: compute_track_rg_linear(next, state),
    })
}

/// To a song, to what Endless adds, or to the queue behind New picks.
pub fn next_leads_on(state: &PlayerState) -> bool {
    let endless = state.endless
        && state.repeat == RepeatMode::Off
        && !state.offline_only
        && state.current_track.is_some();
    state.has_next_track() || endless || state.queue_waits()
}

pub fn build_media_actions(state: &PlayerState, remote_controlled: bool) -> BridgeMediaActions {
    if remote_controlled || state.current_track.is_none() {
        return BridgeMediaActions::default();
    }
    let timeline_active = !matches!(state.status, PlaybackStatus::Idle | PlaybackStatus::Error(_));
    BridgeMediaActions {
        play: true,
        pause: timeline_active,
        previoustrack: !state.queue.is_empty(),
        nexttrack: next_leads_on(state),
        seekto: timeline_active,
        stop: timeline_active,
    }
}

#[cfg(feature = "web")]
pub struct JsAudioBridge {
    engine: js_sys::Object,
    _on_event: wasm_bindgen::closure::Closure<dyn FnMut(String)>,
    origin: Option<String>,
}

#[cfg(feature = "web")]
impl JsAudioBridge {
    pub fn create<F>(mut on_event: F) -> Option<Self>
    where
        F: FnMut(AudioEngineEvent) + 'static,
    {
        use wasm_bindgen::closure::Closure;
        use wasm_bindgen::{JsCast, JsValue};

        let window = web_sys::window()?;
        let origin = window
            .location()
            .origin()
            .ok()
            .filter(|o| !o.trim().is_empty() && o != "null");

        let namespace_key = JsValue::from_str("__soulbeetAudio");
        let ns = js_sys::Reflect::get(&window, &namespace_key)
            .ok()?
            .dyn_into::<js_sys::Object>()
            .ok()?;
        let create_fn = js_sys::Reflect::get(&ns, &JsValue::from_str("create"))
            .ok()?
            .dyn_into::<js_sys::Function>()
            .ok()?;

        let cb = Closure::<dyn FnMut(String)>::new(move |raw_json: String| {
            match serde_json::from_str::<AudioEngineEvent>(&raw_json) {
                Ok(ev) => on_event(ev),
                Err(err) => {
                    dioxus::logger::tracing::warn!(
                        "Failed to deserialize audio_engine.js event ({err}): {raw_json}"
                    );
                }
            }
        });

        let engine_val = create_fn
            .call1(&ns, cb.as_ref().unchecked_ref())
            .ok()?;
        let engine = engine_val.dyn_into::<js_sys::Object>().ok()?;

        Some(Self {
            engine,
            _on_event: cb,
            origin,
        })
    }

    pub fn origin(&self) -> Option<&str> {
        self.origin.as_deref()
    }

    fn call_method_json<T: Serialize>(&self, method: &str, payload: &T) -> Option<wasm_bindgen::JsValue> {
        let json = serde_json::to_string(payload).ok()?;
        let js_arg = js_sys::JSON::parse(&json).ok()?;
        self.method(method)?.call1(&self.engine, &js_arg).ok()
    }

    fn call_method_no_args(&self, method: &str) -> Option<wasm_bindgen::JsValue> {
        self.method(method)?.call0(&self.engine).ok()
    }

    fn call_method_one_arg(
        &self,
        method: &str,
        arg: &wasm_bindgen::JsValue,
    ) -> Option<wasm_bindgen::JsValue> {
        self.method(method)?.call1(&self.engine, arg).ok()
    }

    pub fn load_track(&self, spec: &BridgeLoadTrackSpec) -> u64 {
        self.call_method_json("loadTrack", spec)
            .and_then(|v| v.as_f64())
            .map(|n| n.max(0.0) as u64)
            .unwrap_or(0)
    }

    pub fn set_next_track(&self, spec: Option<&BridgeNextTrackSpec>) {
        match spec {
            Some(next) => {
                let _ = self.call_method_json("setNextTrack", next);
            }
            None => {
                let _ = self.call_method_one_arg("setNextTrack", &wasm_bindgen::JsValue::NULL);
            }
        }
    }

    pub fn set_repeat_one(&self, enabled: bool) {
        let _ = self.call_method_one_arg(
            "setRepeatOne",
            &wasm_bindgen::JsValue::from_bool(enabled),
        );
    }

    pub fn set_gain(&self, spec: &BridgeGainSpec) {
        let _ = self.call_method_json("setGain", spec);
    }

    pub fn sync_media_session(&self, spec: &BridgeMediaSessionSyncSpec) {
        let _ = self.call_method_json("syncMediaSession", spec);
    }

    pub fn play(&self, allow_gain_graph: bool) -> u64 {
        self.call_method_one_arg(
            "play",
            &wasm_bindgen::JsValue::from_bool(allow_gain_graph),
        )
        .and_then(|v| v.as_f64())
        .map(|n| n.max(0.0) as u64)
        .unwrap_or(0)
    }

    pub fn pause(&self) {
        let _ = self.call_method_no_args("pause");
    }

    pub fn seek(&self, secs: f64) {
        let _ = self.call_method_one_arg("seek", &wasm_bindgen::JsValue::from_f64(secs));
    }

    pub fn clear(&self) -> u64 {
        self.call_method_no_args("clear")
            .and_then(|v| v.as_f64())
            .map(|n| n.max(0.0) as u64)
            .unwrap_or(0)
    }

    pub fn start_clip(&self, attempt: u64, url: &str) {
        use shared::clips::{CLIP_DEADLINE_MS, CLIP_STALL_MS};
        use wasm_bindgen::JsValue;
        let args = js_sys::Array::of4(
            &JsValue::from_f64(attempt as f64),
            &JsValue::from_str(url),
            &JsValue::from_f64(CLIP_DEADLINE_MS as f64),
            &JsValue::from_f64(CLIP_STALL_MS as f64),
        );
        if let Some(start) = self.method("startClip") {
            let _ = start.apply(&self.engine, &args);
        }
    }

    pub fn sound_clip(&self, attempt: u64) {
        let _ = self.call_method_one_arg("soundClip", &wasm_bindgen::JsValue::from_f64(attempt as f64));
    }

    pub fn stop_clip(&self, attempt: u64) {
        let _ = self.call_method_one_arg("stopClip", &wasm_bindgen::JsValue::from_f64(attempt as f64));
    }

    /// An older engine from the cache of the browser cannot.
    pub fn plays_clips(&self) -> bool {
        self.method("startClip").is_some()
    }

    fn method(&self, name: &str) -> Option<js_sys::Function> {
        use wasm_bindgen::JsCast;
        js_sys::Reflect::get(&self.engine, &wasm_bindgen::JsValue::from_str(name))
            .ok()?
            .dyn_into()
            .ok()
    }

    pub fn set_history_context(
        &self,
        user_id: &str,
        generation: Option<i64>,
        resolved: bool,
        incomplete: bool,
        pending: &std::collections::HashMap<&str, &str>,
        promoted: &[&str],
    ) {
        let _ = self.call_method_json("setHistoryContext", &serde_json::json!({
            "userId": user_id,
            "generation": generation,
            "resolved": resolved,
            "incomplete": incomplete,
            "pending": pending,
            "promoted": promoted,
        }));
    }

    pub fn set_play_classification(&self, play_id: &str, preview: Option<bool>) {
        let _ = self.call_method_json("setPlayClassification", &serde_json::json!({
            "playId": play_id,
            "preview": preview,
        }));
    }

    pub fn set_discovery(&self, track_id: &str, is_discovery: bool) {
        use wasm_bindgen::{JsCast, JsValue};
        let Ok(func_val) = js_sys::Reflect::get(&self.engine, &JsValue::from_str("setDiscovery"))
        else {
            return;
        };
        if let Ok(func) = func_val.dyn_into::<js_sys::Function>() {
            let _ = func.call2(
                &self.engine,
                &JsValue::from_str(track_id),
                &JsValue::from_bool(is_discovery),
            );
        }
    }

    /// iOS WebKit reserves playback volume for the device's own controls.
    pub fn can_set_volume(&self) -> bool {
        self.call_method_no_args("isIos").and_then(|v| v.as_bool()) == Some(false)
    }

    pub fn snapshot(&self) -> BridgeEngineSnapshot {
        self.call_method_no_args("getSnapshot")
            .and_then(|val| js_sys::JSON::stringify(&val).ok())
            .and_then(|s| s.as_string())
            .and_then(|json| serde_json::from_str::<BridgeEngineSnapshot>(&json).ok())
            .unwrap_or_default()
    }
}

#[cfg(feature = "web")]
impl Drop for JsAudioBridge {
    fn drop(&mut self) {
        let _ = self.call_method_no_args("destroy");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dioxus::prelude::*;

    fn sample_track(id: &str, title: &str) -> PlayerTrack {
        PlayerTrack {
            id: id.to_string(),
            title: title.to_string(),
            artist: "Artist".to_string(),
            album: Some("Album".to_string()),
            duration_secs: Some(200),
            cover_art_id: Some(format!("cov-{id}")),
            cover_art_url: Some(format!("/api/cover-art/cov-{id}?size=300")),
            ..Default::default()
        }
    }

    #[test]
    fn the_system_panel_says_why_a_song_does_not_play() {
        let t = ui::Translator::new(ui::Locale::En);
        for (status, artist, active) in [
            (PlaybackStatus::Playing, "Artist", true),
            (PlaybackStatus::Recovering(ui::Recovery::Automatic), "Artist", true),
            (
                PlaybackStatus::Error(ui::PlaybackFailure::Server),
                "Server not answering",
                false,
            ),
            (
                PlaybackStatus::Error(ui::PlaybackFailure::Missing),
                "Removed from library",
                false,
            ),
        ] {
            let mut state = PlayerState::default();
            state.current_track = Some(sample_track("a", "Night Drive"));
            state.status = status;
            let shown = build_media_session(&state, t, None, None, false);
            let track = shown.track.expect("a song");
            assert_eq!((track.title.as_str(), track.artist.as_str()), ("Night Drive", artist));
            assert_eq!(shown.active, active);
            assert!(build_media_session(&state, t, None, None, true).track.is_none());
        }
    }

    fn sample_nav(with_subsonic_auth: bool) -> NavidromeSessionInfo {
        NavidromeSessionInfo {
            base_url: "/api/navidrome-proxy".to_string(),
            username: "alice".to_string(),
            subsonic_token: if with_subsonic_auth {
                "tok123".to_string()
            } else {
                String::new()
            },
            subsonic_salt: if with_subsonic_auth {
                "salt456".to_string()
            } else {
                String::new()
            },
            api_version: "1.16.1".to_string(),
            client_name: "Soulbeet".to_string(),
            server_version: None,
        }
    }

    #[test]
    fn artwork_entries_prefer_subsonic_query_auth_when_available() {
        let track = sample_track("s1", "Song 1");
        let nav = sample_nav(true);
        let entries = build_bridge_artwork_entries(&track, Some(&nav), Some("https://music.test"));
        assert_eq!(entries.len(), 4);
        assert!(entries[0]
            .src
            .starts_with("https://music.test/api/navidrome-proxy/rest/getCoverArt.view?id=cov-s1&size=96&"));
        assert!(entries[0].src.contains("t=tok123"));
        assert!(entries[0].src.contains("s=salt456"));
        assert_eq!(entries[3].sizes.as_deref(), Some("512x512"));
    }

    #[test]
    fn artwork_entries_fallback_to_cover_art_proxy_without_subsonic_auth() {
        let track = sample_track("s1", "Song 1");
        let nav = sample_nav(false);
        let entries = build_bridge_artwork_entries(&track, Some(&nav), Some("https://music.test"));
        assert_eq!(entries.len(), 4);
        assert_eq!(entries[0].src, "https://music.test/api/cover-art/cov-s1?size=96");
    }

    #[test]
    fn build_next_track_spec_respects_repeat_and_offline_guard() {
        let nav = sample_nav(true);
        let mut state = PlayerState::default();
        let t1 = sample_track("s1", "One");
        let t2 = sample_track("s2", "Two");
        state.queue = vec![t1.clone(), t2.clone()];
        state.queue_index = Some(0);
        state.current_track = Some(t1);

        let next = build_next_track_spec(&state, Some(&nav), Some("https://music.test"), |_| false)
            .expect("should resolve next track");
        assert_eq!(next.track_id, "s2");
        assert!(next.url.contains("/rest/stream.view?id=s2&"));

        // RepeatMode::One loops current track in place; next_track must be None.
        state.repeat = RepeatMode::One;
        assert!(should_repeat_one(&state));
        assert!(build_next_track_spec(&state, Some(&nav), None, |_| false).is_none());

        // Offline-only blocks uncached next track.
        state.repeat = RepeatMode::Off;
        state.offline_only = true;
        assert!(build_next_track_spec(&state, Some(&nav), None, |_| false).is_none());
    }

    #[test]
    fn build_next_track_spec_wraps_on_repeat_all_and_loops_single_track() {
        let nav = sample_nav(true);
        let mut state = PlayerState::default();
        let t1 = sample_track("s1", "One");
        let t2 = sample_track("s2", "Two");
        state.queue = vec![t1.clone(), t2.clone()];
        state.queue_index = Some(1);
        state.current_track = Some(t2);
        state.repeat = RepeatMode::All;

        let next = build_next_track_spec(&state, Some(&nav), None, |_| false)
            .expect("repeat all should wrap to index 0");
        assert_eq!(next.track_id, "s1");

        // Single-track RepeatMode::All uses repeat_one in-place loop.
        state.queue = vec![t1.clone()];
        state.queue_index = Some(0);
        state.current_track = Some(t1);
        assert!(should_repeat_one(&state));
        assert!(build_next_track_spec(&state, Some(&nav), None, |_| false).is_none());
    }

    #[test]
    fn media_actions_keep_next_enabled_when_endless_is_on() {
        let mut state = PlayerState::default();
        let t1 = sample_track("s1", "Only");
        state.queue = vec![t1.clone()];
        state.queue_index = Some(0);
        state.current_track = Some(t1);
        state.status = PlaybackStatus::Playing;
        state.endless = false;

        let actions_off = build_media_actions(&state, false);
        assert!(!actions_off.nexttrack);

        state.endless = true;
        let actions_on = build_media_actions(&state, false);
        assert!(actions_on.nexttrack);

        // RepeatMode::One disables Endless refill, so single-track queue disables nexttrack.
        state.repeat = RepeatMode::One;
        let actions_repeat_one = build_media_actions(&state, false);
        assert!(!actions_repeat_one.nexttrack);
    }

    #[test]
    fn next_is_offered_on_the_last_new_pick_while_a_queue_waits() {
        let offered = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let mut dom = VirtualDom::new_with_props(
            |offered: std::rc::Rc<std::cell::RefCell<Vec<bool>>>| {
                rsx! { ui::LocalPlayerProvider { Presses { offered } } }
            },
            offered.clone(),
        );
        dom.rebuild_in_place();
        assert_eq!(*offered.borrow(), [false, true, false]);
    }

    /// Whether Next is offered on the last pick alone, with a queue behind it, and after that.
    #[component]
    fn Presses(offered: std::rc::Rc<std::cell::RefCell<Vec<bool>>>) -> Element {
        let player = ui::use_player();
        use_hook(|| {
            let next = || build_media_actions(&player.state_signal().peek(), false).nexttrack;
            let pick = || player.play_queue(vec![sample_track("pick", "Pick")], 0);
            player.state_signal().write().endless = false;
            player.preview(pick);
            offered.borrow_mut().push(next());
            player.play_queue(vec![sample_track("song", "Song")], 0);
            player.preview(pick);
            offered.borrow_mut().push(next());
            pick();
            offered.borrow_mut().push(next());
        });
        rsx! {}
    }

    #[test]
    fn audio_engine_events_deserialize_from_js_json() {
        let adv: AudioEngineEvent = serde_json::from_str(
            r#"{"type":"trackAdvanced","gen":4,"fromTrackId":"a","toTrackId":"b","duration":185.5,"trigger":"ios_preempt"}"#,
        )
        .expect("trackAdvanced");
        assert_eq!(
            adv,
            AudioEngineEvent::TrackAdvanced {
                gen: 4,
                from_track_id: "a".to_string(),
                to_track_id: "b".to_string(),
                duration: 185.5,
                trigger: "ios_preempt".to_string(),
            }
        );

        let scrob: AudioEngineEvent =
            serde_json::from_str(r#"{"type":"scrobbleSubmit","trackId":"s42","userId":"a"}"#)
                .expect("scrobbleSubmit");
        assert_eq!(
            scrob,
            AudioEngineEvent::ScrobbleSubmit {
                track_id: "s42".to_string(),
                user_id: "a".to_string(),
            }
        );

        let discovery: AudioEngineEvent = serde_json::from_str(
            r#"{"type":"discoveryPlay","play":{"song_id":"p","play_id":"event","discovery_track_id":"row","generation":2,"expected_user_id":"a","expected_server":"https://music.test","started_at_ms":10000,"listened_ms":60000,"is_preview":true,"submitted":true}}"#,
        )
        .expect("discoveryPlay");
        for (said, state) in [("ready", ClipSaid::Ready), ("left", ClipSaid::Left)] {
            let clip = format!(r#"{{"type":"clip","attempt":3,"state":"{said}"}}"#);
            let clip: AudioEngineEvent = serde_json::from_str(&clip).expect("clip");
            assert_eq!(clip, AudioEngineEvent::Clip { attempt: 3, state });
        }
        assert!(matches!(
            discovery,
            AudioEngineEvent::DiscoveryPlay { play }
                if play.generation == Some(2) && play.submitted && play.song_id == "p"
        ));

        let vis: AudioEngineEvent = serde_json::from_str(
            r#"{"type":"visibilitySync","gen":2,"trackId":"s1","paused":false,"ended":false,"readyState":4,"currentTime":45.2,"duration":210.0}"#,
        )
        .expect("visibilitySync");
        assert!(matches!(
            vis,
            AudioEngineEvent::VisibilitySync {
                paused: false,
                ready_state: 4,
                ..
            }
        ));
    }

    #[test]
    fn bridge_command_dtos_serialize_camel_case_wire_contract() {
        let track = sample_track("s1", "  Song 1  ");
        let nav = sample_nav(true);
        let meta = build_media_track_meta(&track, Some(&nav), Some("https://music.test"));
        assert_eq!(meta.title, "Song 1");
        assert_eq!(meta.artwork.len(), 4);

        let load = BridgeLoadTrackSpec {
            track_id: meta.track_id.clone(),
            url: "/api/navidrome-proxy/rest/stream.view?id=s1".to_string(),
            fallback_url: Some(
                "/api/navidrome-proxy/rest/stream.view?id=s1&format=mp3&maxBitRate=320"
                    .to_string(),
            ),
            suffix: Some("opus".to_string()),
            content_type: Some("audio/ogg".to_string()),
            title: meta.title.clone(),
            artist: meta.artist.clone(),
            album: meta.album.clone(),
            artwork: meta.artwork.clone(),
            duration: 200.0,
            autoplay: true,
            defer_autoplay_until_metadata: false,
            seek_secs: Some(12.5),
            is_discovery: false,
            discovery_track_id: None,
            active_play: None,
            restoring: false,
            volume: 0.8,
            muted: false,
            rg_linear: 0.9,
            replay_gain_active: true,
            allow_gain_graph: true,
            repeat_one: false,
            remote_controlled: false,
            next_track: None,
            media_actions: BridgeMediaActions::default(),
        };
        let load_json = serde_json::to_value(&load).unwrap();
        assert_eq!(load_json["trackId"], "s1");
        assert_eq!(
            load_json["fallbackUrl"],
            "/api/navidrome-proxy/rest/stream.view?id=s1&format=mp3&maxBitRate=320"
        );
        assert_eq!(load_json["suffix"], "opus");
        assert_eq!(load_json["contentType"], "audio/ogg");
        assert_eq!(load_json["deferAutoplayUntilMetadata"], false);
        assert_eq!(load_json["replayGainActive"], true);
        assert_eq!(load_json["repeatOne"], false);

        let gain = BridgeGainSpec {
            volume: 0.5,
            muted: false,
            rg_linear: 1.2,
            replay_gain_active: true,
            allow_gain_graph: true,
        };
        let gain_json = serde_json::to_value(&gain).unwrap();
        assert_eq!(gain_json["rgLinear"], serde_json::json!(1.2f32));
        assert_eq!(gain_json["allowGainGraph"], true);

        let sync = BridgeMediaSessionSyncSpec {
            remote_controlled: false,
            track: Some(meta),
            actions: BridgeMediaActions {
                play: true,
                pause: true,
                previoustrack: true,
                nexttrack: true,
                seekto: true,
                stop: true,
            },
            force_position: true,
            active: true,
        };
        let sync_json = serde_json::to_value(&sync).unwrap();
        assert_eq!(sync_json["forcePosition"], true);
        assert_eq!(sync_json["track"]["trackId"], "s1");

        let snap: BridgeEngineSnapshot = serde_json::from_str(
            r#"{"gen":3,"trackId":"s1","nextTrackId":"s2","paused":false,"ended":false,"loop":true,"readyState":4,"currentTime":42.5,"duration":200.0,"isIos":true,"gainStage":"uninit","scrobbleAccumSecs":40.0,"usingFallback":true}"#,
        )
        .unwrap();
        assert_eq!(snap.gen, 3);
        assert!(snap.loop_enabled);
        assert!(snap.is_ios);
        assert!(snap.using_fallback);
        assert_eq!(snap.next_track_id.as_deref(), Some("s2"));

        let snap_default: BridgeEngineSnapshot = serde_json::from_str(r#"{"gen":1}"#).unwrap();
        assert!(!snap_default.using_fallback);
    }

    #[test]
    fn resolve_track_suffix_prefers_explicit_suffix_and_falls_back_to_codec_badge() {
        let mut t = sample_track("s1", "Track");
        assert_eq!(resolve_track_suffix(&t), None);

        t.codec_badge = Some("FLAC 24/96".to_string());
        assert_eq!(resolve_track_suffix(&t).as_deref(), Some("flac"));

        t.codec_badge = Some("OPUS 160".to_string());
        assert_eq!(resolve_track_suffix(&t).as_deref(), Some("opus"));

        t.codec_badge = Some("WV".to_string());
        assert_eq!(resolve_track_suffix(&t).as_deref(), Some("wv"));

        t.codec_badge = Some("UNKNOWN 320".to_string());
        assert_eq!(resolve_track_suffix(&t), None);

        // Explicit suffix wins over codec_badge and strips leading dots / whitespace.
        t.suffix = Some("  .Opus ".to_string());
        t.codec_badge = Some("FLAC 16/44.1".to_string());
        assert_eq!(resolve_track_suffix(&t).as_deref(), Some("opus"));

        // Blank explicit suffix falls back to codec_badge.
        t.suffix = Some("  .. ".to_string());
        assert_eq!(resolve_track_suffix(&t).as_deref(), Some("flac"));
    }

    #[test]
    fn build_fallback_stream_url_skips_mp3_and_builds_320k_mp3_for_other_formats() {
        let nav = sample_nav(true);

        let mut mp3_track = sample_track("s-mp3", "MP3 Track");
        mp3_track.suffix = Some("MP3".to_string());
        assert_eq!(build_fallback_stream_url(&nav, &mp3_track), None);

        let mut mp3_badge = sample_track("s-mp3b", "MP3 Badge");
        mp3_badge.codec_badge = Some("MP3 320".to_string());
        assert_eq!(build_fallback_stream_url(&nav, &mp3_badge), None);

        let mut opus_track = sample_track("s-opus", "Opus Track");
        opus_track.suffix = Some("opus".to_string());
        let fallback = build_fallback_stream_url(&nav, &opus_track).expect("opus fallback URL");
        assert!(fallback.contains("/rest/stream.view?id=s-opus&"));
        assert!(fallback.ends_with("&format=mp3&maxBitRate=320"));
        assert!(!fallback.contains("estimateContentLength"));

        // Unknown format still receives a fallback URL so runtime error fallback works.
        let unknown_track = sample_track("s-unk", "Unknown Format");
        let unknown_fb =
            build_fallback_stream_url(&nav, &unknown_track).expect("unknown format fallback URL");
        assert!(unknown_fb.ends_with("&format=mp3&maxBitRate=320"));
        assert!(!unknown_fb.contains("estimateContentLength"));
    }

    #[test]
    fn build_next_track_spec_populates_codec_fields_and_camel_case_json() {
        let nav = sample_nav(true);
        let mut state = PlayerState::default();
        let t1 = sample_track("s1", "One");
        let mut t2 = sample_track("s2", "Two");
        t2.suffix = Some("OPUS".to_string());
        t2.content_type = Some("audio/ogg".to_string());
        let mut t3 = sample_track("s3", "Three");
        t3.suffix = Some("mp3".to_string());
        t3.content_type = Some("audio/mpeg".to_string());

        state.queue = vec![t1.clone(), t2, t3];
        state.queue_index = Some(0);
        state.current_track = Some(t1);

        let next = build_next_track_spec(&state, Some(&nav), None, |_| false)
            .expect("should resolve opus next track");
        assert_eq!(next.suffix.as_deref(), Some("opus"));
        assert_eq!(next.content_type.as_deref(), Some("audio/ogg"));
        assert!(next
            .fallback_url
            .as_deref()
            .is_some_and(|u| u.ends_with("&format=mp3&maxBitRate=320")));

        let next_json = serde_json::to_value(&next).unwrap();
        assert_eq!(next_json["suffix"], "opus");
        assert_eq!(next_json["contentType"], "audio/ogg");
        assert!(next_json["fallbackUrl"]
            .as_str()
            .is_some_and(|u| u.ends_with("&format=mp3&maxBitRate=320")));

        // Advance to index 1 so next track is MP3 (no fallbackUrl).
        state.queue_index = Some(1);
        let next_mp3 = build_next_track_spec(&state, Some(&nav), None, |_| false)
            .expect("should resolve mp3 next track");
        assert_eq!(next_mp3.suffix.as_deref(), Some("mp3"));
        assert_eq!(next_mp3.content_type.as_deref(), Some("audio/mpeg"));
        assert_eq!(next_mp3.fallback_url, None);
        let mp3_json = serde_json::to_value(&next_mp3).unwrap();
        assert!(mp3_json.get("fallbackUrl").is_none());
    }
}
