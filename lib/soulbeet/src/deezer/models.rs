use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A track from an artist radio, in radio order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeezerTrack {
    pub artist: String,
    pub title: String,
    pub album: Option<String>,
}

/// A track from a public Deezer playlist.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeezerPlaylistTrack {
    pub artist: String,
    pub title: String,
    pub album: Option<String>,
    pub duration_s: Option<u32>,
}

/// A public Deezer playlist with its ordered tracks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeezerPlaylist {
    pub id: u64,
    pub title: String,
    pub description: Option<String>,
    pub nb_tracks: u32,
    pub tracks: Vec<DeezerPlaylistTrack>,
}

/// A related artist entry from `/artist/{id}/related`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeezerRelatedArtist {
    pub id: u64,
    pub name: String,
    #[serde(default)]
    pub picture_medium: Option<String>,
    #[serde(default)]
    pub picture_big: Option<String>,
    #[serde(default)]
    pub nb_fan: Option<u64>,
    #[serde(default)]
    pub nb_album: Option<u32>,
}

/// Deezer answers errors with HTTP 200 and an `error` object.
#[derive(Debug, Deserialize)]
pub(super) struct Envelope<T> {
    pub data: Option<Vec<T>>,
    pub total: Option<u32>,
    pub next: Option<String>,
    pub error: Option<ApiError>,
}

#[derive(Debug, Deserialize)]
pub(super) struct ApiError {
    pub code: u32,
    pub message: String,
}

#[derive(Debug, Deserialize)]
pub(super) struct ArtistHit {
    pub id: u64,
    pub name: String,
}

#[derive(Debug, Deserialize)]
pub(super) struct RadioTrack {
    pub title: String,
    pub artist: RadioArtist,
    pub album: Option<PlaylistAlbum>,
}

#[derive(Debug, Deserialize)]
pub(super) struct RadioArtist {
    pub name: String,
}

#[derive(Debug, Deserialize)]
pub(super) struct AlbumPage {
    pub nb_tracks: Option<u32>,
    pub tracks: Option<Envelope<Value>>,
    pub error: Option<ApiError>,
    #[serde(flatten)]
    pub metadata: Value,
}

#[derive(Debug, Deserialize)]
pub(super) struct PlaylistResponse {
    pub id: Option<u64>,
    pub title: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub nb_tracks: u32,
    #[serde(default)]
    pub tracks: Option<PlaylistTracksPage>,
    #[serde(default)]
    pub error: Option<ApiError>,
}

#[derive(Debug, Deserialize)]
pub(super) struct PlaylistTracksPage {
    #[serde(default)]
    pub data: Vec<PlaylistTrackItem>,
    #[serde(default)]
    pub next: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(super) struct PlaylistTrackItem {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub duration: Option<u32>,
    #[serde(default)]
    pub artist: Option<RadioArtist>,
    #[serde(default)]
    pub album: Option<PlaylistAlbum>,
}

#[derive(Debug, Deserialize)]
pub(super) struct PlaylistAlbum {
    #[serde(default)]
    pub title: String,
}
