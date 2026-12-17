use serde::{Deserialize, Serialize};

use crate::replaygain::ReplayGainInfo;

/// How tightly Endless adheres to the current listening session's vibe vs. branching out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EndlessFeel {
    Tight,
    #[default]
    Balanced,
    Adventurous,
}

impl EndlessFeel {
    pub const ALL: [Self; 3] = [Self::Tight, Self::Balanced, Self::Adventurous];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Tight => "tight",
            Self::Balanced => "balanced",
            Self::Adventurous => "adventurous",
        }
    }

    pub fn from_str_lossy(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "tight" => Self::Tight,
            "adventurous" => Self::Adventurous,
            _ => Self::Balanced,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Tight => "Tight",
            Self::Balanced => "Balanced",
            Self::Adventurous => "Adventurous",
        }
    }
}

/// Provenance of a track in the playback queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QueueItemOrigin {
    #[default]
    Manual,
    Endless,
}

/// Request payload for generating the next batch of Endless continuation tracks.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EndlessRequest {
    #[serde(default)]
    pub recent_played_ids: Vec<String>,
    #[serde(default)]
    pub recent_skipped_ids: Vec<String>,
    #[serde(default)]
    pub exclude_song_ids: Vec<String>,
    #[serde(default)]
    pub feel: Option<EndlessFeel>,
    #[serde(default)]
    pub count: Option<usize>,
    #[serde(default)]
    pub include_discovery: Option<bool>,
}

/// A single track recommended by the Endless continuation engine.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EndlessTrack {
    pub song_id: String,
    pub title: String,
    pub artist: String,
    #[serde(default)]
    pub album: Option<String>,
    #[serde(default)]
    pub album_id: Option<String>,
    #[serde(default)]
    pub cover_art_id: Option<String>,
    #[serde(default)]
    pub duration: i64,
    #[serde(default)]
    pub rating: u8,
    #[serde(default)]
    pub starred: bool,
    #[serde(default)]
    pub is_discovery: bool,
    #[serde(default)]
    pub reason_label: String,
    #[serde(default)]
    pub replay_gain: Option<ReplayGainInfo>,
    #[serde(default)]
    pub score: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suffix: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
}

/// Response from the Endless continuation endpoint.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EndlessResponse {
    pub tracks: Vec<EndlessTrack>,
    pub feel: EndlessFeel,
    pub used_sonic: bool,
}

/// A weighted similarity edge to a neighboring song in sonic embedding space.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SonicNeighborEdge {
    pub neighbor_song_id: String,
    pub similarity: f32,
}

/// Per-track sonic metadata and precomputed top-K nearest neighbors.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SonicNeighborsEntry {
    pub song_id: String,
    #[serde(default)]
    pub bpm: Option<f32>,
    #[serde(default)]
    pub camelot_key: Option<String>,
    #[serde(default)]
    pub energy: Option<f32>,
    #[serde(default)]
    pub neighbors: Vec<SonicNeighborEdge>,
}

/// Exported nearest-neighbor graph for offline and client-side Endless continuations.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SonicNeighborsResponse {
    pub version: u64,
    pub available: bool,
    #[serde(default)]
    pub entries: Vec<SonicNeighborsEntry>,
}

/// Live operational state of the background sonic audio indexer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SonicIndexerState {
    #[default]
    Unavailable,
    /// Turned off at server startup, independent of the installed edition.
    Disabled,
    Idle,
    Indexing,
    Yielding,
    Paused,
}

/// Status snapshot of the background sonic audio indexer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SonicIndexStatus {
    pub available: bool,
    pub state: SonicIndexerState,
    pub analyzed_tracks: u64,
    pub total_tracks: u64,
    pub pending_tracks: u64,
    pub failed_tracks: u64,
    pub workers: u8,
    pub paused: bool,
    #[serde(default)]
    pub yield_reason: Option<String>,
    #[serde(default)]
    pub model_name: String,
    #[serde(default)]
    pub last_error: Option<String>,
}

