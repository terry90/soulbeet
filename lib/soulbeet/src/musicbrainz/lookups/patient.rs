//! Asks MusicBrainz until it answers. It refuses everybody at times, so one refusal says nothing
//! about the next try.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use axum::body::Bytes;
use musicbrainz_rs::{ApiRequest, MusicBrainzClient};
use reqwest::redirect::Policy;
use reqwest::StatusCode;
use tokio::time::{sleep_until, Instant};
use tracing::{debug, warn};

use super::super::{client_over, request};
use super::Answer;
use crate::http::{asked_pause, MbSteps, MbTurns};

/// The largest answer that is read. A release of hundreds of songs has a few MB.
const MOST_BYTES: usize = 32 * 1024 * 1024;
/// Whatever `Retry-After` says.
const LONGEST_PAUSE: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy)]
pub struct Patience {
    /// How long a question is asked again after it was refused first.
    pub refused: Duration,
    /// The same once a question was given up, until MusicBrainz answers one.
    pub given_up: Duration,
    /// The pause after a refusal, longer with each in a row up to three times this.
    pub pause: Duration,
}

impl Default for Patience {
    fn default() -> Self {
        Self {
            refused: Duration::from_secs(3 * 60),
            given_up: Duration::from_secs(3),
            pause: Duration::from_secs(1),
        }
    }
}

/// MusicBrainz did not answer to the end of the patience.
#[derive(Debug, Clone, PartialEq)]
pub struct Refused(pub String);

struct Refusal {
    why: String,
    pause: Duration,
}

struct Weather {
    refused_in_a_row: u32,
    steps: MbSteps,
    next: Instant,
    has_given_up: bool,
}

pub struct Patient {
    /// Without a limiter of its own, as `turn` waits for each request.
    client: MusicBrainzClient,
    turns: Arc<MbTurns>,
    patience: Patience,
    weather: Mutex<Weather>,
}

impl Patient {
    /// Asks `host` as `client_over` does.
    pub fn new(
        http: reqwest::ClientBuilder,
        host: Option<&str>,
        turns: Arc<MbTurns>,
        patience: Patience,
    ) -> Self {
        let same_host = Policy::custom(|attempt| {
            let is_same = (attempt.previous().first())
                .is_some_and(|first| first.host_str() == attempt.url().host_str());
            if is_same && attempt.previous().len() < 5 {
                attempt.follow()
            } else {
                attempt.stop()
            }
        });
        let mut client = client_over(http.redirect(same_host), host);
        client.drop_ratelimit();
        Self {
            client,
            turns,
            patience,
            weather: Mutex::new(Weather {
                refused_in_a_row: 0,
                steps: MbSteps::default(),
                next: Instant::now(),
                has_given_up: false,
            }),
        }
    }

    fn weather(&self) -> std::sync::MutexGuard<'_, Weather> {
        self.weather.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `target` is a path with its query.
    pub async fn ask(&self, target: &str) -> Result<Answer, Refused> {
        let mut first_refused = None;
        loop {
            self.turn().await;
            let sent = Instant::now();
            let refusal = match self.send(target).await {
                Ok(answer) => {
                    let mut weather = self.weather();
                    weather.refused_in_a_row = 0;
                    weather.steps = MbSteps::default();
                    weather.has_given_up = false;
                    return Ok(answer);
                }
                Err(refusal) => refusal,
            };
            debug!("MusicBrainz did not answer {target}: {}", refusal.why);
            let since = *first_refused.get_or_insert_with(Instant::now);
            let mut weather = self.weather();
            weather.refused_in_a_row += 1;
            let pause = self.patience.pause * weather.refused_in_a_row.min(3);
            let over = Instant::now() + refusal.pause.max(pause).min(LONGEST_PAUSE);
            weather.next = match request::is_official(&self.client.musicbrainz_domain) {
                true => weather.steps.next(sent, over),
                false => over,
            };
            let patience = if weather.has_given_up {
                self.patience.given_up
            } else {
                self.patience.refused
            };
            if since.elapsed() >= patience {
                weather.has_given_up = true;
                warn!("MusicBrainz did not answer an import: {}", refusal.why);
                return Err(Refused(refusal.why));
            }
        }
    }

    /// Until the last refusal is over, which is meant for every question.
    async fn turn(&self) {
        loop {
            let next = self.weather().next;
            if next <= Instant::now() {
                break;
            }
            sleep_until(next).await;
        }
        self.turns.after_others().await;
    }

    async fn send(&self, target: &str) -> Result<Answer, Refusal> {
        let unanswered = |e: reqwest::Error| Refusal {
            why: e.without_url().to_string(),
            pause: Duration::ZERO,
        };
        let address = format!("http://{}{target}", self.client.musicbrainz_domain);
        let sent = request::send(&self.client, ApiRequest::new(address)).await;
        let mut response = sent.map_err(unanswered)?;
        let status = response.status();
        if status == StatusCode::TOO_MANY_REQUESTS || status.is_server_error() {
            return Err(Refusal {
                why: format!("HTTP {status}"),
                pause: asked_pause(response.headers()),
            });
        }
        let mut body = Vec::new();
        while let Some(part) = response.chunk().await.map_err(unanswered)? {
            if body.len() + part.len() > MOST_BYTES {
                return Ok(Answer::error(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "the answer of MusicBrainz is too large",
                ));
            }
            body.extend_from_slice(&part);
        }
        // Such as the page of a proxy that is in the way.
        let is_json = body.iter().find(|byte| !byte.is_ascii_whitespace()) == Some(&b'{');
        if status.is_success() && !is_json {
            return Err(Refusal {
                why: "an answer that is no JSON".into(),
                pause: Duration::ZERO,
            });
        }
        let body = Bytes::from(body);
        Ok(Answer { status, body })
    }
}
