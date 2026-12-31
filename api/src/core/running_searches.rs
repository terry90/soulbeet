//! Searches of the catalog that are on their way. Everybody who asks the same waits for the same one.

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use shared::catalog_search::{Staged, CATALOG_WAIT_SECS};
use shared::failure::{Failure, FailureCode, RetryAdvice, Service, Stage};
use shared::metadata::UnifiedCatalogSearch;
use tokio::sync::{watch, OwnedSemaphorePermit, Semaphore};
use tokio::time::Instant;

/// Shorter than what the clients wait, so that they hear it from the server.
pub(super) const CATALOG_DEADLINE: Duration = Duration::from_secs(CATALOG_WAIT_SECS - 1);
/// How long a client that got a part may take to ask for the rest.
const RETURNS_WITHIN: Duration = Duration::from_secs(2);
/// A client may ask for the rest of a search that ended in between.
const KEPT: Duration = Duration::from_secs(60);
/// MusicBrainz takes about one question each second. More at a time would only wait for that where
/// nobody can call them back.
const LIVE_AT_ONCE: usize = 3;

pub(super) type Found = Result<UnifiedCatalogSearch, Failure>;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct Ask {
    pub words: String,
    /// Else the catalog on this server comes first.
    pub only_musicbrainz: bool,
    pub limit: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct Question {
    pub ask: Ask,
    /// Of the catalog on this server.
    pub generation: Option<String>,
}

#[derive(Default)]
struct State {
    asks_musicbrainz: bool,
    /// The last stage, or why there is none.
    found: Option<Found>,
    ended: Option<Instant>,
}

impl State {
    fn has_news(&self, seen: Option<u32>) -> bool {
        self.ended.is_some()
            || matches!((&self.found, seen), (Some(Ok(part)), Some(seen)) if part.stage > seen)
    }
}

struct Run {
    state: watch::Receiver<State>,
    askers: Arc<watch::Sender<usize>>,
}

/// Somebody who waits for a search, until it is dropped.
struct Asker(Arc<watch::Sender<usize>>);

impl Asker {
    fn of(run: &Run) -> Self {
        run.askers.send_modify(|askers| *askers += 1);
        Self(run.askers.clone())
    }
}

impl Drop for Asker {
    fn drop(&mut self) {
        self.0.send_modify(|askers| *askers -= 1);
    }
}

type Runs = Arc<Mutex<HashMap<Question, Run>>>;

fn lock(runs: &Runs) -> MutexGuard<'_, HashMap<Question, Run>> {
    runs.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Lets a search say how far it is.
pub(super) struct Progress {
    question: Question,
    state: watch::Sender<State>,
    askers: Arc<watch::Sender<usize>>,
    runs: Runs,
    turns: Arc<Semaphore>,
}

impl Progress {
    /// Hands out a part of the answer.
    pub fn show(&self, part: UnifiedCatalogSearch) {
        self.state.send_modify(|state| state.found = Some(Ok(part)));
    }

    /// What `work` comes to. None when nobody waits for the answer any more: every asker got it
    /// whole, hung up, gave up at the deadline, or got a part and did not come back.
    pub async fn while_asked<T>(&self, work: impl Future<Output = T>) -> Option<T> {
        let mut askers = self.askers.subscribe();
        tokio::pin!(work);
        loop {
            let done = tokio::select! {
                biased;
                _ = askers.wait_for(|askers| *askers == 0) => None,
                done = &mut work => Some(done),
            };
            let mut runs = lock(&self.runs);
            if *self.askers.borrow() == 0 {
                runs.remove(&self.question);
                return None;
            }
            if done.is_some() {
                return done;
            }
        }
    }

    /// Waits until MusicBrainz can be asked, while somebody waits for the answer.
    pub async fn turn(&self) -> Option<OwnedSemaphorePermit> {
        let turn = self.while_asked(self.turns.clone().acquire_owned()).await?;
        self.state.send_modify(|state| state.asks_musicbrainz = true);
        turn.ok()
    }
}

pub(super) struct RunningSearches {
    runs: Runs,
    turns: Arc<Semaphore>,
}

impl Default for RunningSearches {
    fn default() -> Self {
        Self {
            runs: Runs::default(),
            turns: Arc::new(Semaphore::new(LIVE_AT_ONCE)),
        }
    }
}

impl RunningSearches {
    /// The answer to `question`, for which `search` runs unless it is asked already: whole, or for
    /// an asker who saw a stage the first one after it. A `search` that nobody waits for ends with
    /// None.
    pub async fn answer<F>(
        &self,
        question: Question,
        seen: Option<u32>,
        search: impl FnOnce(Progress) -> F,
    ) -> Found
    where
        F: Future<Output = Option<Found>> + Send + 'static,
    {
        let (mut running, asker) = self.join(question, seen, search);
        let news = running.wait_for(|state| state.has_news(seen));
        let in_time = tokio::time::timeout(CATALOG_DEADLINE, news).await;
        let in_time = in_time.map(|state| state.ok().and_then(|state| state.found.clone()));
        match in_time {
            Ok(Some(found)) => {
                if found.as_ref().is_ok_and(|part| !part.is_complete()) {
                    tokio::spawn(async move {
                        tokio::time::sleep(RETURNS_WITHIN).await;
                        drop(asker);
                    });
                }
                found
            }
            Ok(None) => Err(catalog_down("The search stopped.")),
            Err(_) => {
                let state = running.borrow();
                match &state.found {
                    Some(Ok(part)) if !part.is_empty() => {
                        let mut part = part.clone();
                        part.give_up();
                        Ok(part)
                    }
                    _ => Err(too_slow(state.asks_musicbrainz)),
                }
            }
        }
    }

    fn join<F>(
        &self,
        question: Question,
        seen: Option<u32>,
        search: impl FnOnce(Progress) -> F,
    ) -> (watch::Receiver<State>, Asker)
    where
        F: Future<Output = Option<Found>> + Send + 'static,
    {
        let mut runs = lock(&self.runs);
        runs.retain(|_, run| match run.state.borrow().ended {
            Some(ended) => ended.elapsed() < KEPT,
            // One that broke down has nobody left who sends.
            None => run.state.has_changed().is_ok(),
        });
        // Whoever has a part goes on with the search it is from, also when that ended or the
        // catalog changed in between. Whoever has none does not take over an old failure.
        let run = match seen.unwrap_or(0) {
            0 => (runs.get(&question)).filter(|run| run.state.borrow().ended.is_none()),
            _ => runs.get(&question).or_else(|| {
                let mut others = runs.iter();
                let other = others.find(|(other, _)| other.ask == question.ask);
                other.map(|(_, run)| run)
            }),
        };
        if let Some(run) = run {
            return (run.state.clone(), Asker::of(run));
        }
        let (state, running) = watch::channel(State::default());
        let run = Run {
            state: running.clone(),
            askers: Arc::new(watch::Sender::new(0)),
        };
        let asker = Asker::of(&run);
        let search = search(Progress {
            question: question.clone(),
            state: state.clone(),
            askers: run.askers.clone(),
            runs: self.runs.clone(),
            turns: self.turns.clone(),
        });
        tokio::spawn(async move {
            if let Some(found) = search.await {
                state.send_modify(|state| {
                    state.found = Some(found);
                    state.ended = Some(Instant::now());
                });
            }
        });
        runs.insert(question, run);
        (running, asker)
    }
}

pub(super) fn too_slow(asked_musicbrainz: bool) -> Failure {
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

fn catalog_down(message: impl Into<String>) -> Failure {
    Failure::new(
        FailureCode::MetadataUnavailable,
        Stage::Metadata,
        RetryAdvice::SameSourceLater,
        message,
    )
}
