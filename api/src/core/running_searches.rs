//! Searches of the catalog that are on their way. Everybody who asks the same waits for the same one.

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use shared::catalog_search::CATALOG_WAIT_SECS;
use shared::failure::{Failure, FailureCode, RetryAdvice, Service, Stage};
use shared::metadata::UnifiedCatalogSearch;
use tokio::sync::watch;

/// Shorter than what the clients wait, so that they hear it from the server.
pub(super) const CATALOG_DEADLINE: Duration = Duration::from_secs(CATALOG_WAIT_SECS - 1);

pub(super) type Found = Result<UnifiedCatalogSearch, Failure>;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct Question {
    pub words: String,
    /// Else the usual catalog comes first.
    pub only_musicbrainz: bool,
    pub limit: usize,
}

#[derive(Default)]
struct Search {
    asks_musicbrainz: bool,
    found: Option<Found>,
}

/// Lets a search say how far it is.
pub(super) struct Progress(watch::Sender<Search>);

impl Progress {
    pub fn asks_musicbrainz(&self) {
        self.0.send_modify(|search| search.asks_musicbrainz = true);
    }
}

#[derive(Default)]
pub(super) struct RunningSearches(Mutex<HashMap<Question, watch::Receiver<Search>>>);

impl RunningSearches {
    /// The answer to `question`, for which `search` runs unless it is asked already. It goes on
    /// when nobody waits any longer, so that the next one who asks finds it further on or its
    /// answer kept.
    pub async fn answer<F>(&self, question: Question, search: impl FnOnce(Progress) -> F) -> Found
    where
        F: Future<Output = Found> + Send + 'static,
    {
        let mut running = self.join(question, search);
        let ended = running.wait_for(|search| search.found.is_some());
        let answer = (tokio::time::timeout(CATALOG_DEADLINE, ended).await)
            .map(|search| search.ok().and_then(|search| search.found.clone()));
        match answer {
            Ok(Some(found)) => found,
            Ok(None) => Err(catalog_down("The search stopped.")),
            Err(_) => Err(too_slow(running.borrow().asks_musicbrainz)),
        }
    }

    fn join<F>(
        &self,
        question: Question,
        search: impl FnOnce(Progress) -> F,
    ) -> watch::Receiver<Search>
    where
        F: Future<Output = Found> + Send + 'static,
    {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        // One that ended has nobody left who sends.
        all.retain(|_, running| running.has_changed().is_ok());
        if let Some(running) = all.get(&question) {
            return running.clone();
        }
        let (sender, running) = watch::channel(Search::default());
        let search = search(Progress(sender.clone()));
        tokio::spawn(async move {
            let found = search.await;
            sender.send_modify(|search| search.found = Some(found));
        });
        all.insert(question, running.clone());
        running
    }
}

fn too_slow(asked_musicbrainz: bool) -> Failure {
    let failure = Failure::new(
        FailureCode::SearchTimeout,
        Stage::Metadata,
        RetryAdvice::SameSourceLater,
        "The catalog took too long to answer.",
    );
    match asked_musicbrainz {
        true => failure.with_cause(Service::Musicbrainz, None, "no answer yet"),
        false => failure,
    }
}

pub(super) fn catalog_down(message: impl Into<String>) -> Failure {
    Failure::new(
        FailureCode::MetadataUnavailable,
        Stage::Metadata,
        RetryAdvice::SameSourceLater,
        message,
    )
}
