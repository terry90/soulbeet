//! What the server recorded about a download, as the details of a mobile client show it.

use shared::backends;
use shared::download::{DiagnosticAttempt, DiagnosticEvent, JobDiagnostics, SearchStats};
use shared::failure::{Failure, RetryAdvice, Stage};

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiDiagnosis {
    pub failure: Option<FfiDiagnosisFailure>,
    /// The sources that were tried.
    pub attempts: Vec<FfiDiagnosisAttempt>,
    pub search: Option<FfiDiagnosisSearch>,
    pub timeline: Vec<FfiDiagnosisEvent>,
}

impl From<JobDiagnostics> for FfiDiagnosis {
    fn from(v: JobDiagnostics) -> Self {
        Self {
            failure: v.failure.map(Into::into),
            attempts: v.attempts.into_iter().map(Into::into).collect(),
            search: v.search_stats.map(Into::into),
            timeline: v.timeline.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiDiagnosisFailure {
    pub stage: FfiDiagnosisStage,
    pub code: String,
    /// In the words of the server.
    pub said: String,
    pub advice: FfiRetryAdvice,
    /// What its listener can do, and where.
    pub action: Option<String>,
    pub action_place: Option<String>,
}

impl From<Failure> for FfiDiagnosisFailure {
    fn from(v: Failure) -> Self {
        let (action, action_place) = v.user_action.map(|a| (a.what, a.where_)).unzip();
        Self {
            stage: v.stage.into(),
            code: v.code.as_str().to_string(),
            said: v.message,
            advice: v.retry.into(),
            action,
            action_place,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiDiagnosisAttempt {
    pub attempt: u32,
    pub source: Option<String>,
    pub service: Option<String>,
    pub seconds: Option<u64>,
    pub outcome: String,
    /// Why it failed, in the words of the server.
    pub said: Option<String>,
}

impl From<DiagnosticAttempt> for FfiDiagnosisAttempt {
    fn from(v: DiagnosticAttempt) -> Self {
        Self {
            attempt: v.attempt,
            seconds: v.seconds(),
            service: v.backend.map(|id| backends::name(&id).to_string()),
            source: v.source,
            outcome: v.outcome,
            said: v.failure.map(|failure| failure.message),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiDiagnosisSearch {
    pub query: String,
    pub responses: u32,
    pub files: u32,
    pub locked: u32,
    pub below_floor: u32,
    pub not_audio: u32,
    pub rejected: Vec<FfiRejectedFor>,
    pub closest: Vec<FfiRejectedFile>,
}

/// How many files were left out for a reason.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiRejectedFor {
    pub reason: String,
    pub count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiRejectedFile {
    pub name: String,
    pub source: String,
    pub reason: String,
}

impl From<SearchStats> for FfiDiagnosisSearch {
    fn from(v: SearchStats) -> Self {
        Self {
            query: v.query_text,
            responses: v.response_count,
            files: v.file_count,
            locked: v.locked_file_count,
            below_floor: v.below_floor,
            not_audio: v.not_audio,
            rejected: (v.rejection_counts.into_iter())
                .map(|(reason, count)| FfiRejectedFor { reason, count })
                .collect(),
            closest: (v.top_rejected.into_iter())
                .map(|file| FfiRejectedFile {
                    name: file.label,
                    source: file.source,
                    reason: file.reason,
                })
                .collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiDiagnosisEvent {
    /// None for a step of a later server.
    pub stage: Option<FfiDiagnosisStage>,
    pub event: String,
    /// Its source and its reason, in the words of the server.
    pub told: Vec<String>,
    /// What a search found.
    pub responses: Option<u64>,
    pub files: Option<u64>,
}

impl From<DiagnosticEvent> for FfiDiagnosisEvent {
    fn from(v: DiagnosticEvent) -> Self {
        let (responses, files) = v.found().unzip();
        Self {
            stage: v.stage.map(Into::into),
            told: v.told().into_iter().map(String::from).collect(),
            responses,
            files,
            event: v.event,
        }
    }
}

/// The step of a download.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiDiagnosisStage {
    Input,
    Metadata,
    LibraryCheck,
    SourceSearch,
    Enqueue,
    Transfer,
    FileLookup,
    Verify,
    Import,
    Index,
    Playlist,
    Delete,
    Share,
    Retag,
}

impl From<Stage> for FfiDiagnosisStage {
    fn from(v: Stage) -> Self {
        match v {
            Stage::Input => Self::Input,
            Stage::Metadata => Self::Metadata,
            Stage::LibraryCheck => Self::LibraryCheck,
            Stage::SourceSearch => Self::SourceSearch,
            Stage::Enqueue => Self::Enqueue,
            Stage::Transfer => Self::Transfer,
            Stage::FileLookup => Self::FileLookup,
            Stage::Verify => Self::Verify,
            Stage::Import => Self::Import,
            Stage::Index => Self::Index,
            Stage::Playlist => Self::Playlist,
            Stage::Delete => Self::Delete,
            Stage::Share => Self::Share,
            Stage::Retag => Self::Retag,
        }
    }
}

/// What helps after a failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiRetryAdvice {
    SameSourceLater,
    OtherSource,
    OtherQuery,
    NeedsDecision,
    NeedsUser,
    NotRetryable,
    PerItem,
}

impl From<RetryAdvice> for FfiRetryAdvice {
    fn from(v: RetryAdvice) -> Self {
        match v {
            RetryAdvice::SameSourceLater => Self::SameSourceLater,
            RetryAdvice::OtherSource => Self::OtherSource,
            RetryAdvice::OtherQuery => Self::OtherQuery,
            RetryAdvice::NeedsDecision => Self::NeedsDecision,
            RetryAdvice::NeedsUser => Self::NeedsUser,
            RetryAdvice::NotRetryable => Self::NotRetryable,
            RetryAdvice::PerItem => Self::PerItem,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use shared::failure::{FailureCode, UserAction, UserActionCode};

    #[test]
    fn a_diagnosis_reaches_a_mobile_client_whole() {
        let mut search_stats = SearchStats {
            query_text: "hollow pines cold frame".into(),
            response_count: 4,
            file_count: 9,
            locked_file_count: 1,
            not_audio: 2,
            below_floor: 3,
            ..SearchStats::default()
        };
        search_stats.record_rejection("peer", "Cold Frame (live).mp3", Some(0.7), "version_veto");
        let mut failure = Failure::new(
            FailureCode::SearchAllFiltered,
            Stage::SourceSearch,
            RetryAdvice::OtherQuery,
            "Nothing fits",
        );
        failure.user_action = Some(UserAction::new(
            UserActionCode::FixDownloadPath,
            "Set the path",
            "Settings",
        ));
        let facts = serde_json::json!({
            "source": "peer", "code": "search_all_filtered", "response_count": 4, "file_count": 9,
        });
        let diagnosis = FfiDiagnosis::from(JobDiagnostics {
            job_id: "j1".into(),
            state: "failed".into(),
            failure: Some(failure.clone()),
            search_stats: Some(search_stats),
            attempts: vec![DiagnosticAttempt {
                slot: 0,
                attempt: 1,
                source: Some("peer".into()),
                backend: Some("slskd".into()),
                item: None,
                started_at: Some(100),
                ended_at: Some(125),
                outcome: "failed".into(),
                failure: Some(failure),
            }],
            timeline: vec![DiagnosticEvent {
                seq: 1,
                at: 0,
                stage: Some(Stage::SourceSearch),
                event: "search_diagnostics".into(),
                facts: facts.as_object().unwrap().clone(),
            }],
            continued_by: None,
        });
        let failure = diagnosis.failure.unwrap();
        assert_eq!(failure.stage, FfiDiagnosisStage::SourceSearch);
        assert_eq!(failure.code, "search_all_filtered");
        assert_eq!(failure.advice, FfiRetryAdvice::OtherQuery);
        assert_eq!(failure.action.as_deref(), Some("Set the path"));
        assert_eq!(failure.action_place.as_deref(), Some("Settings"));
        let attempt = &diagnosis.attempts[0];
        assert_eq!((attempt.seconds, attempt.attempt), (Some(25), 1));
        assert_eq!(attempt.said.as_deref(), Some("Nothing fits"));
        assert_eq!(attempt.service.as_deref(), Some(backends::name("slskd")));
        let search = diagnosis.search.unwrap();
        assert_eq!((search.responses, search.files, search.locked), (4, 9, 1));
        assert_eq!((search.below_floor, search.not_audio), (3, 2));
        assert_eq!(search.rejected[0].reason, "version_veto");
        assert_eq!(search.closest[0].name, "Cold Frame (live).mp3");
        let event = &diagnosis.timeline[0];
        assert_eq!(event.told, ["peer", "search_all_filtered"]);
        assert_eq!((event.responses, event.files), (Some(4), Some(9)));
    }
}
