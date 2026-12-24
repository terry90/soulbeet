//! Lightweight OpenSubsonic browser client powered by [`NavidromeSessionInfo`]
//! from `GET /api/client/bootstrap`.
//!
//! Used directly by the Web Studio UI to browse playlists, albums, starred songs,
//! local search hits, and submit OpenSubsonic `scrobble` events without proxying
//! heavy media or browse payloads through Soulbeet's server.

use std::collections::HashMap;

#[cfg(feature = "web")]
use serde::Deserialize;
use shared::client::NavidromeSessionInfo;
#[cfg(feature = "web")]
use shared::playlist_mix::is_of_another;
use shared::recommendation::ContextualMixSummary;
#[cfg(feature = "web")]
use ui::web_cover_art_url;
#[cfg(any(feature = "web", test))]
use ui::PlaybackFailure;
use ui::PlayerTrack;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SubsonicPlaylistSummary {
    pub id: String,
    pub name: String,
    pub song_count: u32,
    pub duration: u32,
    pub cover_art: Option<String>,
    pub comment: String,
    pub owner: String,
    pub public: bool,
    pub is_smart: bool,
    /// It belongs to another listener, so it can not be changed here.
    pub of_another: bool,
    pub category: ui::PlaylistCategory,
}

impl SubsonicPlaylistSummary {
    /// Whether the listener can rename it, delete it and put songs into it.
    pub fn is_editable(&self) -> bool {
        !self.is_smart && !self.of_another && !self.category.is_soulbeet_mix()
    }

    pub fn classify(&self, mixes: &[ContextualMixSummary]) -> ui::PlaylistCategory {
        ui::classify_playlist_category(&self.id, Some(&self.comment), self.of_another, self.is_smart, mixes)
    }

    pub fn mix_sleeve(&self, mixes: &[ContextualMixSummary]) -> Option<String> {
        ui::playlist_mix_sleeve(&self.id, &self.comment, self.of_another, mixes)
    }

    /// Returns the authenticated Web cover-art proxy URL for this playlist's collage artwork.
    /// Falls back to `pl-{id}` when Navidrome omits `coverArt` on non-empty playlists.
    pub fn cover_art_url(&self, size: u32) -> Option<String> {
        if let Some(cid) = self
            .cover_art
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(ui::web_cover_art_url(cid, size));
        }
        let id = self.id.trim();
        if !id.is_empty() && self.song_count > 0 {
            return Some(ui::web_cover_art_url(&format!("pl-{id}"), size));
        }
        None
    }
}

