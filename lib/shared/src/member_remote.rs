//! Member controls never carry the owner's library identifiers or a transferable queue.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberAccess {
    pub revision: String,
    pub grants: Vec<MemberGrant>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberGrant {
    pub grant_id: String,
    pub device_id: String,
    pub device_name: String,
    pub username: String,
}

/// A transient view for an authorized listener. Only the owner sees the device ID.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MemberPlayer {
    pub grant_id: String,
    pub session: String,
    pub owner: String,
    pub device_name: String,
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub volume: Option<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum MemberAction {
    Play,
    Pause,
    Next,
    Previous,
    Seek { position_ms: u64 },
    Volume { volume: f32 },
}

impl MemberAction {
    /// Check at dispatch and again against the actual player when the action arrives.
    pub fn allowed(&self, playing: bool, duration_ms: u64, can_volume: bool) -> bool {
        match self {
            Self::Play => !playing,
            Self::Pause | Self::Next | Self::Previous => playing,
            Self::Seek { position_ms } => duration_ms > 0 && *position_ms <= duration_ms,
            Self::Volume { volume } => playing && can_volume && (0.0..=1.0).contains(volume),
        }
    }
}

/// Delivered only to the owner's current player. The server fills in the expected song.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MemberCommand {
    pub song_id: String,
    pub queue_index: u64,
    pub playing: bool,
    pub action: MemberAction,
}

impl MemberCommand {
    pub fn matches(
        &self,
        song_id: Option<&str>,
        queue_index: usize,
        playing: bool,
        duration_ms: u64,
        can_volume: bool,
    ) -> bool {
        !self.song_id.trim().is_empty()
            && song_id == Some(self.song_id.as_str())
            && self.queue_index == queue_index as u64
            && self.playing == playing
            && self.action.allowed(playing, duration_ms, can_volume)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::ConnectClientMessage;

    #[test]
    fn old_players_do_not_offer_member_controls() {
        let json = serde_json::json!({"type": "update_state", "snapshot": crate::client::PlaybackSnapshot::default()});
        let update: ConnectClientMessage = serde_json::from_value(json.clone()).unwrap();
        assert!(matches!(
            update,
            ConnectClientMessage::UpdateState {
                member_volume: None,
                ..
            }
        ));
        assert_eq!(serde_json::to_value(update).unwrap(), json);
    }

    #[test]
    fn control_does_not_accept_account_commands() {
        for kind in [
            "claim_active",
            "transfer_to",
            "transfer_playback",
            "load_queue",
            "enqueue_next",
            "rename_device",
            "set_shuffle",
            "toggle_play",
            "set_endless",
            "set_mute",
        ] {
            assert!(
                serde_json::from_value::<MemberAction>(serde_json::json!({"type":kind})).is_err()
            );
        }
        let seek = MemberAction::Seek { position_ms: 23 };
        let json = serde_json::json!({"type":"seek","position_ms":23});
        assert_eq!(serde_json::to_value(seek).unwrap(), json);
        assert_eq!(serde_json::from_value::<MemberAction>(json).unwrap(), seek);
    }

    #[test]
    fn stale_commands_cannot_skip_a_different_occurrence_or_restart_paused_music() {
        let cmd = MemberCommand {
            song_id: "one".into(),
            queue_index: 3,
            playing: true,
            action: MemberAction::Next,
        };
        assert!(cmd.matches(Some("one"), 3, true, 10, true));
        assert!(!cmd.matches(Some("one"), 4, true, 10, true));
        assert!(!cmd.matches(Some("two"), 3, true, 10, true));
        assert!(!cmd.matches(None, 3, true, 10, true));
        assert!(!cmd.matches(Some("one"), 3, false, 10, true));
        for action in [
            MemberAction::Previous,
            MemberAction::Next,
            MemberAction::Pause,
        ] {
            assert!(!action.allowed(false, 10, true));
        }
        assert!(!MemberAction::Play.allowed(true, 10, true));
        assert!(MemberAction::Play.allowed(false, 10, true));
    }

    #[test]
    fn validate_seek_and_volume_before_converting_to_device_units() {
        for volume in [f32::NAN, f32::INFINITY, -0.001, 1.001] {
            assert!(!(MemberAction::Volume { volume }).allowed(true, 10, true));
        }
        let action = MemberAction::Volume { volume: 0.6 };
        assert!(action.allowed(true, 10, true));
        assert!(!action.allowed(false, 10, true));
        assert!(!action.allowed(true, 10, false));
        let seek = MemberAction::Seek { position_ms: 5 };
        assert!(seek.allowed(false, 5, true));
        assert!(!seek.allowed(false, 4, true));
        assert!(!(MemberAction::Seek { position_ms: 0 }).allowed(true, 0, true));
    }
}
