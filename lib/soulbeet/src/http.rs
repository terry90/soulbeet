use std::future::Future;
use std::path::Path;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use chrono::{DateTime, Utc};
use governor::clock::{Clock, DefaultClock};
use reqwest::header::{HeaderMap, RETRY_AFTER};
use reqwest::{Response, StatusCode};
use tokio::sync::{watch, Mutex};
use tokio::time::{sleep, sleep_until, timeout, Instant};
use tracing::{debug, info};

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

// --- MusicBrainz rate limit ---

/// The limiter every MusicBrainz request waits on right before it goes out.
/// The MusicBrainz client holds it too, so a 503 it sends again waits on it
/// like any other request.
pub type MbLimiter = governor::DefaultDirectRateLimiter;

// MusicBrainz: 1 req/sec (documented hard limit, 503 if exceeded)
const MB_INTERVAL: Duration = Duration::from_millis(1100);

/// The longest that one request of an import lets others go first.
const MB_STEPS_BACK: Duration = Duration::from_secs(5);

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

/// MusicBrainz lets everybody in again every 2 s. While it is busy, that is used up after 0.3 s.
const MB_CYCLE: Duration = Duration::from_secs(2);
/// Tries at so many places of the cycle are less than 0.3 s apart in it, so one of them gets in.
const MB_PLACES: usize = 7;
const MB_STEP: Duration = Duration::from_nanos(MB_CYCLE.as_nanos() as u64 / MB_PLACES as u64);
/// From one try to the next. With five, a question that follows an answered one gets in with its
/// third try, with four only with its last.
const MB_STEPS_APART: u128 = 5;
/// After the pause that a mirror asks for, as musicbrainz_rs waits.
const MIRROR_PAUSE: Duration = Duration::from_secs(1);

/// How often one question is asked while MusicBrainz refuses it.
pub const MB_TRIES: u32 = 10;
/// The same for searches and pages, which outlast 20 s in which it lets nobody in.
pub(crate) const MB_LONG_TRIES: u32 = 15;

/// When to ask again while MusicBrainz refuses: each time at another place of its cycle.
#[derive(Default)]
pub(crate) struct MbSteps {
    first: Option<Instant>,
    tried: [bool; MB_PLACES],
}

impl MbSteps {
    /// The moment for the next try after the one sent at `sent`, not before `over`.
    pub(crate) fn next(&mut self, sent: Instant, over: Instant) -> Instant {
        let place = |step: u128| (step % MB_PLACES as u128) as usize;
        let step = MB_STEP.as_nanos();
        let mut first = *self.first.get_or_insert(sent);
        let since_first = |at: Instant| at.duration_since(first).as_nanos();
        // The nearest one, as a try may have waited for its turn.
        let last = (since_first(sent) + step / 2) / step;
        let mut next = since_first(over).div_ceil(step).max(last + MB_STEPS_APART);
        self.tried[place(last)] = true;
        if self.tried == [true; MB_PLACES] {
            // The open moment is shorter than a step, so it is looked for in between.
            first += MB_STEP / 2;
            *self = Self {
                first: Some(first),
                ..Self::default()
            };
        }
        while self.tried[place(next)] {
            next += 1;
        }
        first + Duration::from_nanos((next * step) as u64)
    }
}

/// What MusicBrainz answers, asked again while it refuses (503), `tries` times at most. `turn`
/// waits until a request may go out. A mirror has no such cycle.
pub async fn ask_musicbrainz<T, S, E>(
    is_official: bool,
    tries: u32,
    turn: impl Fn() -> T,
    send: impl Fn() -> S,
) -> Result<Response, E>
where
    T: Future<Output = ()>,
    S: Future<Output = Result<Response, E>>,
{
    let mut steps = MbSteps::default();
    let mut tried = 0;
    loop {
        turn().await;
        let sent = Instant::now();
        let answer = send().await?;
        tried += 1;
        if answer.status() != StatusCode::SERVICE_UNAVAILABLE || tried >= tries {
            return Ok(answer);
        }
        let over = Instant::now() + asked_pause(answer.headers());
        drop(answer);
        debug!("MusicBrainz refused try {tried} of {tries}");
        let next = match is_official {
            true => steps.next(sent, over),
            false => over + MIRROR_PAUSE,
        };
        sleep_until(next).await;
    }
}

