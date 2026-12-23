//! What the Library Care page asks its server, whichever way a client reaches it.

use std::future::Future;
use std::ops::Deref;
use std::pin::Pin;
use std::rc::Rc;

use dioxus::fullstack::{serde::de::DeserializeOwned, RequestError};
use dioxus::prelude::*;
use shared::download::{ArchivalUpgradeOutcome, TriggerArchivalUpgradeRequest};
use shared::library_care::{
    BackfillJobStatus, BackfillRequest, BatchDeleteConfirmation, BatchDeletePreview,
    BatchDeleteResult, DuplicateSelection, DuplicatesReport, LibraryAuditReport, LowBitrateQuery,
    LowBitrateReport, ReplacementConfirmation, ReplacementReview, ReplacementReviewRequest,
    TrackInspectView, TrackRetagRequest, TrackRetagResponse,
};
use shared::system::SystemReadiness;

use crate::{web_cover_art_url, Auth};

pub type CareAnswer<T> = Pin<Box<dyn Future<Output = Result<T, ServerFnError>>>>;

pub trait CareServer {
    fn audit(&self, folder_id: Option<String>, sample: usize) -> CareAnswer<LibraryAuditReport>;
    fn duplicates(&self, folder_id: Option<String>) -> CareAnswer<DuplicatesReport>;
    fn review_duplicates(&self, picked: Vec<DuplicateSelection>) -> CareAnswer<BatchDeletePreview>;
    fn delete_duplicates(&self, review: BatchDeleteConfirmation) -> CareAnswer<BatchDeleteResult>;
    fn low_quality(&self, query: LowBitrateQuery) -> CareAnswer<LowBitrateReport>;
    fn upgrade(&self, req: TriggerArchivalUpgradeRequest) -> CareAnswer<ArchivalUpgradeOutcome>;
    /// The listener's current or last run.
    fn run(&self) -> CareAnswer<Option<BackfillJobStatus>>;
    fn add_missing(&self, req: BackfillRequest) -> CareAnswer<BackfillJobStatus>;
    fn stop(&self) -> CareAnswer<Option<BackfillJobStatus>>;
    fn review_files(&self, req: ReplacementReviewRequest) -> CareAnswer<ReplacementReview>;
    fn replace_files(&self, review: ReplacementConfirmation) -> CareAnswer<BackfillJobStatus>;
    fn inspect(&self, song_id: String) -> CareAnswer<TrackInspectView>;
    fn retag(&self, req: TrackRetagRequest) -> CareAnswer<TrackRetagResponse>;
    fn readiness(&self) -> CareAnswer<SystemReadiness>;
    /// Where the page loads the cover of a song from.
    fn cover_url(&self, song_id: &str) -> Option<String>;
    /// Where it loads a reviewed cover from, as it is on disk.
    fn picture_url(&self, review_id: &str, file_id: &str) -> Option<String>;
}

/// A [`CareServer`] as a component property.
#[derive(Clone)]
pub struct CareApi(Rc<dyn CareServer>);

impl CareApi {
    pub fn new(server: impl CareServer + 'static) -> Self {
        Self(Rc::new(server))
    }
}

impl PartialEq for CareApi {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl Deref for CareApi {
    type Target = dyn CareServer;

    fn deref(&self) -> &Self::Target {
        &*self.0
    }
}

/// The website asks the server it came from, as the signed-in listener.
impl CareServer for Auth {
    fn audit(&self, folder_id: Option<String>, sample: usize) -> CareAnswer<LibraryAuditReport> {
        Box::pin(self.call(api::library_care_audit(folder_id, Some(sample))))
    }

    fn duplicates(&self, folder_id: Option<String>) -> CareAnswer<DuplicatesReport> {
        Box::pin(self.call(api::library_care_duplicates(folder_id)))
    }

    fn review_duplicates(&self, picked: Vec<DuplicateSelection>) -> CareAnswer<BatchDeletePreview> {
        Box::pin(self.call(api::library_care_duplicates_preview_delete(picked)))
    }

    fn delete_duplicates(&self, review: BatchDeleteConfirmation) -> CareAnswer<BatchDeleteResult> {
        Box::pin(self.call(api::library_care_duplicates_execute_delete(review)))
    }

    fn low_quality(&self, query: LowBitrateQuery) -> CareAnswer<LowBitrateReport> {
        Box::pin(self.call(api::library_care_low_bitrate(query)))
    }

    fn upgrade(&self, req: TriggerArchivalUpgradeRequest) -> CareAnswer<ArchivalUpgradeOutcome> {
        Box::pin(self.call(api::trigger_archival_upgrade(req)))
    }

