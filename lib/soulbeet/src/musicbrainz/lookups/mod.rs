//! What imports ask in place of MusicBrainz. Each import is a process of its own, so only here
//! their requests meet: they keep one pace with the server, wait together while MusicBrainz
//! refuses, and ask nothing twice.

use std::collections::{HashMap, VecDeque};
use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{header, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::Router;
use serde_json::json;
use tokio::sync::watch;
use tokio::time::{timeout, Instant};
use tracing::{error, info};
use url::form_urlencoded;

use crate::http::{mb_turns, MbTurns};
use crate::local_catalog::LocalCatalog;
use patient::{Patience, Patient, Refused};

mod from_catalog;
mod patient;
#[cfg(test)]
mod tests;

const ROOT: &str = "/ws/2/";
const LONGEST_TARGET: usize = 8 * 1024;
/// Questions that wait for MusicBrainz at once.
const MOST_RUNNING: usize = 64;
/// A question is answered with `STILL_ASKING` after this long. Well under the time after which a
/// silent import is ended (`RunLimits`), as the import says something each time.
const HOLD: Duration = Duration::from_secs(25);
/// The import asks again and gets the answer once it is there.
const STILL_ASKING: StatusCode = StatusCode::ACCEPTED;

/// The songs of an album ask for the same releases and artists.
const KEEP: Duration = Duration::from_secs(30 * 60);
const KEEP_BYTES: usize = 32 * 1024 * 1024;
const KEEP_BYTES_EACH: usize = 4 * 1024 * 1024;

/// Recordings of which a release is remembered, and how many for each.
const PLACED_RECORDINGS: usize = 5_000;
const PLACES_EACH: usize = 5;

/// The music catalog that is active right now. Asked for each question, as it can be replaced
/// while an import runs.
pub type CatalogNow =
    Box<dyn Fn() -> Option<Arc<dyn AsRef<LocalCatalog> + Send + Sync>> + Send + Sync>;

/// Starts to listen on this machine alone, on a port that is free.
pub fn start(catalog: CatalogNow) -> io::Result<SocketAddr> {
    let host = super::own_host();
    start_over(reqwest::Client::builder(), host.as_deref(), mb_turns(), catalog)
}

pub(super) fn start_over(
    http: reqwest::ClientBuilder,
    host: Option<&str>,
    turns: Arc<MbTurns>,
    catalog: CatalogNow,
) -> io::Result<SocketAddr> {
    let patient = Patient::new(http, host, turns, Patience::default());
    serve(Lookups::new(patient, catalog, HOLD))
}

fn serve(lookups: Lookups) -> io::Result<SocketAddr> {
    let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    listener.set_nonblocking(true)?;
    let address = listener.local_addr()?;
    let listener = tokio::net::TcpListener::from_std(listener)?;
    let app = Router::new().fallback(reply).with_state(Arc::new(lookups));
    tokio::spawn(async move {
        if let Err(e) = axum::serve(listener, app).await {
            error!("Imports ask MusicBrainz themselves from now on: {e}");
        }
    });
    Ok(address)
}

async fn reply(State(lookups): State<Arc<Lookups>>, method: Method, uri: Uri) -> Response {
    let answer = if method == Method::GET {
        let target = uri.path_and_query().map_or("", |target| target.as_str());
        lookups.answer(target).await
    } else {
        Answer::error(StatusCode::METHOD_NOT_ALLOWED, "only GET is answered")
    };
    let json = [(header::CONTENT_TYPE, "application/json")];
    (answer.status, json, answer.body).into_response()
}

#[derive(Debug, Clone, PartialEq)]
struct Answer {
    status: StatusCode,
    body: Bytes,
}

impl Answer {
    fn found(body: &serde_json::Value) -> Self {
        Self {
            status: StatusCode::OK,
            body: body.to_string().into(),
        }
    }

    fn error(status: StatusCode, why: &str) -> Self {
        Self {
            status,
            body: json!({ "error": why }).to_string().into(),
        }
    }
}

/// A question below `/ws/2/`.
#[derive(Debug, Clone, PartialEq)]
struct Question {
    /// The path with its query, as MusicBrainz is asked.
    target: String,
    entity: String,
    /// None for a search or a list.
    id: Option<String>,
    query: Option<String>,
    limit: Option<usize>,
    /// `catalog=no` in the query, for whom the answer of the music catalog did not fit.
    is_for_musicbrainz: bool,
}

impl Question {
    fn read(target: &str) -> Option<Self> {
        if target.len() > LONGEST_TARGET {
            return None;
        }
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let parts: Vec<&str> = path.strip_prefix(ROOT)?.split('/').collect();
        let is_plain = |part: &&str| {
            let mut letters = part.chars();
            !part.is_empty() && letters.all(|c| c.is_ascii_alphanumeric() || c == '-')
        };
        if !parts.iter().all(is_plain) {
            return None;
        }
        let (own, passed): (Vec<&str>, Vec<&str>) =
            (query.split('&').filter(|part| !part.is_empty())).partition(|p| *p == "catalog=no");
        let passed = passed.join("&");
        let params: HashMap<_, _> = form_urlencoded::parse(passed.as_bytes())
            .into_owned()
            .collect();
        Some(Self {
            entity: parts[0].to_string(),
            id: parts.get(1).map(|id| id.to_string()),
            query: params.get("query").cloned(),
            limit: params.get("limit").and_then(|limit| limit.parse().ok()),
            is_for_musicbrainz: !own.is_empty(),
            target: if passed.is_empty() {
                path.to_string()
            } else {
                format!("{path}?{passed}")
            },
        })
    }
}

/// Good answers, the oldest first.
#[derive(Default)]
struct Kept {
    answers: HashMap<String, Answer>,
    ages: VecDeque<(Instant, String)>,
    bytes: usize,
}

impl Kept {
    fn drop_oldest(&mut self) {
        let oldest = self.ages.pop_front();
        if let Some(gone) = oldest.and_then(|(_, target)| self.answers.remove(&target)) {
            self.bytes -= gone.body.len();
        }
    }

    fn get(&mut self, target: &str) -> Option<Answer> {
        while (self.ages.front()).is_some_and(|(since, _)| since.elapsed() >= KEEP) {
            self.drop_oldest();
        }
        self.answers.get(target).cloned()
    }

    fn put(&mut self, target: &str, answer: Answer) {
        let is_good = matches!(answer.status, StatusCode::OK | StatusCode::NOT_FOUND);
        let is_known = self.answers.contains_key(target);
        if !is_good || is_known || answer.body.len() > KEEP_BYTES_EACH {
            return;
        }
        self.bytes += answer.body.len();
        self.ages.push_back((Instant::now(), target.to_string()));
        self.answers.insert(target.to_string(), answer);
        while self.bytes > KEEP_BYTES {
            self.drop_oldest();
        }
    }
}

type Running = watch::Receiver<Option<Answer>>;

/// The releases a recording was found on, as the music catalog finds it only through one.
type Places = HashMap<String, Vec<String>>;

struct Lookups {
    patient: Patient,
    catalog: CatalogNow,
    hold: Duration,
    kept: Mutex<Kept>,
    running: Mutex<HashMap<String, Running>>,
    places: Mutex<Places>,
}

fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Lookups {
    fn new(patient: Patient, catalog: CatalogNow, hold: Duration) -> Self {
        Self {
            patient,
            catalog,
            hold,
            kept: Mutex::default(),
            running: Mutex::default(),
            places: Mutex::default(),
        }
    }

    async fn answer(self: &Arc<Self>, target: &str) -> Answer {
        let Some(question) = Question::read(target) else {
            return Answer::error(StatusCode::NOT_FOUND, "no such question");
        };
        if let Some(found) = self.found_in_catalog(&question).await {
            return found;
        }
        let still_asking = || Answer::error(STILL_ASKING, "MusicBrainz is still asked");
        let asked = timeout(self.hold, self.ask_once(question)).await;
        asked.unwrap_or_else(|_| still_asking())
    }

    /// Two who ask the same at once get the answer to one request. It goes on when they hang up.
    async fn ask_once(self: &Arc<Self>, question: Question) -> Answer {
        if let Some(kept) = lock(&self.kept).get(&question.target) {
            return kept;
        }
        let target = question.target.clone();
        let mut asked = {
            let mut running = lock(&self.running);
            match running.get(&target) {
                Some(asked) => asked.clone(),
                None if running.len() >= MOST_RUNNING => {
                    return Answer::error(StatusCode::SERVICE_UNAVAILABLE, "too many questions");
                }
                None => {
                    let (told, asked) = watch::channel(None);
                    running.insert(target.clone(), asked.clone());
                    let lookups = self.clone();
                    tokio::spawn(async move {
                        let _done = Done(&lookups.running, &question.target);
                        let answer = lookups.settle(&question).await;
                        let _ = told.send(Some(answer));
                    });
                    asked
                }
            }
        };
        let answer = asked.wait_for(Option::is_some).await;
        let answer = answer.ok().and_then(|answer| answer.clone());
        answer.unwrap_or_else(|| {
            Answer::error(StatusCode::SERVICE_UNAVAILABLE, "the question was dropped")
        })
    }

    async fn settle(&self, question: &Question) -> Answer {
        match self.patient.ask(&question.target).await {
            Ok(answer) => {
                if question.entity == "recording" && question.id.is_none() {
                    self.remember_places(from_catalog::places(&answer.body));
                }
                lock(&self.kept).put(&question.target, answer.clone());
                answer
            }
            Err(Refused(why)) => match self.known_to_catalog(question).await {
                Some(known) => known,
                None => Answer::error(StatusCode::SERVICE_UNAVAILABLE, &why),
            },
        }
    }

    fn remember_places(&self, found: Vec<(String, Vec<String>)>) {
        let mut places = lock(&self.places);
        if places.len() + found.len() > PLACED_RECORDINGS {
            places.clear();
        }
        for (recording, mut releases) in found {
            releases.truncate(PLACES_EACH);
            places.insert(recording, releases);
        }
    }

    /// The answer to a search when the music catalog holds what fits. A search for other names of
    /// a song goes to MusicBrainz: whoever asks for those found nothing under its own.
    async fn found_in_catalog(&self, question: &Question) -> Option<Answer> {
        let query = question.query.as_deref();
        let query = query.filter(|_| question.id.is_none() && !question.is_for_musicbrainz)?;
        let catalog = (self.catalog)()?;
        let catalog = catalog.as_ref().as_ref();
        let limit = question.limit.unwrap_or(25).clamp(1, 100);
        let found = match question.entity.as_str() {
            "recording" => from_catalog::songs(catalog, query, limit).await?,
            "release" => from_catalog::albums(catalog, query, limit).await?,
            _ => return None,
        };
        self.remember_places(from_catalog::places_in(&found));
        Some(Answer::found(&found))
    }

    async fn known_to_catalog(&self, question: &Question) -> Option<Answer> {
        let id = question.id.as_deref()?;
        let catalog = (self.catalog)()?;
        let catalog = catalog.as_ref().as_ref();
        let known = match question.entity.as_str() {
            "recording" => {
                let places = lock(&self.places).get(id).cloned()?;
                from_catalog::recording(catalog, id, &places).await?
            }
            "release" => from_catalog::release(catalog, id).await?,
            _ => return None,
        };
        info!(
            "MusicBrainz refused, {} {id} ({}) is tagged from the music catalog",
            question.entity,
            known["title"].as_str().unwrap_or_default()
        );
        Some(Answer::found(&known))
    }
}

/// Makes room for the same question again, whatever became of this one.
struct Done<'a>(&'a Mutex<HashMap<String, Running>>, &'a str);

impl Drop for Done<'_> {
    fn drop(&mut self) {
        lock(self.0).remove(self.1);
    }
}
