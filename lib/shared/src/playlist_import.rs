use serde::{Deserialize, Serialize};

use crate::failure::Failure;

/// Supported external platforms for URL-based playlist import and share capture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaylistPlatform {
    Spotify,
    YouTubeMusic,
    Deezer,
    ListenBrainz,
    MusicBrainz,
}

impl PlaylistPlatform {
    pub fn display_name(self) -> &'static str {
        match self {
            PlaylistPlatform::Spotify => "Spotify",
            PlaylistPlatform::YouTubeMusic => "YouTube Music",
            PlaylistPlatform::Deezer => "Deezer",
            PlaylistPlatform::ListenBrainz => "ListenBrainz",
            PlaylistPlatform::MusicBrainz => "MusicBrainz",
        }
    }
}

/// A single track resolved from an external playlist URL.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalTrack {
    pub artist: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_s: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recording_mbid: Option<String>,
}

/// A resolved external playlist with metadata and ordered tracks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalPlaylist {
    pub platform: PlaylistPlatform,
    pub source_url: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub tracks: Vec<ExternalTrack>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub truncated_note: Option<String>,
}

/// How a previewed playlist track matched the user's Navidrome library.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportMatchStatus {
    InLibrary,
    Fuzzy,
    Missing,
}

/// One track in a playlist import preview, annotated with library match info.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportPreviewTrack {
    pub index: usize,
    pub artist: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_s: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recording_mbid: Option<String>,
    pub match_status: ImportMatchStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matched_song_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matched_label: Option<String>,
    /// The library did not answer for this track, so `Missing` is only a guess.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub lookup_failed: bool,
}

/// Preview response returned before committing a playlist import.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaylistImportPreview {
    pub platform: PlaylistPlatform,
    pub source_url: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub truncated_note: Option<String>,
    pub library_checked: bool,
    pub tracks: Vec<ImportPreviewTrack>,
}

/// Whether a playlist import creates a new playlist or appends to an existing one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PlaylistImportTarget {
    Create {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        comment: Option<String>,
        #[serde(default)]
        allow_duplicate_name: bool,
    },
    Existing {
        playlist_id: String,
    },
}

/// A selected track submitted to commit a playlist import.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitPlaylistImportTrack {
    pub artist: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_s: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recording_mbid: Option<String>,
}

/// Request payload to commit a previewed playlist import.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitPlaylistImportRequest {
    pub target: PlaylistImportTarget,
    pub tracks: Vec<CommitPlaylistImportTrack>,
    /// Sent again with the same content, it gets the first answer instead of a second import.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
}

/// What became of one submitted track.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportOutcomeStatus {
    InLibrary,
    Queued,
    AlreadyRunning,
    Refused,
    #[serde(other)]
    Unknown,
}

/// Why a track was refused, for the client to say in its own words.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportRefusal {
    /// The listener has as many unfinished downloads as allowed.
    DownloadLimit,
    /// The library did not say whether it has the track.
    LibraryCheck,
    #[serde(other)]
    Other,
}

/// The outcome of the track at `position` of the submitted `tracks`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportOutcome {
    pub position: usize,
    pub status: ImportOutcomeStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<ImportRefusal>,
    /// `RetryPlaylistImportRequest` can still put it at its place in the playlist.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub can_retry: bool,
}

/// One refused track of an earlier import, with the position it had there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RetryPlaylistImportTrack {
    pub position: usize,
    #[serde(flatten)]
    pub track: CommitPlaylistImportTrack,
}

/// Asks again for refused tracks of the import `batch_id`, each at its place in the playlist.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RetryPlaylistImportRequest {
    pub batch_id: String,
    pub tracks: Vec<RetryPlaylistImportTrack>,
}

/// Summary returned once a playlist import batch and playlist write are started.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitPlaylistImportResponse {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch_id: Option<String>,
    pub playlist_id: String,
    pub playlist_name: String,
    pub already_in_library: usize,
    pub queued_for_download: usize,
    pub already_running: usize,
    pub refused: usize,
    /// One per submitted track, in order. An older server sends none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outcomes: Vec<ImportOutcome>,
}

/// Candidate summary offered when an automated playlist import job needs manual source approval
/// (e.g., lossy fallback when preference is Ask, or match score below auto-select threshold).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportJobCandidate {
    pub candidate_index: usize,
    pub source: String,
    pub label: String,
    pub quality: String,
    pub is_lossy: bool,
}

/// Compact summary of a `BatchOrigin::Import` job shown on the Activity page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportJobSummary {
    pub job_id: String,
    pub batch_id: String,
    pub artist: String,
    pub title: String,
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Why it failed, typed. None too for a reason of a later server, which `error` still says.
    #[serde(
        default,
        deserialize_with = "crate::failure::one_that_is_known",
        skip_serializing_if = "Option::is_none"
    )]
    pub failure: Option<Failure>,
    /// When its import runs again by itself, in Unix seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tries_again_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub candidates: Vec<ImportJobCandidate>,
}

/// The states of a playlist import that "Clear history" takes off the list. A failed one stays,
/// for its song is still missing, until it is retried or taken off by itself.
pub const HISTORY_STATES: [&str; 3] = ["done", "cancelled", "dismissed"];

/// Kind of multi-track collection resolved from a shared music URL.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShareCollectionKind {
    Playlist,
    Album,
}

/// Request payload for `POST /api/share/resolve`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareResolveRequest {
    pub raw_text: String,
}

/// Resolved target from `POST /api/share/resolve`, ready for either instant track
/// playback/acquisition or playlist/album import.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ResolvedShareUrl {
    Track {
        platform: PlaylistPlatform,
        source_url: String,
        artist: String,
        title: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        album: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        duration_s: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cover_url: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        recording_mbid: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        already_owned_song_id: Option<String>,
    },
    Collection {
        collection_kind: ShareCollectionKind,
        preview: PlaylistImportPreview,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_older_server_sends_counts_only() {
        let answer: CommitPlaylistImportResponse = serde_json::from_str(
            r#"{"playlist_id":"p","playlist_name":"Mix","already_in_library":2,"queued_for_download":4,"already_running":1,"refused":1}"#,
        )
        .unwrap();
        assert!(answer.outcomes.is_empty());
        let track: ImportPreviewTrack = serde_json::from_str(
            r#"{"index":0,"artist":"A","title":"T","match_status":"missing"}"#,
        )
        .unwrap();
        assert!(!track.lookup_failed);
    }

    #[test]
    fn an_older_server_gets_what_it_knows() {
        let track = CommitPlaylistImportTrack {
            artist: "A".into(),
            title: "T".into(),
            album: None,
            duration_s: None,
            recording_mbid: None,
        };
        let request = CommitPlaylistImportRequest {
            target: PlaylistImportTarget::Existing {
                playlist_id: "p".into(),
            },
            tracks: vec![track],
            request_id: None,
        };
        assert_eq!(
            serde_json::to_string(&request).unwrap(),
            r#"{"target":{"kind":"existing","playlist_id":"p"},"tracks":[{"artist":"A","title":"T"}]}"#
        );
    }

    #[test]
    fn an_outcome_from_a_newer_server_stays_readable() {
        let outcome: ImportOutcome =
            serde_json::from_str(r#"{"position":3,"status":"held","reason":"quota_of_the_day"}"#)
                .unwrap();
        assert_eq!(outcome.status, ImportOutcomeStatus::Unknown);
        assert_eq!(outcome.reason, Some(ImportRefusal::Other));
        assert!(!outcome.can_retry);
    }
}