/// Returns `true` when a Navidrome song path sits inside a staged `Discovery/` directory
/// (case-insensitive check for a `discovery` directory segment, e.g. `Discovery/...` or
/// `user/Discovery/...`, supporting both `/` and `\` separators).
#[cfg_attr(not(any(feature = "web", test)), allow(dead_code))]
pub fn is_discovery_path(path: &str) -> bool {
    shared::recommendation::is_discovery_path(path)
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SubsonicAlbumSummary {
    pub id: String,
    pub name: String,
    pub artist: String,
    pub song_count: u32,
    pub year: Option<u32>,
    pub cover_art_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SubsonicArtistSummary {
    pub id: String,
    pub name: String,
    pub album_count: u32,
    pub cover_art_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct NavidromeSearchHits {
    pub songs: Vec<PlayerTrack>,
    pub albums: Vec<SubsonicAlbumSummary>,
    pub artists: Vec<SubsonicArtistSummary>,
}

#[cfg(feature = "web")]
mod wire {
    use super::*;

    #[derive(Debug, Deserialize)]
    pub(super) struct SubsonicEnvelope<T> {
        #[serde(rename = "subsonic-response")]
        pub(super) response: SubsonicBody<T>,
    }

    #[derive(Debug, Deserialize)]
    pub(super) struct SubsonicErrorBody {
        pub(super) code: i32,
        #[serde(default)]
        pub(super) message: Option<String>,
    }

    #[derive(Debug, Deserialize)]
    pub(super) struct SubsonicBody<T> {
        pub(super) status: String,
        #[serde(default)]
        pub(super) error: Option<SubsonicErrorBody>,
        #[serde(flatten)]
        pub(super) data: T,
    }

    #[derive(Debug, Deserialize, Default)]
    pub(super) struct SongDetailData {
        #[serde(default)]
        pub(super) song: Option<RawSong>,
    }

    #[derive(Debug, Deserialize, Default)]
    pub(super) struct PlaylistsData {
        #[serde(default)]
        pub(super) playlists: Option<PlaylistsContainer>,
    }

    #[derive(Debug, Deserialize, Default)]
    pub(super) struct PlaylistsContainer {
        #[serde(default)]
        pub(super) playlist: Vec<RawPlaylist>,
    }

    #[derive(Debug, Deserialize)]
    pub(super) struct RawPlaylist {
        pub(super) id: String,
        pub(super) name: String,
        #[serde(rename = "songCount", default)]
        pub(super) song_count: u32,
        #[serde(default)]
        pub(super) duration: u32,
        #[serde(rename = "coverArt", default)]
        pub(super) cover_art: Option<String>,
        #[serde(default)]
        pub(super) comment: Option<String>,
        #[serde(default)]
        pub(super) owner: Option<String>,
        #[serde(default)]
        pub(super) public: bool,
    }

    #[derive(Debug, Deserialize, Default)]
    pub(super) struct PlaylistDetailData {
        #[serde(default)]
        pub(super) playlist: Option<RawPlaylistDetail>,
    }

    #[derive(Debug, Deserialize, Default)]
    pub(super) struct RawPlaylistDetail {
        #[serde(default)]
        pub(super) id: String,
        #[serde(default)]
        pub(super) name: String,
        #[serde(default)]
        pub(super) duration: u32,
        #[serde(rename = "coverArt", default)]
        pub(super) cover_art: Option<String>,
        #[serde(default)]
        pub(super) comment: Option<String>,
        #[serde(default)]
        pub(super) owner: Option<String>,
        #[serde(default)]
        pub(super) public: bool,
        #[serde(default)]
        pub(super) entry: Vec<RawSong>,
    }

    #[derive(Debug, Deserialize, Default)]
    pub(super) struct AlbumList2Data {
        #[serde(rename = "albumList2", default)]
        pub(super) album_list2: Option<AlbumListContainer>,
    }

    #[derive(Debug, Deserialize, Default)]
    pub(super) struct AlbumListContainer {
        #[serde(default)]
        pub(super) album: Vec<RawAlbum>,
    }

    #[derive(Debug, Deserialize)]
    pub(super) struct RawAlbum {
        pub(super) id: String,
        #[serde(default)]
        pub(super) name: Option<String>,
        #[serde(default)]
        pub(super) title: Option<String>,
        #[serde(default)]
        pub(super) artist: Option<String>,
        #[serde(rename = "songCount", default)]
        pub(super) song_count: u32,
        #[serde(default)]
        pub(super) year: Option<u32>,
        #[serde(rename = "coverArt", default)]
        pub(super) cover_art: Option<String>,
    }

    #[derive(Debug, Deserialize, Default)]
    pub(super) struct AlbumDetailData {
        #[serde(default)]
        pub(super) album: Option<RawAlbumDetail>,
    }

    #[derive(Debug, Deserialize, Default)]
    pub(super) struct RawAlbumDetail {
        #[serde(default)]
        pub(super) id: String,
        #[serde(default)]
        pub(super) name: Option<String>,
        #[serde(default)]
        pub(super) title: Option<String>,
        #[serde(default)]
        pub(super) artist: Option<String>,
        #[serde(rename = "songCount", default)]
        pub(super) song_count: u32,
        #[serde(default)]
        pub(super) year: Option<u32>,
        #[serde(rename = "coverArt", default)]
        pub(super) cover_art: Option<String>,
        #[serde(default)]
        pub(super) song: Vec<RawSong>,
    }

    #[derive(Debug, Deserialize, Default)]
    pub(super) struct Starred2Data {
        #[serde(default)]
        pub(super) starred2: Option<Starred2Container>,
    }

    #[derive(Debug, Deserialize, Default)]
    pub(super) struct Starred2Container {
        #[serde(default)]
        pub(super) song: Vec<RawSong>,
    }

    #[derive(Debug, Deserialize, Default)]
    pub(super) struct Search3Data {
        #[serde(rename = "searchResult3", default)]
        pub(super) search_result3: Option<Search3Container>,
    }

    #[derive(Debug, Deserialize, Default)]
    pub(super) struct Search3Container {
        #[serde(default)]
        pub(super) song: Vec<RawSong>,
        #[serde(default)]
        pub(super) album: Vec<RawAlbum>,
        #[serde(default)]
        pub(super) artist: Vec<RawArtist>,
    }

    #[derive(Debug, Deserialize)]
    pub(super) struct RawArtist {
        pub(super) id: String,
        pub(super) name: String,
        #[serde(rename = "albumCount", default)]
        pub(super) album_count: u32,
        #[serde(rename = "coverArt", default)]
        pub(super) cover_art: Option<String>,
        #[serde(rename = "artistImageUrl", default)]
        pub(super) artist_image_url: Option<String>,
    }

    #[derive(Debug, Deserialize, Default)]
    pub(super) struct ArtistDetailData {
        #[serde(default)]
        pub(super) artist: Option<RawArtistDetail>,
    }

    #[derive(Debug, Deserialize, Default)]
    pub(super) struct RawArtistDetail {
        #[serde(default)]
        pub(super) id: String,
        #[serde(default)]
        pub(super) name: String,
        #[serde(rename = "albumCount", default)]
        pub(super) album_count: u32,
        #[serde(rename = "coverArt", default)]
        pub(super) cover_art: Option<String>,
        #[serde(rename = "artistImageUrl", default)]
        pub(super) artist_image_url: Option<String>,
        #[serde(default)]
        pub(super) album: Vec<RawAlbum>,
    }

    #[derive(Debug, Deserialize, Default)]
    pub(super) struct ArtistsData {
        #[serde(default)]
        pub(super) artists: Option<ArtistsContainer>,
    }

    #[derive(Debug, Deserialize, Default)]
    pub(super) struct ArtistsContainer {
        #[serde(default)]
        pub(super) index: Vec<ArtistIndexBucket>,
    }

    #[derive(Debug, Deserialize, Default)]
    pub(super) struct ArtistIndexBucket {
        #[serde(default)]
        pub(super) artist: Vec<RawArtist>,
    }

    #[derive(Debug, Deserialize)]
    pub(super) struct RawSong {
        #[serde(rename = "albumId", default)]
        pub(super) album_id: Option<String>,
        pub(super) id: String,
        pub(super) title: String,
        #[serde(default)]
        pub(super) artist: Option<String>,
        #[serde(default)]
        pub(super) album: Option<String>,
        #[serde(default)]
        pub(super) track: Option<u32>,
        #[serde(rename = "discNumber", default)]
        pub(super) disc_number: Option<u32>,
        #[serde(rename = "coverArt", default)]
        pub(super) cover_art: Option<String>,
        #[serde(default)]
        pub(super) duration: Option<u32>,
        #[serde(rename = "userRating", default)]
        pub(super) user_rating: Option<u8>,
        #[serde(default)]
        pub(super) starred: Option<String>,
        #[serde(default)]
        pub(super) suffix: Option<String>,
        #[serde(rename = "contentType", default)]
        pub(super) content_type: Option<String>,
        #[serde(rename = "bitRate", default)]
        pub(super) bit_rate: Option<u32>,
        #[serde(rename = "bitDepth", default)]
        pub(super) bit_depth: Option<u32>,
        #[serde(rename = "samplingRate", default)]
        pub(super) sampling_rate: Option<u32>,
        #[serde(default)]
        pub(super) path: Option<String>,
        #[serde(rename = "replayGain", default)]
        pub(super) replay_gain: Option<shared::replaygain::ReplayGainInfo>,
    }

    impl RawSong {
        pub(super) fn into_player_track(self, _info: &NavidromeSessionInfo) -> PlayerTrack {
            let cover_id = self.cover_art.clone().unwrap_or_else(|| self.id.clone());
            let cover_art_url = Some(web_cover_art_url(&cover_id, 256));
            let codec_badge = format_codec_badge(
                self.suffix.as_deref(),
                self.bit_rate,
                self.bit_depth,
                self.sampling_rate,
            );
            let suffix = self
                .suffix
                .as_deref()
                .map(|s| s.trim().trim_start_matches('.'))
                .filter(|s| !s.is_empty())
                .map(str::to_ascii_lowercase);
            let content_type = self
                .content_type
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let is_discovery = self.path.as_deref().is_some_and(is_discovery_path);
            let is_seasonal = (self.path.as_deref())
                .is_some_and(shared::recommendation::is_seasonal_discovery_path);
            let replay_gain = self
                .replay_gain
                .and_then(shared::replaygain::ReplayGainInfo::sanitized);
            PlayerTrack {
                id: self.id,
                title: self.title,
                artist: self.artist.unwrap_or_else(|| "Unknown Artist".to_string()),
                album_id: self.album_id,
                album: self.album,
                cover_art_url,
                cover_art_id: Some(cover_id),
                duration_secs: self.duration,
                is_discovery,
                is_seasonal,
                discovery_track_id: None,
                days_remaining: None,
                starred: self.starred.is_some(),
                rating: self.user_rating.unwrap_or(0).min(5),
                codec_badge,
                suffix,
                content_type,
                is_offline_cached: false,
                reason_label: None,
                replay_gain,
                origin: shared::endless::QueueItemOrigin::Manual,
                untold: Default::default(),
            }
        }
    }

    impl RawAlbum {
        pub(super) fn into_summary(self, _info: &NavidromeSessionInfo) -> SubsonicAlbumSummary {
            let name = self
                .name
                .or(self.title)
                .unwrap_or_else(|| "Untitled Album".to_string());
            let cover_id = self.cover_art.unwrap_or_else(|| self.id.clone());
            SubsonicAlbumSummary {
                id: self.id,
                name,
                artist: self.artist.unwrap_or_else(|| "Unknown Artist".to_string()),
                song_count: self.song_count,
                year: self.year,
                cover_art_url: Some(web_cover_art_url(&cover_id, 300)),
            }
        }
    }

    pub(super) fn non_placeholder_artist_image(url: Option<String>) -> Option<String> {
        url.filter(|u| {
            let trimmed = u.trim();
            !trimmed.is_empty() && !trimmed.contains("2a96cbd8b46e442fc41c2b86b821562f")
        })
    }

    impl RawArtist {
        pub(super) fn into_summary(self, _info: &NavidromeSessionInfo) -> SubsonicArtistSummary {
            let cover_art_url = self
                .cover_art
                .filter(|c| !c.trim().is_empty())
                .map(|cid| web_cover_art_url(&cid, 256))
                .or_else(|| non_placeholder_artist_image(self.artist_image_url));
            SubsonicArtistSummary {
                id: self.id,
                name: self.name,
                album_count: self.album_count,
                cover_art_url,
            }
        }
    }

    fn format_codec_badge(
        suffix: Option<&str>,
        bit_rate: Option<u32>,
        bit_depth: Option<u32>,
        sampling_rate: Option<u32>,
    ) -> Option<String> {
        let ext = suffix?.trim().to_ascii_uppercase();
        if ext.is_empty() {
            return None;
        }
        if shared::metadata::is_lossless_format(&ext) {
            if let (Some(depth), Some(rate)) = (bit_depth, sampling_rate) {
                if depth > 0 && rate > 0 {
                    let khz = (rate as f64) / 1000.0;
                    if (khz.fract()).abs() < 0.01 {
                        return Some(format!("{ext} {depth}/{}", khz as u32));
                    }
                    return Some(format!("{ext} {depth}/{khz:.1}"));
                }
            }
            return Some(ext);
        }
        if let Some(br) = bit_rate.filter(|&b| b > 0) {
            Some(format!("{ext} {br}"))
        } else {
            Some(ext)
        }
    }
}

#[cfg(feature = "web")]
use wire::*;

#[cfg(feature = "web")]
const SUBSONIC_FETCH_TIMEOUT_MS: u32 = 15_000;

/// What the listener reads about a failed request, and what it means for the song it was about.
#[cfg(any(feature = "web", test))]
struct SubsonicError {
    cause: PlaybackFailure,
    message: &'static str,
}

#[cfg(any(feature = "web", test))]
impl SubsonicError {
    const fn new(cause: PlaybackFailure, message: &'static str) -> Self {
        Self { cause, message }
    }

    /// The error a Subsonic answer carries with HTTP 200.
    fn from_code(code: i32) -> Self {
        let message = if code == 40 {
            "Music server sign-in expired. Please reconnect in Settings."
        } else {
            "Your music server could not complete that request."
        };
        Self::new(PlaybackFailure::from_subsonic_code(i64::from(code)), message)
    }

    /// The session's sign-in ran out, so the same request fails again until there is a new one.
    fn signed_out(&self) -> bool {
        self.cause == PlaybackFailure::NoServer
    }
}

#[cfg(feature = "web")]
impl From<SubsonicError> for String {
    fn from(err: SubsonicError) -> Self {
        err.message.to_string()
    }
}

#[cfg(feature = "web")]
async fn fetch_subsonic<T: serde::de::DeserializeOwned>(
    info: &NavidromeSessionInfo,
    endpoint: &str,
    params: &[(&str, &str)],
) -> Result<T, SubsonicError> {
    use futures::future::{select, Either};
    use futures::pin_mut;
    use wasm_bindgen::JsCast;
    use wasm_bindgen_futures::JsFuture;

    let url = ui::subsonic_rest_url(info, endpoint, params);
    let window = web_sys::window().ok_or(SubsonicError::new(PlaybackFailure::Load, "Browser window unavailable"))?;

    let controller = web_sys::AbortController::new().ok();
    let init = web_sys::RequestInit::new();
    if let Some(ref ctrl) = controller {
        let signal = ctrl.signal();
        init.set_signal(Some(&signal));
    }

    let fetch_fut = JsFuture::from(window.fetch_with_str_and_init(&url, &init));
    let timeout_fut = ui::sleep_ms(SUBSONIC_FETCH_TIMEOUT_MS);
    pin_mut!(fetch_fut);
    pin_mut!(timeout_fut);

    let resp_val = match select(fetch_fut, timeout_fut).await {
        Either::Left((res, _)) => res.map_err(|e| {
            dioxus::logger::tracing::warn!("Navidrome fetch failed on {endpoint}: {e:?}");
            SubsonicError::new(PlaybackFailure::Server, "Could not reach your music server.")
        })?,
        Either::Right((_, _)) => {
            if let Some(ref ctrl) = controller {
                ctrl.abort();
            }
            dioxus::logger::tracing::warn!("Navidrome request timed out on {endpoint}");
            return Err(SubsonicError::new(
                PlaybackFailure::Server,
                "Your music server took too long to respond.",
            ));
        }
    };

    let resp: web_sys::Response = resp_val.dyn_into().map_err(|_| {
        dioxus::logger::tracing::warn!("Unexpected Navidrome response type on {endpoint}");
        SubsonicError::new(PlaybackFailure::Load, "Could not read the response from your music server.")
    })?;
    if !resp.ok() {
        let status = resp.status();
        dioxus::logger::tracing::warn!("Navidrome HTTP {status} on {endpoint}");
        let cause = PlaybackFailure::from_http_status(status);
        let message = if cause == PlaybackFailure::NoServer {
            "Music server sign-in expired. Please reconnect in Settings."
        } else {
            "Your music server returned an error. Please try again."
        };
        return Err(SubsonicError::new(cause, message));
    }
    let text_promise = resp.text().map_err(|_| {
        dioxus::logger::tracing::warn!("Could not read Navidrome response body on {endpoint}");
        SubsonicError::new(PlaybackFailure::Load, "Could not read the response from your music server.")
    })?;
    let text_val = JsFuture::from(text_promise).await.map_err(|_| {
        dioxus::logger::tracing::warn!("Failed reading Navidrome response text on {endpoint}");
        SubsonicError::new(PlaybackFailure::Load, "Could not read the response from your music server.")
    })?;
    let text = text_val.as_string().ok_or_else(|| {
        dioxus::logger::tracing::warn!("Navidrome response was not text on {endpoint}");
        SubsonicError::new(PlaybackFailure::Load, "Could not read the response from your music server.")
    })?;
    let env: SubsonicEnvelope<T> = serde_json::from_str(&text).map_err(|e| {
        dioxus::logger::tracing::warn!("Invalid Navidrome JSON on {endpoint}: {e}");
        SubsonicError::new(PlaybackFailure::Load, "Received an unexpected response from your music server.")
    })?;
    if env.response.status != "ok" {
        if let Some(err) = env.response.error {
            let msg = err.message.unwrap_or_else(|| "Unknown error".to_string());
            dioxus::logger::tracing::warn!(
                "Navidrome Subsonic error {} on {endpoint}: {msg}",
                err.code
            );
            return Err(SubsonicError::from_code(err.code));
        }
        dioxus::logger::tracing::warn!(
            "Navidrome returned status '{}' on {endpoint}",
            env.response.status
        );
        return Err(SubsonicError::new(
            PlaybackFailure::Load,
            "Your music server could not complete that request.",
        ));
    }
    Ok(env.response.data)
}

/// Longest wait for the reason of a failed stream before the server counts as not answering.
#[cfg(feature = "web")]
const STREAM_CHECK_TIMEOUT_MS: u32 = 4_000;

/// Finds out why the stream of `song_id` failed by asking for the song's details. It never opens
/// the stream again.
#[cfg(feature = "web")]
pub async fn find_stream_failure(info: &NavidromeSessionInfo, song_id: &str) -> PlaybackFailure {
    use futures::future::{select, Either};
    use futures::pin_mut;

    let params = [("id", song_id)];
    let details = fetch_subsonic::<SongDetailData>(info, "getSong", &params);
    let timeout = ui::sleep_ms(STREAM_CHECK_TIMEOUT_MS);
    pin_mut!(details);
    pin_mut!(timeout);
    let failure = match select(details, timeout).await {
        Either::Left((Ok(_), _)) => PlaybackFailure::Load,
        Either::Left((Err(err), _)) => err.cause,
        Either::Right(_) => PlaybackFailure::Server,
    };
    // A server on this device answers without a network.
    let online = web_sys::window().is_none_or(|window| window.navigator().on_line());
    if failure == PlaybackFailure::Server && !online {
        return PlaybackFailure::Offline;
    }
    failure
}

#[cfg(feature = "web")]
pub async fn fetch_song(
    info: &NavidromeSessionInfo,
    song_id: &str,
) -> Result<Option<PlayerTrack>, String> {
    let data: SongDetailData = fetch_subsonic(info, "getSong", &[("id", song_id)]).await?;
    Ok(data.song.map(|s| s.into_player_track(info)))
}

#[cfg(feature = "web")]
pub async fn fetch_playlist_live_count(
    info: &NavidromeSessionInfo,
    playlist_id: &str,
) -> Option<u32> {
    let data: PlaylistDetailData =
        fetch_subsonic(info, "getPlaylist", &[("id", playlist_id)])
            .await
            .ok()?;
    data.playlist.map(|p| p.entry.len() as u32)
}

#[cfg(feature = "web")]
pub async fn fetch_playlists(
    info: &NavidromeSessionInfo,
) -> Result<Vec<SubsonicPlaylistSummary>, String> {
    let data: PlaylistsData = fetch_subsonic(info, "getPlaylists", &[]).await?;
    let mut playlists: Vec<SubsonicPlaylistSummary> = data
        .playlists
        .map(|p| p.playlist)
        .unwrap_or_default()
        .into_iter()
        .map(|pl| {
            let comment = pl.comment.unwrap_or_default();
            let owner = pl.owner.unwrap_or_default();
            let is_smart = shared::playlist_mix::is_smart_comment(&comment);
            let mut summary = SubsonicPlaylistSummary {
                id: pl.id,
                name: pl.name,
                song_count: pl.song_count,
                duration: pl.duration,
                cover_art: pl.cover_art,
                comment,
                of_another: is_of_another(Some(&owner), Some(&info.username)),
                owner,
                public: pl.public,
                is_smart,
                category: Default::default(),
            };
            summary.category = summary.classify(&[]);
            summary
        })
        .collect();

    // Navidrome's `getPlaylists` `songCount` can include stale `missing = true` rows on smart /
    // Soulbeet playlists. Resolve exact live non-missing counts via concurrent `getPlaylist` calls.
    let resolve_all = playlists.len() <= 25;
    let indices_to_resolve: Vec<usize> = playlists
        .iter()
        .enumerate()
        .filter_map(|(idx, pl)| {
            (resolve_all || pl.is_smart || pl.category.is_soulbeet_mix()).then_some(idx)
        })
        .collect();

    if !indices_to_resolve.is_empty() {
        use futures::stream::{self, StreamExt};
        let resolved: Vec<(usize, Option<u32>)> = stream::iter(indices_to_resolve.into_iter().map(
            |idx| {
                let pid = playlists[idx].id.clone();
                async move { (idx, fetch_playlist_live_count(info, &pid).await) }
            },
        ))
        .buffer_unordered(6)
        .collect()
        .await;
        for (idx, live_count) in resolved {
            if let Some(count) = live_count {
                playlists[idx].song_count = count;
            }
        }
    }

    Ok(playlists)
}

#[cfg(not(feature = "web"))]
pub async fn fetch_playlists(
    _info: &NavidromeSessionInfo,
) -> Result<Vec<SubsonicPlaylistSummary>, String> {
    Ok(Vec::new())
}

#[cfg(feature = "web")]
pub async fn fetch_playlist_tracks(
    info: &NavidromeSessionInfo,
    playlist_id: &str,
) -> Result<Vec<PlayerTrack>, String> {
    let data: PlaylistDetailData =
        fetch_subsonic(info, "getPlaylist", &[("id", playlist_id)]).await?;
    Ok(data
        .playlist
        .map(|p| p.entry)
        .unwrap_or_default()
        .into_iter()
        .map(|s| s.into_player_track(info))
        .collect())
}

#[cfg(not(feature = "web"))]
pub async fn fetch_playlist_tracks(
    _info: &NavidromeSessionInfo,
    _playlist_id: &str,
) -> Result<Vec<PlayerTrack>, String> {
    Ok(Vec::new())
}

/// Supported Navidrome OpenSubsonic `getAlbumList2` sort orders for the Library Albums view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AlbumListSort {
    #[default]
    AlphabeticalByName,
    AlphabeticalByArtist,
    Newest,
    Recent,
    Frequent,
}

impl AlbumListSort {
    pub const ALL: [Self; 5] = [
        Self::AlphabeticalByName,
        Self::AlphabeticalByArtist,
        Self::Newest,
        Self::Recent,
        Self::Frequent,
    ];

    pub fn as_subsonic_type(self) -> &'static str {
        match self {
            Self::AlphabeticalByName => "alphabeticalByName",
            Self::AlphabeticalByArtist => "alphabeticalByArtist",
            Self::Newest => "newest",
            Self::Recent => "recent",
            Self::Frequent => "frequent",
        }
    }

    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        match self {
            Self::AlphabeticalByName => "A-Z",
            Self::AlphabeticalByArtist => "Artist",
            Self::Newest => "Newest",
            Self::Recent => "Recently Played",
            Self::Frequent => "Most Played",
        }
    }
}

