//! Member controls have their own UI and never enter a native player's device list.
use shared::member_remote::{MemberAccess, MemberAction, MemberCommand, MemberGrant, MemberPlayer};

use super::{FfiError, FfiPlaybackSnapshot, SoulbeetCoreHandle};

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiMemberGrant {
    pub grant_id: String,
    pub device_id: String,
    pub device_name: String,
    pub username: String,
}

impl From<MemberGrant> for FfiMemberGrant {
    fn from(grant: MemberGrant) -> Self {
        Self {
            grant_id: grant.grant_id,
            device_id: grant.device_id,
            device_name: grant.device_name,
            username: grant.username,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiMemberAccess {
    pub revision: String,
    pub grants: Vec<FfiMemberGrant>,
}

impl From<MemberAccess> for FfiMemberAccess {
    fn from(access: MemberAccess) -> Self {
        Self {
            revision: access.revision,
            grants: access.grants.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FfiMemberPlayer {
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

impl From<MemberPlayer> for FfiMemberPlayer {
    fn from(player: MemberPlayer) -> Self {
        Self {
            grant_id: player.grant_id,
            session: player.session,
            owner: player.owner,
            device_name: player.device_name,
            title: player.title,
            artist: player.artist,
            playing: player.playing,
            position_ms: player.position_ms,
            duration_ms: player.duration_ms,
            volume: player.volume,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, uniffi::Enum)]
pub enum FfiMemberAction {
    Play,
    Pause,
    Next,
    Previous,
    Seek { position_ms: u64 },
    Volume { volume: f32 },
}

impl From<MemberAction> for FfiMemberAction {
    fn from(action: MemberAction) -> Self {
        match action {
            MemberAction::Play => Self::Play,
            MemberAction::Pause => Self::Pause,
            MemberAction::Next => Self::Next,
            MemberAction::Previous => Self::Previous,
            MemberAction::Seek { position_ms } => Self::Seek { position_ms },
            MemberAction::Volume { volume } => Self::Volume { volume },
        }
    }
}

impl From<FfiMemberAction> for MemberAction {
    fn from(action: FfiMemberAction) -> Self {
        match action {
            FfiMemberAction::Play => Self::Play,
            FfiMemberAction::Pause => Self::Pause,
            FfiMemberAction::Next => Self::Next,
            FfiMemberAction::Previous => Self::Previous,
            FfiMemberAction::Seek { position_ms } => Self::Seek { position_ms },
            FfiMemberAction::Volume { volume } => Self::Volume { volume },
        }
    }
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FfiMemberCommand {
    pub song_id: String,
    pub queue_index: u64,
    pub playing: bool,
    pub action: FfiMemberAction,
}

impl From<MemberCommand> for FfiMemberCommand {
    fn from(command: MemberCommand) -> Self {
        Self {
            song_id: command.song_id,
            queue_index: command.queue_index,
            playing: command.playing,
            action: command.action.into(),
        }
    }
}

/// Check the local song and its absolute queue position immediately before playback.
#[uniffi::export]
pub fn member_command_matches(
    command: FfiMemberCommand,
    song_id: Option<String>,
    queue_index: u64,
    playing: bool,
    duration_ms: u64,
    can_volume: bool,
) -> bool {
    let Ok(index) = usize::try_from(queue_index) else {
        return false;
    };
    MemberCommand {
        song_id: command.song_id,
        queue_index: command.queue_index,
        playing: command.playing,
        action: command.action.into(),
    }
    .matches(song_id.as_deref(), index, playing, duration_ms, can_volume)
}

#[uniffi::export]
impl SoulbeetCoreHandle {
    /// None keeps this snapshot private. False allows playback controls without volume.
    pub async fn connect_update_state_for_member(
        &self,
        snapshot: FfiPlaybackSnapshot,
        volume: Option<bool>,
    ) -> Result<(), FfiError> {
        let core = self.core.clone();
        let snapshot = snapshot.try_into()?;
        self.run_async(async move {
            core.connect_update_state_for_member(snapshot, volume)
                .await?;
            Ok(())
        })
        .await
    }

    pub async fn member_access(&self) -> Result<FfiMemberAccess, FfiError> {
        let core = self.core.clone();
        self.run_async(async move { Ok(core.member_access().await?.into()) })
            .await
    }

    pub async fn grant_member(
        &self,
        revision: String,
        device_id: String,
        username: String,
    ) -> Result<FfiMemberAccess, FfiError> {
        let core = self.core.clone();
        self.run_async(async move {
            Ok(core
                .grant_member(revision, device_id, username)
                .await?
                .into())
        })
        .await
    }

    pub async fn revoke_member(
        &self,
        revision: String,
        grant_id: String,
    ) -> Result<FfiMemberAccess, FfiError> {
        let core = self.core.clone();
        self.run_async(async move { Ok(core.revoke_member(revision, grant_id).await?.into()) })
            .await
    }

    pub async fn member_players(&self) -> Result<Vec<FfiMemberPlayer>, FfiError> {
        let core = self.core.clone();
        self.run_async(async move {
            Ok(core
                .member_players()
                .await?
                .into_iter()
                .map(Into::into)
                .collect())
        })
        .await
    }

    pub async fn control_member(
        &self,
        grant_id: String,
        session: String,
        action: FfiMemberAction,
    ) -> Result<(), FfiError> {
        let core = self.core.clone();
        self.run_async(async move {
            core.control_member(grant_id, session, action.into())
                .await?;
            Ok(())
        })
        .await
    }
}