/// Administrative control command for the background sonic indexer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum SonicControlAction {
    Pause,
    Resume,
    Rescan,
    SetWorkers { workers: u8 },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endless_feel_helpers_and_serde() {
        assert_eq!(EndlessFeel::default(), EndlessFeel::Balanced);
        assert_eq!(EndlessFeel::Tight.as_str(), "tight");
        assert_eq!(EndlessFeel::Balanced.as_str(), "balanced");
        assert_eq!(EndlessFeel::Adventurous.as_str(), "adventurous");
        assert_eq!(EndlessFeel::Tight.label(), "Tight");
        assert_eq!(EndlessFeel::Balanced.label(), "Balanced");
        assert_eq!(EndlessFeel::Adventurous.label(), "Adventurous");
        assert_eq!(EndlessFeel::from_str_lossy("  TIGHT "), EndlessFeel::Tight);
        assert_eq!(
            EndlessFeel::from_str_lossy("Adventurous"),
            EndlessFeel::Adventurous
        );
        assert_eq!(EndlessFeel::from_str_lossy("unknown"), EndlessFeel::Balanced);

        let json = serde_json::to_string(&EndlessFeel::Adventurous).unwrap();
        assert_eq!(json, "\"adventurous\"");
        assert_eq!(
            serde_json::from_str::<EndlessFeel>(&json).unwrap(),
            EndlessFeel::Adventurous
        );
    }

    #[test]
    fn queue_item_origin_defaults_to_manual() {
        assert_eq!(QueueItemOrigin::default(), QueueItemOrigin::Manual);
        assert_eq!(
            serde_json::to_string(&QueueItemOrigin::Endless).unwrap(),
            "\"endless\""
        );
        assert_eq!(
            serde_json::from_str::<QueueItemOrigin>("\"manual\"").unwrap(),
            QueueItemOrigin::Manual
        );
    }

    #[test]
    fn endless_request_and_response_roundtrip() {
        let req: EndlessRequest = serde_json::from_str("{}").unwrap();
        assert!(req.recent_played_ids.is_empty());
        assert_eq!(req.feel, None);

        let resp = EndlessResponse {
            tracks: vec![EndlessTrack {
                song_id: "s-1".into(),
                title: "Midnight City".into(),
                artist: "M83".into(),
                album: Some("Hurry Up, We're Dreaming".into()),
                album_id: Some("alb-1".into()),
                cover_art_id: Some("cov-1".into()),
                duration: 243,
                rating: 5,
                starred: true,
                is_discovery: false,
                reason_label: "Similar sonic vibe".into(),
                replay_gain: Some(ReplayGainInfo {
                    track_gain: Some(-7.5),
                    album_gain: None,
                    track_peak: Some(0.98),
                    album_peak: None,
                }),
                score: 0.91,
                suffix: Some("flac".into()),
                content_type: Some("audio/flac".into()),
            }],
            feel: EndlessFeel::Balanced,
            used_sonic: true,
        };
        let json = serde_json::to_string(&resp).unwrap();
        let decoded: EndlessResponse = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, resp);
    }

    #[test]
    fn sonic_control_action_uses_tagged_action_field() {
        assert_eq!(
            serde_json::to_string(&SonicControlAction::Pause).unwrap(),
            r#"{"action":"pause"}"#
        );
        assert_eq!(
            serde_json::to_string(&SonicControlAction::Resume).unwrap(),
            r#"{"action":"resume"}"#
        );
        assert_eq!(
            serde_json::to_string(&SonicControlAction::Rescan).unwrap(),
            r#"{"action":"rescan"}"#
        );
        let set_workers = SonicControlAction::SetWorkers { workers: 2 };
        let json = serde_json::to_string(&set_workers).unwrap();
        assert_eq!(json, r#"{"action":"set_workers","workers":2}"#);
        assert_eq!(
            serde_json::from_str::<SonicControlAction>(&json).unwrap(),
            set_workers
        );
    }

    #[test]
    fn sonic_status_and_neighbors_roundtrip() {
        let status = SonicIndexStatus {
            available: true,
            state: SonicIndexerState::Yielding,
            analyzed_tracks: 120,
            total_tracks: 500,
            pending_tracks: 378,
            failed_tracks: 2,
            workers: 1,
            paused: false,
            yield_reason: Some("active playback".into()),
            model_name: "discogs-effnet-bs64-1".into(),
            last_error: None,
        };
        let json = serde_json::to_string(&status).unwrap();
        let decoded: SonicIndexStatus = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, status);

        let graph = SonicNeighborsResponse {
            version: 42,
            available: true,
            entries: vec![SonicNeighborsEntry {
                song_id: "a".into(),
                bpm: Some(122.5),
                camelot_key: Some("8A".into()),
                energy: Some(0.74),
                neighbors: vec![SonicNeighborEdge {
                    neighbor_song_id: "b".into(),
                    similarity: 0.93,
                }],
            }],
        };
        let json = serde_json::to_string(&graph).unwrap();
        let decoded: SonicNeighborsResponse = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, graph);
    }
}