/// Page size for paginated `getAlbumList2` requests (well within Navidrome's 500-item server cap).
pub const ALBUM_LIST_PAGE_SIZE: u32 = 200;

#[cfg(feature = "web")]
pub async fn fetch_album_list(
    info: &NavidromeSessionInfo,
    sort: AlbumListSort,
    size: u32,
    offset: u32,
) -> Result<Vec<SubsonicAlbumSummary>, String> {
    let size_s = size.clamp(1, 500).to_string();
    let offset_s = offset.to_string();
    let data: AlbumList2Data = fetch_subsonic(
        info,
        "getAlbumList2",
        &[
            ("type", sort.as_subsonic_type()),
            ("size", &size_s),
            ("offset", &offset_s),
        ],
    )
    .await?;
    // Navidrome returns an albumList2 object even for an empty page. An
    // incomplete response must not be taken as evidence of an empty library.
    Ok(data
        .album_list2
        .ok_or_else(|| "Missing album list in the music server response.".to_string())?
        .album
        .into_iter()
        .map(|a| a.into_summary(info))
        .collect())
}

#[cfg(not(feature = "web"))]
pub async fn fetch_album_list(
    _info: &NavidromeSessionInfo,
    _sort: AlbumListSort,
    _size: u32,
    _offset: u32,
) -> Result<Vec<SubsonicAlbumSummary>, String> {
    Ok(Vec::new())
}