/// What `Retry-After` says, zero when it names no number of seconds.
pub(crate) fn asked_pause(headers: &HeaderMap) -> Duration {
    let seconds = headers.get(RETRY_AFTER).and_then(|v| v.to_str().ok());
    let seconds = seconds.and_then(|v| v.trim().parse::<u32>().ok());
    Duration::from_secs(seconds.unwrap_or(0).into())
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use itertools::Itertools;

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

    /// A MusicBrainz that lets requests through only in the first `open` of every 2 s, asked by
    /// the clock of tokio.
    struct Busy {
        open: Duration,
        /// How long its answers take, one after the other.
        takes: Vec<u64>,
        retry_after: Option<&'static str>,
        is_official: bool,
    }

    /// Each try: when it was sent, after the first moment that was open, and when it was answered.
    type Tries = Vec<(Duration, Duration)>;

    const OPEN: Duration = Duration::from_millis(300);

    impl Busy {
        fn answering_in(takes: &[u64]) -> Self {
            Self {
                open: OPEN,
                takes: takes.to_vec(),
                retry_after: Some("1"),
                is_official: true,
            }
        }

        /// Asked for the first time `phase` ms after an open moment began.
        async fn asked_at(&self, phase: u64) -> (bool, Tries) {
            self.asked_from(phase, MB_TRIES, 0).await
        }

        /// The same, `limit` times at most, while nobody gets in for the first `closed` ms.
        async fn asked_from(&self, phase: u64, limit: u32, closed: u128) -> (bool, Tries) {
            let began = tokio::time::Instant::now();
            let tries = std::sync::Mutex::new(Tries::new());
            sleep(Duration::from_millis(phase)).await;
            let send = || async {
                let sent = began.elapsed();
                let nth = tries.lock().unwrap().len();
                sleep(Duration::from_millis(self.takes[nth % self.takes.len()])).await;
                tries.lock().unwrap().push((sent, began.elapsed()));
                let sent_ms = sent.as_millis();
                let is_open = sent_ms >= closed && sent_ms % 2000 < self.open.as_millis();
                let mut answer = axum::http::Response::builder().status(match is_open {
                    true => 200,
                    false => 503,
                });
                if let Some(pause) = self.retry_after {
                    answer = answer.header("Retry-After", pause);
                }
                Ok::<_, ()>(answer.body("").unwrap().into())
            };
            let answer = ask_musicbrainz(self.is_official, limit, || async {}, send).await;
            (answer.unwrap().status() == 200, tries.into_inner().unwrap())
        }
    }

    fn seconds(of: &Tries) -> f64 {
        (of[of.len() - 1].1 - of[0].0).as_secs_f64()
    }

    const UNEVEN: [u64; 7] = [40, 900, 130, 2700, 0, 460, 1500];

    #[tokio::test(start_paused = true)]
    async fn a_busy_musicbrainz_lets_a_question_through_whenever_it_is_first_asked() {
        for takes in [&[20][..], &[100], &[400], &UNEVEN] {
            let busy = Busy::answering_in(takes);
            let mut missed = Vec::new();
            for phase in (0..2000).step_by(10) {
                let (is_answered, tries) = busy.asked_at(phase).await;
                let is_late = takes.len() == 1 && seconds(&tries) > 9.0;
                if !is_answered || tries.len() > 7 || is_late {
                    missed.push((phase, is_answered, tries.len()));
                }
            }
            assert!(missed.is_empty(), "answers in {takes:?} ms: {missed:?}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_search_outlasts_twenty_seconds_in_which_musicbrainz_lets_nobody_in() {
        let open_after = Busy {
            open: MB_CYCLE,
            ..Busy::answering_in(&[100])
        };
        for phase in (0..2000).step_by(100) {
            let closed = u128::from(phase) + 20_000;
            let (is_answered, tries) = open_after.asked_from(phase, MB_LONG_TRIES, closed).await;
            assert!(
                is_answered && seconds(&tries) < 21.0,
                "{phase} ms: {tries:?}"
            );
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_question_right_after_an_answered_one_takes_musicbrainz_three_tries() {
        for answered in (50..300).step_by(10) {
            let next = answered + MB_INTERVAL.as_millis() as u64;
            let (is_answered, tries) = Busy::answering_in(&[100]).asked_at(next).await;
            assert!(is_answered && tries.len() <= 3, "{answered} ms: {tries:?}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn musicbrainz_gets_its_pause_and_is_given_up_no_later_than_by_musicbrainz_rs() {
        let pauses = [
            None,
            Some("soon"),
            Some("-1"),
            Some("0"),
            Some("1"),
            Some("3"),
            Some("60"),
        ];
        for (retry_after, is_official) in pauses.into_iter().cartesian_product([true, false]) {
            let busy = Busy {
                open: Duration::ZERO,
                retry_after,
                is_official,
                ..Busy::answering_in(&UNEVEN)
            };
            let (is_answered, tries) = busy.asked_at(0).await;
            assert!(!is_answered);
            assert_eq!(tries.len(), MB_TRIES as usize);
            let pause = retry_after.and_then(|pause| pause.parse::<u32>().ok());
            let pause = Duration::from_secs(pause.unwrap_or(0).into());
            for pair in tries.windows(2) {
                let ((sent, answered), (next, _)) = (pair[0], pair[1]);
                assert!(next >= answered + pause, "{retry_after:?}: {tries:?}");
                assert!(
                    next >= sent + Duration::from_secs(1),
                    "{retry_after:?}: {tries:?}"
                );
                let since_over = next - (answered + pause);
                // A sleep ends up to 1 ms late.
                let is_a_second = since_over.as_millis().abs_diff(1000) <= 1;
                assert!(is_official || is_a_second, "{retry_after:?}: {tries:?}");
            }
            // It sleeps a second more than it was told after each try, the last one included.
            let given_up: Duration = (tries.iter())
                .map(|(sent, answered)| *answered - *sent + pause + Duration::from_secs(1))
                .sum();
            assert!(
                tries[tries.len() - 1].1 <= given_up,
                "{retry_after:?}: {tries:?}"
            );
        }
    }

    #[test]
    fn no_pause_that_musicbrainz_could_ask_for_is_too_long() {
        let sent = tokio::time::Instant::now();
        for value in [
            "4294967295",
            "18446744073709551616",
            "Thu, 31 Dec 2026 09:30:00 GMT",
        ] {
            let headers = HeaderMap::from_iter([(RETRY_AFTER, value.parse().unwrap())]);
            let over = sent + asked_pause(&headers);
            assert!(MbSteps::default().next(sent, over) >= over, "{value}");
        }
    }
}
