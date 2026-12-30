//! Why a question to the catalog has no answer or no rows, as the apps tell it.

use std::sync::{Mutex, PoisonError};

use shared::catalog_search::{
    short_words, CatalogAsk, CatalogEnd, CatalogGap, CatalogMiss, CatalogOutcome, CatalogRows,
    CatalogSection, CatalogTrouble, CatalogWhy, Staged,
};
use shared::failure::Failure;

use crate::error::CoreError;
use crate::models::RemoteCatalogResults;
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

/// The answer that the app shows, for when the same is asked again.
#[derive(Debug, Default)]
pub(crate) struct LastSearch(Mutex<Option<(CatalogAsk, RemoteCatalogResults)>>);

impl LastSearch {
    /// `answer` as the app is to show it.
    pub(crate) fn go_on(
        &self,
        ask: &CatalogAsk,
        mut answer: RemoteCatalogResults,
    ) -> RemoteCatalogResults {
        let mut last = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, shown)) = last.as_ref().filter(|(asked, _)| asked == ask) {
            answer.keep_rows(shown);
        }
        *last = Some((ask.clone(), answer.clone()));
        answer
    }
}

/// Why there are no rows of the catalog to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiCatalogWhy {
    TimedOut,
    Failed,
    /// The server does not know this device any more.
    SignedOut,
    /// There is no server.
    NotConnected,
    /// The catalog does not have the album or artist any more.
    NotThere,
    Nothing,
    AllOwned,
    /// Nothing of this kind, but of another.
    OtherTab,
}

impl From<CatalogWhy> for FfiCatalogWhy {
    fn from(why: CatalogWhy) -> Self {
        match why {
            CatalogWhy::Missed(trouble) => match trouble {
                CatalogTrouble::TimedOut => Self::TimedOut,
                // The app hides what the catalog says while Offline Only is on.
                CatalogTrouble::Failed | CatalogTrouble::Offline => Self::Failed,
                CatalogTrouble::SignedOut => Self::SignedOut,
                CatalogTrouble::NotConnected => Self::NotConnected,
                CatalogTrouble::NotThere => Self::NotThere,
            },
            CatalogWhy::Empty(outcome) => match outcome {
                CatalogOutcome::Nothing | CatalogOutcome::Found | CatalogOutcome::Pending => {
                    Self::Nothing
                }
                CatalogOutcome::AllOwned => Self::AllOwned,
                CatalogOutcome::OtherTab => Self::OtherTab,
                CatalogOutcome::Unanswered => Self::Failed,
            },
        }
    }
}

/// What stands in the place of the rows, and the ways on from there.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiCatalogEnd {
    pub why: FfiCatalogWhy,
    pub offers_musicbrainz: bool,
    /// Only MusicBrainz was asked, as the listener wanted.
    pub was_musicbrainz: bool,
    /// Another tab has something, or could not be asked.
    pub offers_all: bool,
    /// What was searched for, as short as a sentence repeats it.
    pub words: String,
}