pub async fn fetch_recent_albums(
    info: &NavidromeSessionInfo,
    size: u32,
) -> Result<Vec<SubsonicAlbumSummary>, String> {
    fetch_album_list(info, AlbumListSort::Recent, size, 0).await
}

#[cfg(feature = "web")]
pub async fn fetch_album_tracks(
    info: &NavidromeSessionInfo,
    album_id: &str,
) -> Result<Vec<PlayerTrack>, String> {
    let data: AlbumDetailData = fetch_subsonic(info, "getAlbum", &[("id", album_id)]).await?;
    Ok(data
        .album
        .map(|a| a.song)
        .unwrap_or_default()
        .into_iter()
        .map(|s| s.into_player_track(info))
        .collect())
}

#[cfg(not(feature = "web"))]
pub async fn fetch_album_tracks(
    _info: &NavidromeSessionInfo,
    _album_id: &str,
) -> Result<Vec<PlayerTrack>, String> {
    Ok(Vec::new())
}

#[cfg(feature = "web")]
pub async fn fetch_starred_tracks(
    info: &NavidromeSessionInfo,
) -> Result<Vec<PlayerTrack>, String> {
    let data: Starred2Data = fetch_subsonic(info, "getStarred2", &[]).await?;
    Ok(data
        .starred2
        .map(|s| s.song)
        .unwrap_or_default()
        .into_iter()
        .map(|s| {
            let mut t = s.into_player_track(info);
            t.starred = true;
            t
        })
        .collect())
}

