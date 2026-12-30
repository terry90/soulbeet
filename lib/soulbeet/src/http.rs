use std::path::Path;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use chrono::{DateTime, Utc};
use governor::clock::{Clock, DefaultClock};
use reqwest::Client;
use tokio::sync::{watch, Mutex};
use tokio::time::{sleep, timeout};
use tracing::info;

// --- Circuit Breaker ---

#[derive(Debug)]
struct CircuitBreakerState {
    failure_count: u64,
    last_failure_time: Option<DateTime<Utc>>,
}

#[derive(Debug)]
pub struct CircuitBreaker {
    state: Mutex<CircuitBreakerState>,
    failure_threshold: u64,
    reset_timeout: chrono::Duration,
}

impl CircuitBreaker {
    pub fn new(failure_threshold: u64, reset_timeout_secs: i64) -> Self {
        Self {
            state: Mutex::new(CircuitBreakerState {
                failure_count: 0,
                last_failure_time: None,
            }),
            failure_threshold,
            reset_timeout: chrono::Duration::seconds(reset_timeout_secs),
        }
    }

    pub async fn is_open(&self) -> bool {
        let mut state = self.state.lock().await;
        if state.failure_count < self.failure_threshold {
            return false;
        }
        if let Some(last_time) = state.last_failure_time {
            if Utc::now() - last_time > self.reset_timeout {
                state.failure_count = 0;
                state.last_failure_time = None;
                return false;
            }
        }
        true
    }

    pub async fn record_success(&self) {
        let mut state = self.state.lock().await;
        state.failure_count = 0;
    }

    pub async fn record_failure(&self) {
        let mut state = self.state.lock().await;
        state.failure_count += 1;
        state.last_failure_time = Some(Utc::now());
    }

    pub async fn failure_count(&self) -> u64 {
        self.state.lock().await.failure_count
    }
}

impl Default for CircuitBreaker {
    fn default() -> Self {
        Self::new(5, 60)
    }
}

// --- Docker URL resolution ---

/// Resolve localhost URLs to host.docker.internal when running inside Docker.
pub fn resolve_docker_url(url: &str) -> String {
    let mut resolved = url.to_string();
    if Path::new("/.dockerenv").exists() && resolved.contains("localhost") {
        resolved = resolved.replace("localhost", "host.docker.internal");
        info!("Docker detected, rewriting URL to {}", resolved);
    }
    resolved
}

/// Build a reqwest Client with standard timeouts.
pub fn build_client(user_agent: &str) -> Client {
    Client::builder()
        .user_agent(user_agent)
        .timeout(Duration::from_secs(15))
        .connect_timeout(Duration::from_secs(5))
        .pool_idle_timeout(Duration::from_secs(90))
        .build()
        .expect("failed to build HTTP client")
}

// --- MusicBrainz rate limit ---

/// The limiter every MusicBrainz request waits on right before it goes out.
/// The MusicBrainz client holds it too, so a 503 it sends again waits on it
/// like any other request.
pub type MbLimiter = governor::DefaultDirectRateLimiter;

// MusicBrainz: 1 req/sec (documented hard limit, 503 if exceeded)
const MB_INTERVAL: Duration = Duration::from_millis(1100);

/// The longest that one request of an import lets others go first.
const MB_STEPS_BACK: Duration = Duration::from_secs(10);

static MB_TURNS: LazyLock<Arc<MbTurns>> = LazyLock::new(|| Arc::new(MbTurns::every(MB_INTERVAL)));

/// Whose request goes to MusicBrainz next. What the server itself asks goes before what imports
/// ask, as somebody may be waiting for it.
pub struct MbTurns {
    limiter: Arc<MbLimiter>,
    /// How many questions of the server are not answered yet.
    asking: watch::Sender<usize>,
    /// Imports line up here, so the first to come is the first to go.
    line: Mutex<()>,
}

/// One question of the server, until it is dropped.
pub struct Asking<'a>(&'a watch::Sender<usize>);

impl Drop for Asking<'_> {
    fn drop(&mut self) {
        self.0.send_modify(|asking| *asking -= 1);
    }
}

impl MbTurns {
    pub(crate) fn every(interval: Duration) -> Self {
        let quota = governor::Quota::with_period(interval).expect("the interval is not zero");
        Self {
            limiter: Arc::new(governor::RateLimiter::direct(quota)),
            asking: watch::Sender::new(0),
            line: Mutex::new(()),
        }
    }

    pub fn ask(&self) -> Asking<'_> {
        self.asking.send_modify(|asking| *asking += 1);
        Asking(&self.asking)
    }

    /// Waits for the turn of a request that nobody looks at.
    pub async fn after_others(&self) {
        let _next = self.line.lock().await;
        let free = async {
            let mut asking = self.asking.subscribe();
            loop {
                // Fails only without a sender, which is held here.
                drop(asking.wait_for(|asking| *asking == 0).await);
                match self.limiter.check() {
                    Ok(()) => return,
                    Err(busy) => sleep(busy.wait_time_from(DefaultClock::default().now())).await,
                }
            }
        };
        if timeout(MB_STEPS_BACK, free).await.is_err() {
            self.limiter.until_ready().await;
        }
    }
}

pub fn mb_turns() -> Arc<MbTurns> {
    MB_TURNS.clone()
}

pub fn mb_limiter() -> Arc<MbLimiter> {
    MB_TURNS.limiter.clone()
}

pub async fn mb_rate_limit() {
    MB_TURNS.limiter.until_ready().await;
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    const INTERVAL: Duration = Duration::from_millis(50);

    #[tokio::test]
    async fn an_import_waits_until_the_server_has_its_answers() {
        let turns = Arc::new(MbTurns::every(INTERVAL));
        let asking = turns.ask();
        let import = tokio::spawn({
            let turns = turns.clone();
            async move { turns.after_others().await }
        });
        sleep(INTERVAL * 4).await;
        assert!(!import.is_finished());
        // Its turns were left to the one who asks.
        assert!(turns.limiter.check().is_ok());
        drop(asking);
        timeout(INTERVAL * 20, import).await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn requests_of_imports_keep_the_interval_too() {
        let turns = MbTurns::every(INTERVAL);
        let started = Instant::now();
        futures::future::join_all((0..4).map(|_| turns.after_others())).await;
        assert!(started.elapsed() >= INTERVAL * 3);
    }

    #[tokio::test(start_paused = true)]
    async fn an_import_gets_its_turn_when_the_server_never_stops_asking() {
        let turns = MbTurns::every(INTERVAL);
        let _asking = turns.ask();
        let waited = timeout(MB_STEPS_BACK * 2, turns.after_others()).await;
        assert!(waited.is_ok());
    }
}