    fn run(&self) -> CareAnswer<Option<BackfillJobStatus>> {
        Box::pin(self.call(api::library_care_backfill_status()))
    }

    fn add_missing(&self, req: BackfillRequest) -> CareAnswer<BackfillJobStatus> {
        Box::pin(self.call(api::library_care_backfill_start(req)))
    }

    fn stop(&self) -> CareAnswer<Option<BackfillJobStatus>> {
        Box::pin(self.call(api::library_care_backfill_cancel()))
    }

    fn review_files(&self, req: ReplacementReviewRequest) -> CareAnswer<ReplacementReview> {
        Box::pin(self.call(api::library_care_replace_review(req)))
    }

    fn replace_files(&self, review: ReplacementConfirmation) -> CareAnswer<BackfillJobStatus> {
        Box::pin(self.call(api::library_care_replace_start(review)))
    }

    fn inspect(&self, song_id: String) -> CareAnswer<TrackInspectView> {
        Box::pin(self.call(api::library_care_inspect_track(song_id)))
    }

    fn retag(&self, req: TrackRetagRequest) -> CareAnswer<TrackRetagResponse> {
        Box::pin(self.call(api::library_care_retag(req)))
    }

    fn readiness(&self) -> CareAnswer<SystemReadiness> {
        Box::pin(self.call(api::get_system_readiness()))
    }

    fn cover_url(&self, song_id: &str) -> Option<String> {
        Some(web_cover_art_url(song_id, 100))
    }

    fn picture_url(&self, review_id: &str, file_id: &str) -> Option<String> {
        Some(format!(
            "/api/library-care/replace/file/{review_id}/{file_id}"
        ))
    }
}

/// Reads what a server answered to a request of [`CareServer`], for a client that sends its own.
pub fn care_reply<T: DeserializeOwned>(status: u16, body: &[u8]) -> Result<T, ServerFnError> {
    // An address the server does not know shows a page of the website.
    let is_page = body.trim_ascii_start().starts_with(b"<");
    let error = |message: String, code| ServerFnError::ServerError {
        message,
        code,
        details: None,
    };
    if (200..300).contains(&status) && !is_page {
        return serde_json::from_slice(body)
            .map_err(|e| ServerFnError::Deserialization(e.to_string()));
    }
    if is_page {
        let code = if status < 400 { 404 } else { status };
        return Err(error(String::new(), code));
    }
    let refusal: serde_json::Value = serde_json::from_slice(body).unwrap_or_default();
    let told = serde_json::from_value(refusal["data"].clone());
    let message = refusal["message"].as_str().unwrap_or_default();
    Err(told.unwrap_or_else(|_| error(message.to_string(), status)))
}

/// A request that got no answer.
pub fn care_unreachable(why: impl ToString) -> ServerFnError {
    ServerFnError::Request(RequestError::Connect(why.to_string()))
}

/// The server does not know the request, so it is older than this app.
pub(super) fn is_older(error: &ServerFnError) -> bool {
    matches!(
        error,
        ServerFnError::ServerError {
            code: 404 | 405,
            ..
        } | ServerFnError::Request(RequestError::Status(_, 404 | 405))
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};

    #[test]
    fn a_refusal_keeps_its_words_and_its_reason() {
        let failure = Failure::new(
            FailureCode::DeleteChangedSincePreview,
            Stage::Delete,
            RetryAdvice::NeedsDecision,
            "The files changed.",
        );
        let said = ServerFnError::ServerError {
            message: "The files changed.".into(),
            code: 409,
            details: serde_json::to_value(&failure).ok(),
        };
        // The form in which a server function sends its error.
        let body = serde_json::json!({ "message": said.to_string(), "code": 409, "data": said });
        let read = care_reply::<bool>(409, body.to_string().as_bytes());
        assert_eq!(read, Err(said));
    }

    #[test]
    fn an_older_server_is_told_from_a_failing_one() {
        let page = b"\n<!DOCTYPE html><html></html>";
        for (status, body, older) in [
            (200, &page[..], true),
            (404, &page[..], true),
            (405, b"", true),
            (502, &page[..], false),
            (500, b"{\"message\":\"no\"}", false),
        ] {
            let error = care_reply::<bool>(status, body).unwrap_err();
            assert_eq!(is_older(&error), older, "{status}");
        }
        assert!(!is_older(&care_unreachable("no route")));
        assert_eq!(care_reply::<bool>(200, b"true"), Ok(true));
    }
}