#[cfg(not(feature = "web"))]
pub async fn fetch_starred_tracks(
    _info: &NavidromeSessionInfo,
) -> Result<Vec<PlayerTrack>, String> {
    Ok(Vec::new())
}

/// Every album of the library with `text` in its name or its artist.
#[cfg(feature = "web")]
pub async fn find_albums(
    info: &NavidromeSessionInfo,
    text: &str,
) -> Result<Vec<SubsonicAlbumSummary>, String> {
    let asked = [
        ("query", text),
        ("songCount", "0"),
        ("albumCount", "100"),
        ("artistCount", "0"),
    ];
    let data: Search3Data = fetch_subsonic(info, "search3", &asked).await?;
    let found = data.search_result3.into_iter().flat_map(|found| found.album);
    Ok(found.map(|album| album.into_summary(info)).collect())
}

#[cfg(not(feature = "web"))]
pub async fn find_albums(
    _info: &NavidromeSessionInfo,
    _text: &str,
) -> Result<Vec<SubsonicAlbumSummary>, String> {
    Ok(Vec::new())
}

#[cfg(feature = "web")]
pub async fn search_navidrome(
    info: &NavidromeSessionInfo,
    query: &str,
) -> Result<NavidromeSearchHits, String> {
    let data: Search3Data = fetch_subsonic(
        info,
        "search3",
        &[
            ("query", query),
            ("songCount", "24"),
            ("albumCount", "8"),
            ("artistCount", "8"),
        ],
    )
    .await?;
    let Some(res) = data.search_result3 else {
        return Ok(NavidromeSearchHits::default());
    };
    Ok(NavidromeSearchHits {
        songs: res
            .song
            .into_iter()
            .map(|s| s.into_player_track(info))
            .collect(),
        albums: res
            .album
            .into_iter()
            .map(|a| a.into_summary(info))
            .collect(),
        artists: res
            .artist
            .into_iter()
            .map(|a| a.into_summary(info))
            .collect(),
    })
}

