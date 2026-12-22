//! Why a question to the catalog has no answer, as the apps tell it.

use shared::catalog_search::{
    CatalogMiss, CatalogOutcome, CatalogRows, CatalogSection, CatalogTrouble,
};
use shared::failure::Failure;

use crate::error::CoreError;
use crate::transfers::error_details;

pub fn catalog_miss(error: &CoreError) -> CatalogMiss {
    match error {
        CoreError::NotConfigured(_) => CatalogMiss::new(CatalogTrouble::NotConnected),
        CoreError::Offline(_) => CatalogMiss::new(CatalogTrouble::Offline),
        CoreError::Http(error) if error.is_timeout() => CatalogMiss::new(CatalogTrouble::TimedOut),
        CoreError::ServerHttp { status, body } => {
            let failure: Option<Failure> =
                error_details(body).and_then(|details| serde_json::from_value(details).ok());
            CatalogMiss::of_status(*status, failure.as_ref())
        }
        _ => CatalogMiss::new(CatalogTrouble::Failed),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum FfiCatalogMiss {
    #[error("the catalog took too long")]
    TimedOut { musicbrainz_tried: bool },
    #[error("the catalog could not be asked")]
    Failed { musicbrainz_tried: bool },
    /// No server, or none that knows this device.
    #[error("no server is connected")]
    NotConnected,
    #[error("Offline Only is on")]
    Offline,
    /// The catalog does not have the album or artist any more.
    #[error("not in the catalog")]
    NotThere,
}

impl From<CatalogMiss> for FfiCatalogMiss {
    fn from(miss: CatalogMiss) -> Self {
        let musicbrainz_tried = miss.musicbrainz_tried;
        match miss.trouble {
            CatalogTrouble::TimedOut => Self::TimedOut { musicbrainz_tried },
            CatalogTrouble::Failed => Self::Failed { musicbrainz_tried },
            CatalogTrouble::NotConnected => Self::NotConnected,
            CatalogTrouble::Offline => Self::Offline,
            CatalogTrouble::NotThere => Self::NotThere,
        }
    }
}

/// What an answer comes to under one of the tabs of Search.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiCatalogOutcome {
    Found,
    Nothing,
    AllOwned,
    /// Nothing of this kind, but of another.
    OtherTab,
    /// The catalog said nothing about this kind.
    Unanswered,
}

impl From<CatalogOutcome> for FfiCatalogOutcome {
    fn from(outcome: CatalogOutcome) -> Self {
        match outcome {
            CatalogOutcome::Found => Self::Found,
            CatalogOutcome::Nothing => Self::Nothing,
            CatalogOutcome::AllOwned => Self::AllOwned,
            CatalogOutcome::OtherTab => Self::OtherTab,
            CatalogOutcome::Unanswered => Self::Unanswered,
        }
    }
}

/// The same for each tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct FfiCatalogOutcomes {
    pub all: FfiCatalogOutcome,
    pub tracks: FfiCatalogOutcome,
    pub albums: FfiCatalogOutcome,
    pub artists: FfiCatalogOutcome,
}

