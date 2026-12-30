//! What can go wrong with the catalog, and how the administrator is told.

use shared::failure::{
    Failure, FailureCode, RetryAdvice, Service, Stage, UserAction, UserActionCode,
};
use soulbeet::local_catalog::manifest::{ManifestError, UnpackError};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Halt {
    /// The administrator stopped it.
    Cancel,
    /// The server is closing. What was downloaded is used after the restart.
    Closing,
}

#[derive(Debug)]
pub(super) enum Trouble {
    Halted(Halt),
    Unreachable(String),
    /// The server answered that it does not have it.
    NotServed(u16),
    /// What was sent is not what was published.
    Damaged(String),
    /// Every part is right, but the whole is not a usable catalog.
    Broken(String),
    Manifest(ManifestError),
    /// An older manifest than one that was seen before.
    Outdated,
    /// The publisher took it back.
    Withdrawn,
    NoRoom,
    Disk(std::io::Error),
    Database(String),
    Settings(String),
    Busy,
    StillRead,
    NothingToGoBackTo,
    /// An installed copy that this server cannot open any more.
    Unusable(String),
}

impl Trouble {
    pub(super) fn disk(e: std::io::Error) -> Self {
        use std::io::ErrorKind::{QuotaExceeded, StorageFull};
        match e.kind() {
            StorageFull | QuotaExceeded => Self::NoRoom,
            _ => Self::Disk(e),
        }
    }

    /// Whether the parts that were checked can be used by the next attempt.
    pub(super) fn keeps_parts(&self) -> bool {
        !matches!(
            self,
            Self::Halted(Halt::Cancel) | Self::Broken(_) | Self::Withdrawn
        )
    }

    /// Whether the next attempt can go better without anybody doing something.
    pub(super) fn may_pass(&self) -> bool {
        matches!(
            self,
            Self::Unreachable(_)
                | Self::NotServed(_)
                | Self::Damaged(_)
                | Self::Manifest(ManifestError::Signature)
                | Self::Outdated
                | Self::Disk(_)
                | Self::Database(_)
                | Self::StillRead
        )
    }

    pub(super) fn failure(&self) -> Failure {
        use RetryAdvice::{NeedsUser, NotRetryable, SameSourceLater};
        let told = |code, stage, retry, message: &str| Failure::new(code, stage, retry, message);
        match self {
            Self::Halted(Halt::Cancel) => told(
                FailureCode::TransferCancelled,
                Stage::Transfer,
                SameSourceLater,
                "The catalog download was stopped.",
            ),
            Self::Halted(Halt::Closing) => told(
                FailureCode::ServerRestarted,
                Stage::Transfer,
                SameSourceLater,
                "Soulbeet is restarting. Try again in a moment.",
            ),
            Self::Unreachable(cause) => told(
                FailureCode::TransferConnectionFailed,
                Stage::Transfer,
                SameSourceLater,
                "The music catalog could not be downloaded. Check this server's internet connection, then try again.",
            )
            .with_cause(Service::Soulful, None, cause),
            Self::NotServed(status) => told(
                FailureCode::TransferDisappeared,
                Stage::Transfer,
                SameSourceLater,
                "There is no music catalog to download right now. Try again later.",
            )
            .with_cause(Service::Soulful, Some((*status).into()), "not served"),
            Self::Outdated | Self::Withdrawn => told(
                FailureCode::TransferDisappeared,
                Stage::Transfer,
                SameSourceLater,
                "There is no music catalog to download right now. Try again later.",
            ),
            Self::Damaged(cause) | Self::Broken(cause) => told(
                FailureCode::TransferChecksumMismatch,
                Stage::Verify,
                SameSourceLater,
                "The downloaded music catalog was damaged, so it was not used.",
            )
            .with_cause(Service::Soulful, None, cause),
            Self::Manifest(ManifestError::NeedsNewerSoulbeet | ManifestError::UnknownKey) => told(
                FailureCode::BackendResponseUnreadable,
                Stage::Verify,
                NeedsUser,
                "This version of Soulbeet cannot use the newest music catalog. It may need an update.",
            )
            .with_user_action(UserAction::new(
                UserActionCode::UpdateSoulfulOrBackend,
                "Update Soulbeet",
                "the server Soulbeet runs on",
            )),
            Self::Manifest(ManifestError::TooOld) => told(
                FailureCode::MetadataNotFound,
                Stage::Verify,
                SameSourceLater,
                "There is no music catalog for this version of Soulbeet yet. Try again later.",
            ),
            Self::Manifest(e) => told(
                FailureCode::TransferChecksumMismatch,
                Stage::Verify,
                SameSourceLater,
                "The music catalog could not be verified, so it was not used.",
            )
            .with_cause(Service::Soulful, None, e.to_string()),
            Self::NoRoom => told(
                FailureCode::DownloadDiskFull,
                Stage::Transfer,
                NeedsUser,
                "There is not enough free space for the music catalog.",
            )
            .with_user_action(UserAction::new(
                UserActionCode::FreeDiskSpace,
                "Free up space for the music catalog",
                "the disk that holds the catalog",
            )),
            Self::Disk(e) => told(
                FailureCode::ImportTargetUnwritable,
                Stage::Transfer,
                NeedsUser,
                "Soulbeet cannot write to the folder of the music catalog.",
            )
            .with_cause(Service::Filesystem, None, e.to_string()),
            Self::Database(e) => crate::core::database_failure(Stage::Input, e),
            Self::Settings(problem) => told(
                FailureCode::BackendNotConfigured,
                Stage::Input,
                NeedsUser,
                &format!("The music catalog cannot be downloaded: {problem}."),
            ),
            Self::Busy => told(
                FailureCode::AlreadyRunning,
                Stage::Input,
                SameSourceLater,
                "The music catalog is busy. Try again when it is done.",
            ),
            Self::StillRead => told(
                FailureCode::AlreadyRunning,
                Stage::Input,
                SameSourceLater,
                "An older music catalog is still in use. Try again in a minute.",
            ),
            Self::NothingToGoBackTo => told(
                FailureCode::UnknownHandle,
                Stage::Input,
                NotRetryable,
                "There is no other version of the music catalog on this server.",
            ),
            Self::Unusable(cause) => told(
                FailureCode::MetadataUnavailable,
                Stage::Verify,
                NeedsUser,
                "The installed music catalog cannot be used any more. Install the current one.",
            )
            .with_cause(Service::Soulful, None, cause),
        }
    }
}

impl From<UnpackError> for Trouble {
    fn from(e: UnpackError) -> Self {
        match e {
            UnpackError::CutShort(_) => Self::Unreachable(e.to_string()),
            UnpackError::Damaged => Self::Damaged(e.to_string()),
            UnpackError::Write(e) => Self::disk(e),
        }
    }
}