#[cfg(not(feature = "web"))]
pub async fn search_navidrome(
    _info: &NavidromeSessionInfo,
    _query: &str,
) -> Result<NavidromeSearchHits, String> {
    Ok(NavidromeSearchHits::default())
}

#[cfg(feature = "web")]
pub async fn fetch_playlist_detail(
    info: &NavidromeSessionInfo,
    playlist_id: &str,
) -> Result<Option<(SubsonicPlaylistSummary, Vec<PlayerTrack>)>, String> {
    let data: PlaylistDetailData =
        fetch_subsonic(info, "getPlaylist", &[("id", playlist_id)]).await?;
    let Some(pl) = data.playlist else {
        return Ok(None);
    };
    let comment = pl.comment.unwrap_or_default();
    let owner = pl.owner.unwrap_or_default();
    let is_smart = shared::playlist_mix::is_smart_comment(&comment);
    let tracks: Vec<PlayerTrack> = pl
        .entry
        .into_iter()
        .map(|s| s.into_player_track(info))
        .collect();
    let mut summary = SubsonicPlaylistSummary {
        id: if pl.id.is_empty() {
            playlist_id.to_string()
        } else {
            pl.id
        },
        name: pl.name,
        song_count: tracks.len() as u32,
        duration: pl.duration,
        cover_art: pl.cover_art,
        comment,
        of_another: is_of_another(Some(&owner), Some(&info.username)),
        owner,
        public: pl.public,
        is_smart,
        category: Default::default(),
    };
    summary.category = summary.classify(&[]);
    Ok(Some((summary, tracks)))
}