impl FfiCatalogEnd {
    fn new(ask: &CatalogAsk, end: CatalogEnd) -> Self {
        Self {
            why: end.why.into(),
            offers_musicbrainz: end.offers_musicbrainz,
            was_musicbrainz: end.was_musicbrainz,
            offers_all: end.offers_all,
            words: short_words(&ask.query),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum FfiCatalogMiss {
    #[error("the catalog gave no answer")]
    Missed { end: FfiCatalogEnd },
}

impl FfiCatalogMiss {
    pub fn new(ask: &CatalogAsk, miss: CatalogMiss) -> Self {
        let end = (ask.missed(miss))
            .or_else(|| ask.missed(CatalogMiss::new(CatalogTrouble::Failed)))
            .expect("a failure has an end");
        Self::Missed {
            end: FfiCatalogEnd::new(ask, end),
        }
    }
}

/// One kind of row the catalog answers with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiCatalogSection {
    Tracks,
    Albums,
    Artists,
}

impl From<CatalogSection> for FfiCatalogSection {
    fn from(section: CatalogSection) -> Self {
        match section {
            CatalogSection::Tracks => Self::Tracks,
            CatalogSection::Albums => Self::Albums,
            CatalogSection::Artists => Self::Artists,
        }
    }
}

/// The kinds of rows that could not be asked for, beside others that were found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiCatalogGap {
    Tracks,
    Albums,
    Artists,
    TracksAlbums,
    TracksArtists,
    AlbumsArtists,
}

impl From<CatalogGap> for FfiCatalogGap {
    fn from(gap: CatalogGap) -> Self {
        match gap {
            CatalogGap::Tracks => Self::Tracks,
            CatalogGap::Albums => Self::Albums,
            CatalogGap::Artists => Self::Artists,
            CatalogGap::TracksAlbums => Self::TracksAlbums,
            CatalogGap::TracksArtists => Self::TracksArtists,
            CatalogGap::AlbumsArtists => Self::AlbumsArtists,
        }
    }
}

/// What an answer comes to under one tab of Search. Nothing while there are rows.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiCatalogTab {
    pub end: Option<FfiCatalogEnd>,
    /// The same when every row of the tab stands on the page already, as part of the library.
    pub end_when_owned: Option<FfiCatalogEnd>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiCatalogTabs {
    pub all: FfiCatalogTab,
    pub tracks: FfiCatalogTab,
    pub albums: FfiCatalogTab,
    pub artists: FfiCatalogTab,
    /// For the page with every kind.
    pub gap: Option<FfiCatalogGap>,
}

impl FfiCatalogTabs {
    pub fn new(ask: &CatalogAsk, rows: &CatalogRows) -> Self {
        let end = |rows: &CatalogRows, tab| {
            (ask.answered(rows, tab)).map(|end| FfiCatalogEnd::new(ask, end))
        };
        let under = |tab| FfiCatalogTab {
            end: end(rows, tab),
            end_when_owned: end(&rows.with_owned(tab), tab),
        };
        Self {
            all: under(None),
            tracks: under(Some(CatalogSection::Tracks)),
            albums: under(Some(CatalogSection::Albums)),
            artists: under(Some(CatalogSection::Artists)),
            gap: rows.gap().map(Into::into),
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
    use shared::catalog_search::CATALOG_WAIT_SECS;
    use shared::failure::{FailureCode, RetryAdvice, Service, Stage};
    use sqlx::SqlitePool;
    use tokio::sync::RwLock;

    use super::*;
    use crate::error::CoreResult;
    use crate::models::{RemoteCatalogArtist, SoulbeetAuth};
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
        engine.search_remote("driftwood", None, 20, false, None).await
    }

    fn trouble(answer: CoreResult<RemoteCatalogResults>) -> CatalogTrouble {
        catalog_miss(&answer.unwrap_err()).trouble
    }

    fn failure(code: FailureCode) -> Failure {
        Failure::new(code, Stage::Metadata, RetryAdvice::SameSourceLater, "raw")
    }

    fn refusal(code: FailureCode) -> Response {
        refused(failure(code))
    }

    fn refused(failure: Failure) -> Response {
        let body = json!({
            "message": "error running server function", "code": 409,
            "data": { "ServerError": { "message": "raw", "code": 409, "details": failure } },
        });
        (StatusCode::CONFLICT, body.to_string()).into_response()
    }

    #[test]
    fn the_same_words_take_no_row_away_while_the_rest_is_looked_up() {
        let words = |query: &str| CatalogAsk {
            query: query.into(),
            provider: None,
        };
        let answer = |artists: usize, pending: &[CatalogSection]| RemoteCatalogResults {
            query: "salt".into(),
            provider: "musicbrainz".into(),
            fallback_used: false,
            tracks: vec![],
            albums: vec![],
            artists: vec![
                RemoteCatalogArtist {
                    id: "a".into(),
                    name: "Nora Vance".into(),
                    disambiguation: None,
                    picture_url: None,
                    fan_count: None,
                    mbid: None,
                    provider: "musicbrainz".into(),
                };
                artists
            ],
            owned_tracks: 0,
            owned_albums: 0,
            unanswered: vec![],
            stage: 1,
            pending: pending.to_vec(),
        };
        let last = LastSearch::default();
        let shown = |query, found| last.go_on(&words(query), found).artists.len();
        assert_eq!(shown("salt", answer(2, &[])), 2);
        assert_eq!(shown("salt", answer(0, &[CatalogSection::Artists])), 2);
        assert_eq!(shown("salt", answer(1, &[])), 1, "it knows");
        assert_eq!(shown("wood", answer(0, &[CatalogSection::Artists])), 0);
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

        let offline = nowhere.search_remote("driftwood", None, 20, true, None).await;
        assert_eq!(trouble(offline), CatalogTrouble::Offline);
        let blank = nowhere.search_remote("  ", None, 20, false, None).await.unwrap();
        assert!(blank.tracks.is_empty());
    }

    #[tokio::test]
    async fn every_way_to_get_no_answer_keeps_its_name() {
        let slow = failure(FailureCode::SearchTimeout);
        for (answer, expected, musicbrainz_tried) in [
            (
                refusal(FailureCode::SearchTimeout),
                CatalogTrouble::TimedOut,
                false,
            ),
            (
                refused(slow.with_cause(Service::Musicbrainz, None, "no answer yet")),
                CatalogTrouble::TimedOut,
                true,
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
                CatalogTrouble::SignedOut,
                false,
            ),
            (
                (StatusCode::FORBIDDEN, "<html>").into_response(),
                CatalogTrouble::Failed,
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

    fn tabs(answer: &RemoteCatalogResults) -> FfiCatalogTabs {
        let ask = CatalogAsk {
            query: "driftwood".into(),
            provider: None,
        };
        FfiCatalogTabs::new(&ask, &answer.rows())
    }

    fn why(tab: &FfiCatalogTab) -> Option<FfiCatalogWhy> {
        tab.end.as_ref().map(|end| end.why)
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
        let tabs = tabs(&ask(&engine).await.unwrap());
        assert_eq!(why(&tabs.all), Some(FfiCatalogWhy::Nothing));
    }

    #[tokio::test]
    async fn a_kind_the_catalog_said_nothing_about_is_not_nothing() {
        let artist = json!({ "id": "a", "name": "Driftwood", "provider": "deezer" });
        let answer = found(json!({ "artists": [artist], "unanswered": ["albums"] }));
        let (engine, _) = engine(answer).await;
        let tabs = tabs(&ask(&engine).await.unwrap());
        assert_eq!(why(&tabs.all), None);
        assert_eq!(tabs.gap, Some(FfiCatalogGap::Albums));
        assert_eq!(why(&tabs.tracks), Some(FfiCatalogWhy::OtherTab));
        let albums = tabs.albums.end.unwrap();
        assert_eq!(albums.why, FfiCatalogWhy::Failed);
        assert!(albums.offers_musicbrainz, "only Deezer was asked");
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
        assert_eq!(why(&tabs(&answer).all), Some(FfiCatalogWhy::AllOwned));
    }

    #[tokio::test]
    async fn the_app_hears_what_to_say_when_it_shows_the_rows_as_part_of_the_library() {
        let album = json!({
            "id": "d", "title": "Codes", "artist": "Driftwood", "provider": "deezer",
        });
        let artist = json!({ "id": "a", "name": "Driftwood", "provider": "deezer" });
        let answer = found(json!({ "albums": [album], "artists": [artist] }));
        let (engine, _) = engine(answer).await;
        let tabs = tabs(&ask(&engine).await.unwrap());
        assert_eq!(why(&tabs.albums), None);
        let owned = tabs.albums.end_when_owned.unwrap();
        assert_eq!(owned.why, FfiCatalogWhy::AllOwned);
        assert!(owned.offers_all, "there is an artist");
        assert_eq!(tabs.all.end_when_owned, None);
    }

    #[test]
    fn a_question_without_an_answer_says_how_it_ended() {
        let long = CatalogAsk {
            query: "a".repeat(300),
            provider: None,
        };
        let miss = CatalogMiss::new(CatalogTrouble::TimedOut);
        let FfiCatalogMiss::Missed { end } = FfiCatalogMiss::new(&long, miss);
        assert_eq!(end.why, FfiCatalogWhy::TimedOut);
        assert!(end.offers_musicbrainz && !end.was_musicbrainz);
        assert_eq!(end.words, short_words(&long.query));
        let offline = CatalogMiss::new(CatalogTrouble::Offline);
        let FfiCatalogMiss::Missed { end } = FfiCatalogMiss::new(&long, offline);
        assert_eq!(end.why, FfiCatalogWhy::Failed);
    }
}
