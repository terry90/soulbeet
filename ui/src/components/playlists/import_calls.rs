//! How the playlist review reaches its server. The website and the desktop app each bring
//! their own [`ImportCalls`].

use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;

use shared::failure::{is_from_a_proxy, Failure, FailureCode};
use shared::playlist_import::{
    CommitPlaylistImportRequest, CommitPlaylistImportResponse, ImportOutcome,
    PlaylistImportPreview, RetryPlaylistImportRequest,
};
use soulbeet_i18n::Translator;

use super::kept_import::{KeptImport, KeptImports};

/// Why a step of an import did not work, for the review to say in the listener's language.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportFailure {
    /// Nothing came back, so the server may or may not have done it.
    NoAnswer,
    /// The server was not reached, so it has done nothing.
    Unreachable,
    /// The link or what was asked for cannot be used as it is.
    Unusable,
    /// What was asked for is not kept, or cannot be opened.
    Gone,
    /// The service behind the link does not answer now.
    ServiceAway,
    NameTaken,
    /// The name is taken by the playlist that a request without an answer has made.
    AlreadyThere,
    FolderRequired,
    /// Navidrome cannot be asked now.
    LibraryAway,
    /// Somebody else signed in in this browser since the page was loaded.
    OtherAccount,
    Other,
}

impl From<&Failure> for ImportFailure {
    fn from(failure: &Failure) -> Self {
        match failure.code {
            FailureCode::InvalidInput => Self::Unusable,
            FailureCode::UnknownHandle
            | FailureCode::ExpiredHandle
            | FailureCode::PlaylistNotFound
            | FailureCode::PlaylistNotEditable => Self::Gone,
            FailureCode::MetadataUnavailable
            | FailureCode::MetadataNotFound
            | FailureCode::MetadataRateLimited => Self::ServiceAway,
            FailureCode::PlaylistNameTaken => Self::NameTaken,
            FailureCode::FolderRequired => Self::FolderRequired,
            FailureCode::NavidromeUnreachable
            | FailureCode::NavidromeAuthFailed
            | FailureCode::NavidromeNotLinked
            | FailureCode::NavidromeCircuitOpen
            | FailureCode::NavidromeRefused => Self::LibraryAway,
            _ => Self::Other,
        }
    }
}

impl ImportFailure {
    /// The failure an HTTP answer stands for: a refusal names its [`Failure`], a proxy in front
    /// of the server answers for it when it gave up waiting.
    pub fn of_status(status: u16, details: Option<&Failure>) -> Self {
        match (details, status) {
            (Some(failure), _) => failure.into(),
            (None, status) if is_from_a_proxy(status) => Self::NoAnswer,
            (None, _) => Self::Other,
        }
    }
}

/// How an import ended, told to the app as well as to the review.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportEnd {
    /// What was looked up to get these songs, as the listener wrote it.
    pub asked: String,
    pub playlist_name: String,
    pub answer: Result<CommitPlaylistImportResponse, ImportFailure>,
    /// The review was closed or shows something else, so only the app can still tell the listener.
    pub unseen: bool,
    /// Its songs that could not start, for [`KeptImports`].
    pub kept: Option<KeptImport>,
}

/// What the app still has to say about an import whose review is gone. [`KeptImportNotice`]
/// tells of songs that could not start.
///
/// [`KeptImportNotice`]: super::KeptImportNotice
pub fn import_end_notice(t: Translator, end: &ImportEnd) -> Option<String> {
    if !end.unseen || end.kept.is_some() {
        return None;
    }
    let name = &end.playlist_name;
    Some(match &end.answer {
        Ok(done) if done.refused > 0 => {
            t.playlists_review_toast_refused(done.refused as u64, &done.playlist_name)
        }
        Ok(done) => t.library_imported_playlist_toast(
            &done.playlist_name,
            done.already_in_library,
            done.queued_for_download + done.already_running,
        ),
        Err(ImportFailure::NoAnswer) => t.playlists_review_toast_unknown(name),
        Err(ImportFailure::AlreadyThere) => t.playlists_review_already_there().to_string(),
        Err(ImportFailure::OtherAccount) => t.settings_link_device_other_account().to_string(),
        Err(_) => t.playlists_review_toast_failed(name),
    })
}

pub type ImportAnswer<T> = Pin<Box<dyn Future<Output = Result<T, ImportFailure>>>>;

/// What the review asks of its server and its app. An answer must not depend on the review
/// staying open: an import goes on after its window closes.
pub trait ImportCalls {
    fn preview(&self, url: String) -> ImportAnswer<PlaylistImportPreview>;
    fn commit(
        &self,
        request: CommitPlaylistImportRequest,
    ) -> ImportAnswer<CommitPlaylistImportResponse>;
    fn retry(&self, request: RetryPlaylistImportRequest) -> ImportAnswer<Vec<ImportOutcome>>;
    /// Whether the listener has a folder for new songs.
    fn has_folder(&self) -> ImportAnswer<bool>;
    /// Whether the app knows a playlist of the listener that is called `name`.
    fn has_playlist(&self, name: &str) -> bool;
    /// Why the library cannot be checked, when the app knows more than that.
    fn library_notice(&self) -> Option<String>;
    /// The listener switched to offline only.
    fn offline(&self) -> bool;
    fn ended(&self, end: ImportEnd);
    fn kept(&self) -> KeptImports;
    /// Shows the listener's playlist `name`.
    fn open_playlist(&self, name: String);
}

/// The calls as a component's prop.
#[derive(Clone)]
pub struct ImportService(Rc<dyn ImportCalls>);

impl ImportService {
    pub fn new(calls: impl ImportCalls + 'static) -> Self {
        Self(Rc::new(calls))
    }
}

impl std::ops::Deref for ImportService {
    type Target = dyn ImportCalls;

    fn deref(&self) -> &Self::Target {
        &*self.0
    }
}

impl PartialEq for ImportService {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

#[cfg(test)]
mod tests {
    use shared::failure::{RetryAdvice, Stage};

    use super::*;

    #[test]
    fn an_answer_that_never_came_is_told_from_a_refusal() {
        assert_eq!(ImportFailure::of_status(504, None), ImportFailure::NoAnswer);
        assert_eq!(ImportFailure::of_status(500, None), ImportFailure::Other);
        let taken = Failure::new(
            FailureCode::PlaylistNameTaken,
            Stage::Playlist,
            RetryAdvice::NotRetryable,
            "Another playlist has that name",
        );
        assert_eq!(
            ImportFailure::of_status(409, Some(&taken)),
            ImportFailure::NameTaken
        );
    }
}
