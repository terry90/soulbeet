//! Why the server has no answer from the catalog, as Search tells it.

use dioxus::fullstack::RequestError;
use dioxus::prelude::ServerFnError;
use shared::catalog_search::{CatalogMiss, CatalogTrouble};
use shared::failure::Failure;

pub fn catalog_miss(error: &ServerFnError) -> CatalogMiss {
    match error {
        ServerFnError::ServerError { code, details, .. } => {
            let failure = (details.clone()).and_then(|d| serde_json::from_value::<Failure>(d).ok());
            CatalogMiss::of_status(*code, failure.as_ref())
        }
        ServerFnError::Request(RequestError::Status(_, code)) => {
            CatalogMiss::of_status(*code, None)
        }
        _ => CatalogMiss::new(CatalogTrouble::Failed),
    }
}

#[cfg(test)]
mod tests {
    use shared::failure::{FailureCode, RetryAdvice, Stage};

    use super::*;

    fn refused(code: u16, failure: Option<FailureCode>) -> ServerFnError {
        let failure = failure
            .map(|code| Failure::new(code, Stage::Metadata, RetryAdvice::SameSourceLater, "raw"));
        ServerFnError::ServerError {
            message: "raw".into(),
            code,
            details: failure.map(|failure| serde_json::to_value(failure).unwrap()),
        }
    }

    #[test]
    fn each_way_to_get_no_answer_is_told_apart() {
        let of = |error: ServerFnError| {
            let miss = catalog_miss(&error);
            (miss.trouble, miss.musicbrainz_tried)
        };
        let late = refused(500, Some(FailureCode::SearchTimeout));
        assert_eq!(of(late), (CatalogTrouble::TimedOut, false));
        let down = refused(500, Some(FailureCode::MetadataUnavailable));
        assert_eq!(of(down), (CatalogTrouble::Failed, true));
        assert_eq!(of(refused(503, None)), (CatalogTrouble::Failed, false));
        assert_eq!(of(refused(504, None)), (CatalogTrouble::TimedOut, false));
        let gone = refused(500, Some(FailureCode::MetadataNotFound));
        assert_eq!(of(gone).0, CatalogTrouble::NotThere);
        let ended = ServerFnError::Request(RequestError::Status("ended".into(), 401));
        assert_eq!(of(ended).0, CatalogTrouble::SignedOut);
        assert_eq!(
            of(refused(403, None)).0,
            CatalogTrouble::Failed,
            "a proxy in front of it"
        );
        let away = ServerFnError::Request(RequestError::Connect("no route".into()));
        assert_eq!(of(away), (CatalogTrouble::Failed, false));
    }
}