#[cfg(not(feature = "web"))]
pub async fn fetch_playlist_detail(
    _info: &NavidromeSessionInfo,
    _playlist_id: &str,
) -> Result<Option<(SubsonicPlaylistSummary, Vec<PlayerTrack>)>, String> {
    Ok(None)
}

/// An album, its songs, and the numbers of their files, see [`ui::numbers_of_files`].
pub type AlbumDetail = (SubsonicAlbumSummary, Vec<PlayerTrack>, HashMap<String, u32>);

#[cfg(feature = "web")]
pub async fn fetch_album_detail(
    info: &NavidromeSessionInfo,
    album_id: &str,
) -> Result<Option<AlbumDetail>, String> {
    let data: AlbumDetailData = fetch_subsonic(info, "getAlbum", &[("id", album_id)]).await?;
    let Some(alb) = data.album else {
        return Ok(None);
    };
    let files: Vec<_> = (alb.song.iter())
        .map(|s| {
            (
                s.id.clone(),
                ui::FileNumber {
                    disc: s.disc_number,
                    number: s.track,
                },
            )
        })
        .collect();
    let tracks: Vec<PlayerTrack> = alb
        .song
        .into_iter()
        .map(|s| s.into_player_track(info))
        .collect();
    let name = alb
        .name
        .or(alb.title)
        .unwrap_or_else(|| "Untitled Album".to_string());
    let cover_id = alb.cover_art.unwrap_or_else(|| album_id.to_string());
    let summary = SubsonicAlbumSummary {
        id: if alb.id.is_empty() {
            album_id.to_string()
        } else {
            alb.id
        },
        name,
        artist: alb.artist.unwrap_or_else(|| "Unknown Artist".to_string()),
        song_count: if alb.song_count > 0 {
            alb.song_count
        } else {
            tracks.len() as u32
        },
        year: alb.year,
        cover_art_url: Some(web_cover_art_url(&cover_id, 400)),
    };
    Ok(Some((summary, tracks, ui::numbers_of_files(&files))))
}

#[cfg(not(feature = "web"))]
pub async fn fetch_album_detail(
    _info: &NavidromeSessionInfo,
    _album_id: &str,
) -> Result<Option<AlbumDetail>, String> {
    Ok(None)
}

#[cfg(feature = "web")]
pub async fn fetch_artist_detail(
    info: &NavidromeSessionInfo,
    artist_id: &str,
) -> Result<Option<(SubsonicArtistSummary, Vec<SubsonicAlbumSummary>)>, String> {
    let data: ArtistDetailData = fetch_subsonic(info, "getArtist", &[("id", artist_id)]).await?;
    let Some(art) = data.artist else {
        return Ok(None);
    };
    let albums: Vec<SubsonicAlbumSummary> = art
        .album
        .into_iter()
        .map(|a| a.into_summary(info))
        .collect();
    let cover_art_url = art
        .cover_art
        .filter(|c| !c.trim().is_empty())
        .map(|cid| web_cover_art_url(&cid, 300))
        .or_else(|| non_placeholder_artist_image(art.artist_image_url))
        .or_else(|| albums.first().and_then(|a| a.cover_art_url.clone()));
    let summary = SubsonicArtistSummary {
        id: if art.id.is_empty() {
            artist_id.to_string()
        } else {
            art.id
        },
        name: art.name,
        album_count: if art.album_count > 0 {
            art.album_count
        } else {
            albums.len() as u32
        },
        cover_art_url,
    };
    Ok(Some((summary, albums)))
}