impl From<&CatalogRows> for FfiCatalogOutcomes {
    fn from(rows: &CatalogRows) -> Self {
        let under = |tab| rows.outcome(tab).into();
        Self {
            all: under(None),
            tracks: under(Some(CatalogSection::Tracks)),
            albums: under(Some(CatalogSection::Albums)),
            artists: under(Some(CatalogSection::Artists)),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    use axum::http::StatusCode;
    use axum::response::{IntoResponse, Response};
    use axum::routing::post;
    use axum::{Json, Router};
    use serde_json::{json, Value};
    use shared::catalog_search::{CatalogOutcome, CatalogSection, CATALOG_WAIT_SECS};
    use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};
    use sqlx::SqlitePool;
    use tokio::sync::RwLock;

    use super::*;
    use crate::error::CoreResult;
    use crate::models::{RemoteCatalogResults, SoulbeetAuth};
    use crate::search::SearchEngine;

    async fn database() -> SqlitePool {
        crate::db::open_pool(std::path::Path::new(":memory:"))
            .await
            .unwrap()
    }

    async fn engine(answer: Response) -> (SearchEngine, Arc<AtomicUsize>) {
        engine_with(database().await, answer).await
    }

    async fn engine_with(pool: SqlitePool, answer: Response) -> (SearchEngine, Arc<AtomicUsize>) {
        let hits = Arc::new(AtomicUsize::new(0));
        let counted = hits.clone();
        let answer = Arc::new(std::sync::Mutex::new(Some(answer)));
        let routes = Router::new().route(
            "/api/metadata/search/unified",
            post(move || {
                counted.fetch_add(1, Ordering::SeqCst);
                let answer = answer.lock().unwrap().take();
                async move { answer.expect("one question") }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
        let auth = Some(SoulbeetAuth::Bearer("t".into()));
        let engine = SearchEngine::new(
            pool,
            crate::test_http_client(),
            Some(server),
            Arc::new(RwLock::new(auth)),
        );
        (engine, hits)
    }

    async fn ask(engine: &SearchEngine) -> CoreResult<RemoteCatalogResults> {
        engine.search_remote("driftwood", None, 20, false).await
    }

    fn trouble(answer: CoreResult<RemoteCatalogResults>) -> CatalogTrouble {
        catalog_miss(&answer.unwrap_err()).trouble
    }

    fn refusal(code: FailureCode) -> Response {
        let failure = Failure::new(code, Stage::Metadata, RetryAdvice::SameSourceLater, "raw");
        let body = json!({
            "message": "error running server function", "code": 409,
            "data": { "ServerError": { "message": "raw", "code": 409, "details": failure } },
        });
        (StatusCode::CONFLICT, body.to_string()).into_response()
    }

    #[tokio::test]
    async fn an_app_without_a_server_says_so_instead_of_finding_nothing() {
        let nowhere = SearchEngine::new(
            database().await,
            crate::test_http_client(),
            None,
            Arc::new(RwLock::new(Some(SoulbeetAuth::Bearer("t".into())))),
        );
        assert_eq!(trouble(ask(&nowhere).await), CatalogTrouble::NotConnected);

        let signed_out = SearchEngine::new(
            database().await,
            crate::test_http_client(),
            Some("http://127.0.0.1:9".into()),
            Arc::new(RwLock::new(None)),
        );
        assert_eq!(
            trouble(ask(&signed_out).await),
            CatalogTrouble::NotConnected
        );

        let offline = nowhere.search_remote("driftwood", None, 20, true).await;
        assert_eq!(trouble(offline), CatalogTrouble::Offline);
        let blank = nowhere.search_remote("  ", None, 20, false).await.unwrap();
        assert!(blank.tracks.is_empty());
    }

    #[tokio::test]
    async fn every_way_to_get_no_answer_keeps_its_name() {
        for (answer, expected, musicbrainz_tried) in [
            (
                refusal(FailureCode::SearchTimeout),
                CatalogTrouble::TimedOut,
                false,
            ),
            (
                refusal(FailureCode::MetadataUnavailable),
                CatalogTrouble::Failed,
                true,
            ),
            (
                (StatusCode::SERVICE_UNAVAILABLE, "<html>").into_response(),
                CatalogTrouble::Failed,
                false,
            ),
            (
                StatusCode::GATEWAY_TIMEOUT.into_response(),
                CatalogTrouble::TimedOut,
                false,
            ),
            (
                StatusCode::UNAUTHORIZED.into_response(),
                CatalogTrouble::NotConnected,
                false,
            ),
            (
                (StatusCode::OK, "<html>a login page</html>").into_response(),
                CatalogTrouble::Failed,
                false,
            ),
        ] {
            let (engine, hits) = engine(answer).await;
            let miss = catalog_miss(&ask(&engine).await.unwrap_err());
            assert_eq!(miss.trouble, expected);
            assert_eq!(miss.musicbrainz_tried, musicbrainz_tried, "{expected:?}");
            assert_eq!(hits.load(Ordering::SeqCst), 1, "asks once");
        }
    }

    #[tokio::test]
    async fn a_server_that_never_answers_took_too_long() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let engine = SearchEngine::new(
            database().await,
            crate::test_http_client(),
            Some(format!("http://{}", listener.local_addr().unwrap())),
            Arc::new(RwLock::new(Some(SoulbeetAuth::Bearer("t".into())))),
        );
        tokio::time::pause();
        let start = tokio::time::Instant::now();
        assert_eq!(trouble(ask(&engine).await), CatalogTrouble::TimedOut);
        assert!(start.elapsed().as_secs() <= CATALOG_WAIT_SECS);
    }

    fn found(more: Value) -> Response {
        let mut body = json!({ "query": "driftwood", "provider": "deezer" });
        for (key, value) in more.as_object().unwrap() {
            body[key] = value.clone();
        }
        Json(body).into_response()
    }

    #[tokio::test]
    async fn an_answer_of_an_older_server_with_nothing_in_it_is_nothing() {
        let (engine, _) = engine(found(json!({}))).await;
        let rows = ask(&engine).await.unwrap().rows();
        assert_eq!(rows.outcome(None), CatalogOutcome::Nothing);
    }

    #[tokio::test]
    async fn a_kind_the_catalog_said_nothing_about_is_not_nothing() {
        let artist = json!({ "id": "a", "name": "Driftwood", "provider": "deezer" });
        let answer = found(json!({ "artists": [artist], "unanswered": ["albums"] }));
        let (engine, _) = engine(answer).await;
        let rows = ask(&engine).await.unwrap().rows();
        assert_eq!(
            rows.outcome(Some(CatalogSection::Albums)),
            CatalogOutcome::Unanswered
        );
        assert_eq!(rows.outcome(None), CatalogOutcome::Found);
    }

    #[tokio::test]
    async fn rows_the_library_has_are_counted_before_they_go() {
        let track = json!({
            "id": "t", "title": "Codes", "artist": "Driftwood", "provider": "deezer",
        });
        let pool = database().await;
        sqlx::query(
            "INSERT INTO tracks (id, title, artist_name, album_name, updated_at) \
             VALUES ('1', 'Codes', 'Driftwood', '', 0)",
        )
        .execute(&pool)
        .await
        .unwrap();
        let (engine, _) = engine_with(pool, found(json!({ "tracks": [track] }))).await;
        let answer = ask(&engine).await.unwrap();
        assert!(answer.tracks.is_empty());
        assert_eq!(answer.rows().outcome(None), CatalogOutcome::AllOwned);
    }
}