#[cfg(not(feature = "web"))]
pub async fn fetch_artist_detail(
    _info: &NavidromeSessionInfo,
    _artist_id: &str,
) -> Result<Option<(SubsonicArtistSummary, Vec<SubsonicAlbumSummary>)>, String> {
    Ok(None)
}

#[cfg(feature = "web")]
pub async fn fetch_artists(
    info: &NavidromeSessionInfo,
) -> Result<Vec<SubsonicArtistSummary>, String> {
    let data: ArtistsData = fetch_subsonic(info, "getArtists", &[]).await?;
    let mut out = Vec::new();
    if let Some(container) = data.artists {
        for bucket in container.index {
            for artist in bucket.artist {
                out.push(artist.into_summary(info));
            }
        }
    }
    Ok(out)
}

#[cfg(not(feature = "web"))]
pub async fn fetch_artists(
    _info: &NavidromeSessionInfo,
) -> Result<Vec<SubsonicArtistSummary>, String> {
    Ok(Vec::new())
}

#[cfg(feature = "web")]
pub async fn send_scrobble(info: &NavidromeSessionInfo, song_id: &str, submission: bool) -> bool {
    let sub = if submission { "true" } else { "false" };
    match fetch_subsonic::<serde_json::Value>(
        info,
        "scrobble",
        &[("id", song_id), ("submission", sub)],
    )
    .await
    {
        Ok(_) => true,
        Err(err) => {
            dioxus::logger::tracing::warn!(
                "Navidrome scrobble failed for {song_id} (submission={sub}): {}",
                err.message
            );
            !err.signed_out()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_owner_can_change_a_playlist() {
        let mix: ContextualMixSummary = serde_json::from_value(serde_json::json!({
            "slug": "drive", "kind": "moment", "i18n_key": "", "owned_pct": 100, "exclude_from_core_taste": false,
            "navidrome_playlist_id": "nav-drive", "track_count": 1, "target_tracks": 1
        }))
        .unwrap();
        let mark = "soulbeet:contextual:drive";
        for (id, comment, of_another, is_mix, editable) in [
            ("nav-drive", mark, false, true, false),
            ("copy", mark, false, false, true),
            ("theirs", mark, true, true, false),
            ("theirs", "For the party", true, false, false),
            ("own", "For the party", false, false, true),
        ] {
            let mut playlist =
                SubsonicPlaylistSummary { id: id.into(), comment: comment.into(), of_another, ..Default::default() };
            playlist.category = playlist.classify(std::slice::from_ref(&mix));
            let seen = (playlist.category.is_soulbeet_mix(), playlist.is_editable());
            assert_eq!(seen, (is_mix, editable), "{id}: {comment}");
        }
    }

    #[test]
    fn album_list_sort_defaults_to_full_catalog_and_maps_exact_subsonic_types() {
        assert_eq!(AlbumListSort::default(), AlbumListSort::AlphabeticalByName);
        assert_eq!(
            AlbumListSort::AlphabeticalByName.as_subsonic_type(),
            "alphabeticalByName"
        );
        assert_eq!(
            AlbumListSort::AlphabeticalByArtist.as_subsonic_type(),
            "alphabeticalByArtist"
        );
        assert_eq!(AlbumListSort::Newest.as_subsonic_type(), "newest");
        assert_eq!(AlbumListSort::Recent.as_subsonic_type(), "recent");
        assert_eq!(AlbumListSort::Frequent.as_subsonic_type(), "frequent");
    }

    #[test]
    fn an_expired_sign_in_is_told_apart_from_other_errors() {
        assert!(SubsonicError::from_code(40).signed_out());
        assert!(SubsonicError::from_code(40).message.contains("sign-in expired"));
        assert!(!SubsonicError::from_code(70).signed_out());
        assert!(!SubsonicError::new(PlaybackFailure::Server, "Your music server took too long to respond.").signed_out());
    }

    #[test]
    fn is_discovery_path_matches_staged_discovery_segments_case_insensitively() {
        assert!(is_discovery_path("Discovery/Balanced/Justice - DANCE.flac"));
        assert!(is_discovery_path("/Discovery/Balanced/Justice - DANCE.flac"));
        assert!(is_discovery_path("discovery/adventurous/track.mp3"));
        assert!(is_discovery_path("alice/Discovery/Balanced/01.flac"));
        assert!(is_discovery_path("/music/alice/DISCOVERY/Seasonal/summer/01.flac"));
        assert!(is_discovery_path("alice\\Discovery\\Balanced\\01.flac"));

        assert!(!is_discovery_path(""));
        assert!(!is_discovery_path("Discovery"));
        assert!(!is_discovery_path("Discovery/"));
        assert!(!is_discovery_path("Daft Punk/Discovery/01 One More Time.flac"));
        assert!(!is_discovery_path("Daft Punk/Discovery/Disc 1/01 One More Time.flac"));
        assert!(!is_discovery_path("Artist/Album/Discovery.flac"));
        assert!(!is_discovery_path("Artist/Album/Discovery"));
        assert!(!is_discovery_path("Artist/My Discovery Album/01.flac"));
        assert!(!is_discovery_path("MyDiscovery/Balanced/01.flac"));
        assert!(!is_discovery_path("Daft Punk/Homework/01 Daftendirekt.flac"));
    }
}
