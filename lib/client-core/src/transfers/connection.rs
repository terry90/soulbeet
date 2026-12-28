//! The one connection a list of transfers comes over: who keeps it, how long it is trusted, and
//! what a list says of itself while there is none.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, SystemTime};

use futures::{SinkExt, StreamExt};
use shared::download::DownloadEvent;
use shared::freshness::Freshness;
use tokio::net::TcpStream;
use tokio::sync::{broadcast, oneshot, watch, RwLock};
use tokio::task::JoinHandle;
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::{HeaderName, HeaderValue};
use tokio_tungstenite::tungstenite::{Error as WsError, Message};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};
use url::Url;

use super::followed::{ask_after_each_list, Records};
use super::waiting::keep_waiting_list;
use super::{
    collect_newly_imported, hear, TransferEvent, TransferSnapshot, TransfersInner,
};
use crate::error::{CoreError, CoreResult};
use crate::models::SoulbeetAuth;
use crate::one_star::OneStarRule;

const INITIAL_RECONNECT_BACKOFF: Duration = Duration::from_secs(1);
const MAX_RECONNECT_BACKOFF: Duration = Duration::from_secs(30);
const HEALTHY_CONNECTION_RESET: Duration = Duration::from_secs(10);
const DIAL_TIMEOUT: Duration = Duration::from_secs(10);
const PING_INTERVAL: Duration = Duration::from_secs(25);
const WS_WRITE_TIMEOUT: Duration = Duration::from_secs(15);
/// How long a server may take to answer a ping, or anything else to come in its place.
const PING_ANSWER: Duration = Duration::from_secs(10);
/// No connection is quiet for longer: a server that is there answers every ping.
const QUIET: Duration = PING_INTERVAL.saturating_add(PING_ANSWER);
/// How often to look whether the device slept, and how much of its time tells that.
const LOOK: Duration = Duration::from_secs(2);
const SLEPT: Duration = Duration::from_secs(10);
const EVENT_BROADCAST_CAPACITY: usize = 256;

type TransfersWsStream = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// How long the first list may take on a connection that is open. A slow server gets more time
/// with every attempt.
fn first_list_wait(failures: u32) -> Duration {
    Duration::from_secs(15) * 2u32.pow(failures.min(3))
}

/// The attempts at a connection, counted.
#[derive(Clone, Copy, Default)]
struct Attempts {
    begun: u64,
    /// The last one that brought a list or failed.
    over: u64,
}

/// What tells whether the other end can still be there.
struct Line {
    heard: SystemTime,
    looked: (Instant, SystemTime),
    is_lost: bool,
}

impl Line {
    fn new() -> Self {
        Self {
            heard: wall_clock(),
            looked: (Instant::now(), wall_clock()),
            is_lost: false,
        }
    }

    fn is_lost(&mut self) -> bool {
        let now = (Instant::now(), wall_clock());
        let is_quiet = (now.1.duration_since(self.heard)).is_ok_and(|quiet| quiet > QUIET);
        self.is_lost |= is_quiet || has_slept(self.looked, now);
        self.looked = now;
        self.is_lost
    }
}

/// The list, and everyone who hears of it.
#[derive(Clone)]
pub(super) struct Feed {
    pub(super) inner: Arc<RwLock<TransfersInner>>,
    pub(super) snapshot_tx: watch::Sender<TransferSnapshot>,
    pub(super) events_tx: broadcast::Sender<TransferEvent>,
    /// Only the connection of the last one still changes the list.
    gen: Arc<AtomicU64>,
    started: Instant,
    /// Counts how often somebody wanted the list now.
    wanted: watch::Sender<u64>,
    attempts: watch::Sender<Attempts>,
    /// Counts the complete lists that came.
    pub(super) lists: watch::Sender<u64>,
    /// Counts how often somebody wanted to know which songs wait for a source.
    pub(super) waiting_wanted: watch::Sender<u64>,
    /// Set where the songs of an imported playlist have no list of their own.
    playlist_songs: Arc<AtomicBool>,
    line: Arc<StdMutex<Line>>,
    /// Learns whether a change of its setting would be heard of.
    pub(super) one_star: Arc<OneStarRule>,
}

impl Feed {
    pub(super) fn new() -> Self {
        Self {
            inner: Arc::default(),
            snapshot_tx: watch::channel(TransferSnapshot::default()).0,
            events_tx: broadcast::channel(EVENT_BROADCAST_CAPACITY).0,
            gen: Arc::default(),
            started: Instant::now(),
            wanted: watch::channel(0).0,
            attempts: watch::channel(Attempts::default()).0,
            lists: watch::channel(0).0,
            waiting_wanted: watch::channel(0).0,
            playlist_songs: Arc::default(),
            line: Arc::new(StdMutex::new(Line::new())),
            one_star: Arc::default(),
        }
    }

    pub(super) fn want_waiting(&self) {
        self.waiting_wanted.send_modify(|wanted| *wanted += 1);
    }

    pub(super) fn list_playlist_songs(&self) {
        self.playlist_songs.store(true, Ordering::Relaxed);
        self.want_waiting();
    }

    pub(super) fn lists_playlist_songs(&self) -> bool {
        self.playlist_songs.load(Ordering::Relaxed)
    }

    pub(super) fn now(&self) -> u64 {
        u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    pub(super) async fn snapshot(&self) -> TransferSnapshot {
        self.inner.write().await.snapshot(self.now())
    }

    /// Changes the list and tells everyone in the same order.
    pub(super) async fn change<T>(&self, change: impl FnOnce(&mut TransfersInner, u64) -> T) -> T {
        let mut inner = self.inner.write().await;
        self.changed(&mut inner, change)
    }

    /// None once a newer connection, or none at all, took the place of this one.
    pub(super) async fn change_as<T>(
        &self,
        gen: u64,
        change: impl FnOnce(&mut TransfersInner, u64) -> T,
    ) -> Option<T> {
        let mut inner = self.inner.write().await;
        (self.gen.load(Ordering::SeqCst) == gen).then(|| self.changed(&mut inner, change))
    }

    pub(super) async fn is_of(&self, account: &Option<SoulbeetAuth>) -> bool {
        let list = self.inner.read().await;
        list.account == *account && list.watch.at(self.now()) != Freshness::Off
    }

    /// Changes the list as a message of the connection `gen` says, and tells what is new in the
    /// library.
    pub(super) async fn hear_rows(&self, gen: u64, change: impl FnOnce(&mut TransfersInner)) {
        let hear = |inner: &mut TransfersInner, _| {
            change(inner);
            collect_newly_imported(inner)
        };
        for imported in self.change_as(gen, hear).await.unwrap_or_default() {
            let _ = self.events_tx.send(imported);
        }
    }

    /// Tells an event of the connection `gen` that changes nothing on the list.
    pub(super) fn pass_on(&self, gen: u64, event: TransferEvent) {
        if self.gen.load(Ordering::SeqCst) == gen {
            let _ = self.events_tx.send(event);
        }
    }

    fn changed<T>(
        &self,
        inner: &mut TransfersInner,
        change: impl FnOnce(&mut TransfersInner, u64) -> T,
    ) -> T {
        let now = self.now();
        let changed = change(inner, now);
        let _ = self.snapshot_tx.send(inner.snapshot(now));
        changed
    }

    fn attempt_begins(&self) {
        *self.line() = Line::new();
        self.attempts.send_modify(|attempts| attempts.begun += 1);
    }

    /// Tells everyone who waits for the attempt that runs.
    fn attempt_is_over(&self) {
        (self.attempts).send_modify(|attempts| attempts.over = attempts.begun);
    }

    /// Tells everyone who waits for any attempt that none follows.
    fn attempts_end(&self) {
        self.attempts.send_modify(|attempts| {
            attempts.begun += 1;
            attempts.over = attempts.begun;
        });
    }

    fn line(&self) -> std::sync::MutexGuard<'_, Line> {
        (self.line.lock()).unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Whether the list came over a connection that is still trusted.
    async fn is_up_to_date(&self) -> bool {
        let told = self.snapshot().await;
        told.connected && told.freshness.allows_changes() && !self.line().is_lost()
    }

    /// Tells when the list counts as late or as old, which no message does.
    async fn tell_time(&self) {
        let mut told = self.snapshot_tx.subscribe();
        loop {
            told.mark_unchanged();
            let left = {
                let inner = self.inner.read().await;
                inner.watch.changes_in(self.now())
            };
            let turn = async {
                match left {
                    Some(left) => tokio::time::sleep(Duration::from_millis(left)).await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                changed = told.changed() => {
                    if changed.is_err() {
                        return;
                    }
                }
                () = turn => self.change(|_, _| ()).await,
            }
        }
    }
}

/// Keeps one connection for one account, and starts over when that changes.
pub(super) struct Supervisor {
    task: StdMutex<Option<JoinHandle<()>>>,
}

impl Supervisor {
    pub(super) fn new() -> Self {
        Self {
            task: StdMutex::new(None),
        }
    }

    pub(super) fn is_running(&self) -> bool {
        self.task().as_ref().is_some_and(|task| !task.is_finished())
    }

    /// Resolves to how the first dial went. The attempts after a failed one go on by themselves,
    /// unless the server refused this account.
    pub(super) fn start(
        &self,
        feed: &Feed,
        ws_url: Url,
        records: Records,
    ) -> oneshot::Receiver<CoreResult<()>> {
        let (tell_first, first) = oneshot::channel();
        let mut task = self.task();
        let gen = feed.gen.fetch_add(1, Ordering::SeqCst) + 1;
        feed.one_star.lines_ended(gen);
        let feed = feed.clone();
        let next = tokio::spawn(async move {
            tokio::select! {
                () = supervise(&feed, gen, &ws_url, &records.auth, tell_first) => {}
                () = feed.tell_time() => {}
                () = ask_after_each_list(&feed, gen, &records) => {}
                () = keep_waiting_list(&feed, gen, &records.sources) => {}
            }
        });
        if let Some(last) = task.replace(next) {
            last.abort();
        }
        first
    }

    /// Ends the connection without waiting for a lock. Returns the turn that began, for a
    /// change of the list that leaves a newer connection alone.
    pub(super) fn abort(&self, feed: &Feed) -> u64 {
        let mut task = self.task();
        let gen = feed.gen.fetch_add(1, Ordering::SeqCst) + 1;
        feed.one_star.lines_ended(gen);
        if let Some(task) = task.take() {
            task.abort();
        }
        feed.attempts_end();
        gen
    }

    /// Asks for the list now. That ends the pause before the next attempt, or checks a connection
    /// that is open. There is never a second attempt beside one that runs: should that one fail,
    /// another follows at once. Resolves once the attempt that was asked for is over, to whether
    /// the list is up to date.
    pub(super) async fn retry_now(&self, feed: &Feed) -> bool {
        let mut attempts = feed.attempts.subscribe();
        let asked = *attempts.borrow_and_update();
        let is_up_to_date = feed.is_up_to_date().await;
        feed.wanted.send_modify(|wanted| *wanted += 1);
        if is_up_to_date || !self.is_running() {
            return is_up_to_date;
        }
        while attempts.changed().await.is_ok() {
            let over = attempts.borrow_and_update().over;
            if over > asked.over && feed.is_up_to_date().await {
                return true;
            }
            if over > asked.begun {
                break;
            }
        }
        false
    }

    fn task(&self) -> std::sync::MutexGuard<'_, Option<JoinHandle<()>>> {
        (self.task.lock()).unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl Drop for Supervisor {
    fn drop(&mut self) {
        if let Some(task) = self.task().take() {
            task.abort();
        }
    }
}

async fn supervise(
    feed: &Feed,
    gen: u64,
    ws_url: &Url,
    auth: &RwLock<Option<SoulbeetAuth>>,
    tell_first: oneshot::Sender<CoreResult<()>>,
) {
    let mut tell_first = Some(tell_first);
    let mut tell = move |dialed| {
        if let Some(tell) = tell_first.take() {
            let _ = tell.send(dialed);
        }
    };
    let mut backoff = INITIAL_RECONNECT_BACKOFF;
    let mut failures = 0;
    loop {
        // Whoever wants the list during this attempt gets another one.
        let mut wanted = feed.wanted.subscribe();
        feed.attempt_begins();
        let account = {
            let current = auth.read().await;
            let begins = |inner: &mut TransfersInner, now| inner.start(current.clone(), now);
            if feed.change_as(gen, begins).await.is_none() {
                return;
            }
            current.clone()
        };
        let mut was_healthy = false;
        match dial(ws_url, account.as_ref()).await {
            Ok(stream) => {
                if (feed.change_as(gen, |inner, _| inner.connected = true).await).is_none() {
                    return;
                }
                tell(Ok(()));
                let opened = Instant::now();
                let has_list = receive(stream, feed, gen, first_list_wait(failures)).await;
                was_healthy = has_list && opened.elapsed() >= HEALTHY_CONNECTION_RESET;
                failures = if has_list { 0 } else { failures + 1 };
            }
            Err(
                refused @ CoreError::ServerHttp {
                    status: 401 | 403, ..
                },
            ) => {
                // A renewal during the handshake already moved this list to its new token.
                let current = auth.read().await;
                if *current != account && feed.is_of(&current).await {
                    continue;
                }
                tracing::warn!("Transfers WS rejected with HTTP 401/403; stopping reconnect loop");
                tell(Err(refused));
                feed.change_as(gen, |inner, _| inner.refused()).await;
                feed.attempts_end();
                return;
            }
            Err(err) => {
                tracing::debug!("Transfers WS dial failed ({err})");
                tell(Err(err));
            }
        }
        feed.one_star.line_lost(gen);
        let gone = |inner: &mut TransfersInner, now| {
            inner.connected = false;
            inner.watch.gone(now);
        };
        if feed.change_as(gen, gone).await.is_none() {
            return;
        }
        feed.attempt_is_over();
        // Often back at once, before anybody has to hear of it.
        if !was_healthy && !feed.line().is_lost() {
            *feed.line() = Line::new();
            tokio::select! {
                () = tokio::time::sleep(backoff) => {
                    backoff = (backoff * 2).min(MAX_RECONNECT_BACKOFF);
                    continue;
                }
                _ = wanted.changed() => {}
                () = wakes(feed) => {}
            }
        }
        backoff = INITIAL_RECONNECT_BACKOFF;
    }
}

/// Resolves once the device woke from a sleep.
async fn wakes(feed: &Feed) {
    while !feed.line().is_lost() {
        tokio::time::sleep(LOOK).await;
    }
}

async fn dial(ws_url: &Url, auth: Option<&SoulbeetAuth>) -> CoreResult<TransfersWsStream> {
    let mut request = ws_url
        .as_str()
        .into_client_request()
        .map_err(|e| CoreError::WebSocket(e.to_string()))?;
    if let Some(auth) = auth {
        let (name, value) = auth.header_name_and_value();
        let header_name = HeaderName::from_bytes(name.as_bytes())
            .map_err(|e| CoreError::WebSocket(e.to_string()))?;
        let header_value =
            HeaderValue::from_str(&value).map_err(|e| CoreError::WebSocket(e.to_string()))?;
        request.headers_mut().insert(header_name, header_value);
    }

    crate::ensure_tls_provider();
    let (ws_stream, _) =
        tokio::time::timeout(DIAL_TIMEOUT, tokio_tungstenite::connect_async(request))
            .await
            .map_err(|_| {
                CoreError::WebSocket("transfers websocket handshake timed out".to_string())
            })?
            .map_err(|e| match e {
                WsError::Http(resp) => {
                    let status = resp.status().as_u16();
                    let body = resp
                        .into_body()
                        .map(|b| String::from_utf8_lossy(&b).into_owned())
                        .unwrap_or_default();
                    CoreError::ServerHttp { status, body }
                }
                other => CoreError::WebSocket(other.to_string()),
            })?;
    Ok(ws_stream)
}

/// Why an open connection has something to do.
enum Woke {
    Asks,
    Looks,
    Hears(Option<Result<Message, WsError>>),
}

/// Follows one connection to its end. Returns whether a complete list came over it.
async fn receive(stream: TransfersWsStream, feed: &Feed, gen: u64, first_wait: Duration) -> bool {
    let (mut sink, mut source) = stream.split();
    let mut has_list = false;
    let first_list = tokio::time::sleep(first_wait);
    tokio::pin!(first_list);
    let mut ping = tokio::time::interval_at(Instant::now() + PING_INTERVAL, PING_INTERVAL);
    let answer = tokio::time::sleep(PING_ANSWER);
    tokio::pin!(answer);
    let mut is_asked = false;
    let mut wanted = feed.wanted.subscribe();

    loop {
        let woke = tokio::select! {
            () = &mut first_list, if !has_list => {
                tracing::warn!("No list of transfers on an open connection; trying another one");
                return false;
            }
            () = &mut answer, if is_asked => {
                tracing::warn!("Transfers WS does not answer; closing half-open socket");
                return has_list;
            }
            _ = ping.tick() => Woke::Asks,
            _ = wanted.changed() => Woke::Asks,
            () = tokio::time::sleep(LOOK) => Woke::Looks,
            frame = source.next() => Woke::Hears(frame),
        };
        if feed.line().is_lost() {
            tracing::info!("The device slept, or its transfers WS was quiet for too long");
            return has_list;
        }
        let must_ask = match woke {
            Woke::Asks => true,
            Woke::Looks => false,
            Woke::Hears(frame) => {
                let Some(Ok(message)) = frame else {
                    return has_list;
                };
                feed.line().heard = wall_clock();
                feed.one_star.line_heard(gen);
                is_asked = false;
                let event = match &message {
                    Message::Close(_) => return has_list,
                    Message::Text(text) => serde_json::from_str::<DownloadEvent>(text),
                    Message::Binary(bytes) => serde_json::from_slice::<DownloadEvent>(bytes),
                    // Pings are answered below this.
                    _ => continue,
                };
                match event {
                    Ok(event) => {
                        let is_list = matches!(event, DownloadEvent::Snapshot(_));
                        hear(event, feed, gen).await;
                        if is_list {
                            has_list = true;
                            feed.attempt_is_over();
                            feed.lists.send_modify(|lists| *lists += 1);
                        }
                    }
                    Err(err) => tracing::warn!("Failed to decode a transfers WS frame: {err}"),
                }
                false
            }
        };
        if must_ask && !is_asked {
            let ask = sink.send(Message::Ping(Vec::new().into()));
            if !matches!(
                tokio::time::timeout(WS_WRITE_TIMEOUT, ask).await,
                Ok(Ok(()))
            ) {
                return has_list;
            }
            is_asked = true;
            answer.as_mut().reset(Instant::now() + PING_ANSWER);
        }
    }
}

#[cfg(not(test))]
fn wall_clock() -> SystemTime {
    SystemTime::now()
}

#[cfg(test)]
use tests::wall_clock;

/// Whether the device slept in between: its clock went on, and nothing else did.
fn has_slept(before: (Instant, SystemTime), now: (Instant, SystemTime)) -> bool {
    let awake = now.0.saturating_duration_since(before.0);
    (now.1.duration_since(before.1)).is_ok_and(|passed| passed >= awake + SLEPT)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::collections::HashMap;
    use std::net::SocketAddr;
    use std::sync::atomic::{AtomicU16, AtomicUsize};

    use axum::body::Body;
    use axum::extract::ws::{Message as Frame, WebSocket, WebSocketUpgrade};
    use axum::http::StatusCode;
    use axum::response::IntoResponse;
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use serde_json::{json, Value};
    use shared::download::{
        AcquireAndPlayEvent, AcquireAndPlayStage, DownloadProgress, DownloadState, IndexState,
        LibraryCheck,
    };
    use shared::events::DomainRevisions;
    use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};
    use tokio::sync::mpsc;

    use super::*;
    use crate::transfers::tests::missed_row;
    use crate::transfers::{FollowedRequest, TransfersClient};

    thread_local! {
        /// By how much the clock went on while the device of this test slept.
        static SLEPT_FOR: Cell<Duration> = const { Cell::new(Duration::ZERO) };
    }

    pub(super) fn wall_clock() -> SystemTime {
        SystemTime::now() + SLEPT_FOR.get()
    }

    fn sleep_for(time: Duration) {
        SLEPT_FOR.set(SLEPT_FOR.get() + time);
    }

    /// Answers nothing, and keeps the one that asks waiting.
    const HANGS: u16 = 100;
    const DELAYED_401: u16 = 101;

    /// How the server answers when it is asked for a job.
    #[derive(Clone, Copy)]
    enum Answer {
        Says(&'static str),
        GoesOnAs(&'static str),
        Refuses(u16),
        /// The line breaks in the middle of it.
        BreaksOff,
        Hangs,
    }

    /// A server that hands every socket it accepts to the test, and does nothing with it.
    struct Server {
        addr: SocketAddr,
        sockets: mpsc::UnboundedReceiver<WebSocket>,
        accepted: mpsc::UnboundedSender<WebSocket>,
        dials: Arc<AtomicUsize>,
        refuses: Arc<AtomicU16>,
        refusal: Arc<tokio::sync::Barrier>,
        /// The jobs that were asked for, and what it says of them. The state of any other job is
        /// its name.
        asked: watch::Sender<Vec<String>>,
        answers: Arc<StdMutex<HashMap<&'static str, Answer>>>,
        running: JoinHandle<()>,
    }

    impl Server {
        async fn new() -> Self {
            let (accepted, sockets) = mpsc::unbounded_channel();
            let mut server = Self {
                addr: "127.0.0.1:0".parse().unwrap(),
                sockets,
                accepted,
                dials: Arc::default(),
                refuses: Arc::default(),
                refusal: Arc::new(tokio::sync::Barrier::new(2)),
                asked: watch::Sender::default(),
                answers: Arc::default(),
                running: tokio::spawn(async {}),
            };
            server.start().await;
            server
        }

        async fn start(&mut self) {
            let (accepted, dials, refuses) = (
                self.accepted.clone(),
                self.dials.clone(),
                self.refuses.clone(),
            );
            let refusal = self.refusal.clone();
            let updates = move |ws: WebSocketUpgrade| async move {
                dials.fetch_add(1, Ordering::SeqCst);
                match StatusCode::from_u16(refuses.load(Ordering::SeqCst)) {
                    Ok(code) if code == HANGS => std::future::pending().await,
                    Ok(code) if code == DELAYED_401 => {
                        refusal.wait().await;
                        refusal.wait().await;
                        StatusCode::UNAUTHORIZED.into_response()
                    }
                    Ok(refused) => refused.into_response(),
                    Err(_) => ws.on_upgrade(|socket| async move {
                        let _ = accepted.send(socket);
                    }),
                }
            };
            let (asked, answers) = (self.asked.clone(), self.answers.clone());
            let recorded = move |Json(body): Json<Value>| async move {
                let job = body["job_id"].as_str().unwrap().to_string();
                let answer = answers.lock().unwrap().get(job.as_str()).copied();
                asked.send_modify(|asked| asked.push(job.clone()));
                let state = match answer {
                    None => job.as_str(),
                    Some(Answer::Says(state)) => state,
                    Some(Answer::GoesOnAs(next)) => {
                        let job = json!({ "job_id": job, "state": "failed", "continued_by": next });
                        return Json(job).into_response();
                    }
                    Some(Answer::Refuses(code)) => {
                        return StatusCode::from_u16(code).unwrap().into_response();
                    }
                    Some(Answer::BreaksOff) => {
                        let cut = [Ok("{"), Err(std::io::Error::other("the line broke"))];
                        return Body::from_stream(futures::stream::iter(cut)).into_response();
                    }
                    Some(Answer::Hangs) => std::future::pending().await,
                };
                Json(json!({ "job_id": job, "state": state })).into_response()
            };
            let app = Router::new()
                .route("/api/downloads/updates", get(updates))
                .route("/api/downloads/diagnostics", post(recorded));
            let listener = tokio::net::TcpListener::bind(self.addr).await.unwrap();
            self.addr = listener.local_addr().unwrap();
            self.running = tokio::spawn(async move {
                let _ = axum::serve(listener, app).await;
            });
        }

        fn stop(&self) {
            self.running.abort();
        }

        fn dials(&self) -> usize {
            self.dials.load(Ordering::SeqCst)
        }

        fn answers(&self, job: &'static str, answer: Answer) {
            self.answers.lock().unwrap().insert(job, answer);
        }

        /// Waits until `job` was asked for.
        async fn is_asked_for(&self, job: &str) {
            let mut asked = self.asked.subscribe();
            let asked = asked.wait_for(|asked| asked.iter().any(|known| known == job));
            let asked = tokio::time::timeout(Duration::from_secs(5), asked);
            asked.await.expect("nobody asked").unwrap();
        }

        /// The jobs that were asked for since the last time.
        fn take_asked(&self) -> Vec<String> {
            self.asked.send_replace(Vec::new())
        }

        async fn socket(&mut self) -> WebSocket {
            let next = tokio::time::timeout(Duration::from_secs(8), self.sockets.recv());
            next.await.expect("no attempt came").unwrap()
        }
    }

    async fn say(socket: &mut WebSocket, event: DownloadEvent) {
        let frame = serde_json::to_string(&event).unwrap();
        let _ = socket.send(Frame::Text(frame.into())).await;
    }

    fn row(item: &str, percent: f64) -> DownloadProgress {
        let row = DownloadProgress::queued(item.into(), "peer".into(), item.into(), 1000);
        DownloadProgress {
            percent,
            ..row.with_state(DownloadState::InProgress)
        }
    }

    fn list(rows: &[(&str, f64)]) -> DownloadEvent {
        DownloadEvent::Snapshot(
            rows.iter()
                .map(|(item, percent)| row(item, *percent))
                .collect(),
        )
    }

    fn hello() -> DownloadEvent {
        DownloadEvent::Hello {
            build_id: "build".into(),
            server_epoch: "epoch".into(),
            revisions: DomainRevisions::default(),
            checks_library: true,
        }
    }

    fn signed_in(token: &str) -> Option<SoulbeetAuth> {
        Some(SoulbeetAuth::Bearer(token.into()))
    }

    fn client_of(server: &Server) -> Arc<TransfersClient> {
        Arc::new(TransfersClient::new(
            crate::test_http_client(),
            Some(format!("http://{}", server.addr)),
            Arc::new(RwLock::new(signed_in("first"))),
        ))
    }

    /// Waits until everyone was told of `freshness`, and returns the list as it was told.
    async fn becomes(client: &TransfersClient, freshness: Freshness) -> Vec<(String, u32)> {
        let mut told = client.subscribe_snapshot();
        let told = told.wait_for(|told| told.freshness == freshness);
        let told = tokio::time::timeout(Duration::from_secs(8), told);
        let told = told.await.unwrap_or_else(|_| panic!("never {freshness:?}"));
        let told = told.unwrap().clone();
        rows_of(&told)
    }

    fn rows_of(told: &TransferSnapshot) -> Vec<(String, u32)> {
        let mut rows: Vec<_> = (told.items.iter())
            .map(|item| (item.item.clone(), item.progress as u32))
            .collect();
        rows.sort();
        rows
    }

    /// Moves the clock on, with nothing else in between.
    async fn pass(time: Duration) {
        tokio::time::pause();
        tokio::time::advance(time).await;
        tokio::time::resume();
    }

    /// Moves the clock on over a connection that stays open: the server answers every ping.
    async fn pass_connected(socket: &mut WebSocket, time: Duration) {
        pass(time).await;
        let answers = async { while socket.recv().await.is_some() {} };
        let _ = tokio::time::timeout(Duration::from_millis(100), answers).await;
    }

    #[tokio::test]
    async fn the_last_list_stays_and_counts_as_old_until_a_whole_one_comes() {
        let mut server = Server::new().await;
        let client = client_of(&server);
        client.connect().await.unwrap();
        let mut socket = server.socket().await;
        say(&mut socket, hello()).await;
        say(&mut socket, DownloadEvent::Progress(Vec::new())).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        let known = client.snapshot().await;
        assert!(known.connected);
        assert_eq!(known.freshness, Freshness::Asking, "no list came yet");

        say(&mut socket, list(&[("a.flac", 41.0), ("b.flac", 10.0)])).await;
        let old = [("a.flac".to_string(), 41), ("b.flac".to_string(), 10)];
        assert_eq!(becomes(&client, Freshness::Live).await, old);

        drop(socket);
        tokio::time::sleep(Duration::from_millis(300)).await;
        let known = client.snapshot().await;
        assert!(!known.connected);
        assert_eq!(
            known.freshness,
            Freshness::Live,
            "nobody notices a short gap"
        );
        assert_eq!(known.lists, 1);
        assert_eq!(becomes(&client, Freshness::Stale).await, old);

        let mut socket = server.socket().await;
        say(&mut socket, hello()).await;
        say(&mut socket, DownloadEvent::Progress(Vec::new())).await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        let known = client.snapshot().await;
        assert!(known.connected);
        assert_eq!(known.freshness, Freshness::Stale, "a greeting is no list");
        assert_eq!(rows_of(&known), old);

        say(&mut socket, list(&[("a.flac", 77.0)])).await;
        let new = becomes(&client, Freshness::Live).await;
        assert_eq!(new, [("a.flac".to_string(), 77)]);
        assert_eq!(client.snapshot().await.lists, 2);
    }

    #[tokio::test]
    async fn a_press_ends_the_pause_and_a_second_one_starts_nothing() {
        let mut server = Server::new().await;
        let client = client_of(&server);
        client.connect().await.unwrap();
        let mut socket = server.socket().await;
        say(&mut socket, list(&[("a.flac", 41.0)])).await;
        becomes(&client, Freshness::Live).await;

        server.stop();
        drop(socket);
        // The second attempt fails, and the pause after it is longer.
        becomes(&client, Freshness::Stale).await;
        let failed = client.retry_now().await;
        assert!(!failed, "the server is still stopped");
        server.start().await;
        let before = server.dials();
        let presses: Vec<_> = (0..4)
            .map(|_| {
                let client = client.clone();
                tokio::spawn(async move { client.retry_now().await })
            })
            .collect();
        let pressed = Instant::now();
        let mut socket = server.socket().await;
        assert!(pressed.elapsed() < Duration::from_millis(900), "no pause");
        assert!(!client.snapshot().await.freshness.allows_changes());
        // One more while the list is on its way.
        let late = tokio::spawn({
            let client = client.clone();
            async move { client.retry_now().await }
        });
        tokio::time::sleep(Duration::from_millis(100)).await;
        say(&mut socket, list(&[("a.flac", 77.0)])).await;
        for press in presses.into_iter().chain([late]) {
            assert!(press.await.unwrap(), "every press ends with the new list");
        }
        // What opens a page or wakes a phone asks to connect once more.
        client.connect().await.unwrap();
        tokio::time::sleep(Duration::from_millis(1500)).await;
        assert_eq!(server.dials(), before + 1);
    }

    #[tokio::test]
    async fn a_connection_that_brings_no_list_or_answers_nothing_is_given_up() {
        let mut server = Server::new().await;
        let client = client_of(&server);
        client.connect().await.unwrap();
        let silent = server.socket().await;
        pass(Duration::from_secs(6)).await;
        becomes(&client, Freshness::Unanswered).await;
        pass(first_list_wait(0)).await;
        let mut socket = server.socket().await;
        say(&mut socket, list(&[("a.flac", 41.0)])).await;
        becomes(&client, Freshness::Live).await;
        drop(silent);

        // The other end is gone without a word, as after a sleep or a change of network.
        assert!(client.retry_now().await, "the list is up to date so far");
        tokio::time::sleep(Duration::from_millis(100)).await;
        pass(PING_ANSWER).await;
        let mut next = server.socket().await;
        say(&mut next, list(&[("a.flac", 77.0)])).await;
        let mut told = client.subscribe_snapshot();
        let told = told.wait_for(|told| rows_of(told) == [("a.flac".to_string(), 77)]);
        let told = tokio::time::timeout(Duration::from_secs(5), told).await;
        assert!(told.unwrap().unwrap().freshness.allows_changes());
        drop(socket);
    }

    /// Fails when anybody is told that the list is old.
    fn stays_live(client: &TransfersClient) -> JoinHandle<()> {
        let mut told = client.subscribe_snapshot();
        tokio::spawn(async move {
            let old = told.wait_for(|told| told.freshness != Freshness::Live);
            panic!("told {:?}", old.await.unwrap().freshness);
        })
    }

    #[tokio::test]
    async fn after_a_sleep_a_new_connection_is_asked_for_at_once() {
        let mut server = Server::new().await;
        let client = client_of(&server);
        client.connect().await.unwrap();
        let mut asleep = Vec::new();
        for (percent, is_frozen) in [(41.0, false), (52.0, true)] {
            let mut socket = server.socket().await;
            say(&mut socket, list(&[("a.flac", percent)])).await;
            becomes(&client, Freshness::Live).await;
            let watched = stays_live(&client);
            // Its other end says nothing any more, and never closed it.
            asleep.push(socket);
            sleep_for(Duration::from_secs(3_600));
            if is_frozen {
                // As on systems whose every clock goes on, or when only the app stood still.
                pass(PING_INTERVAL + PING_ANSWER).await;
            }
            let woke = Instant::now();
            let mut socket = server.socket().await;
            assert!(woke.elapsed() < Duration::from_millis(2_500), "at once");
            say(&mut socket, list(&[("a.flac", percent + 1.0)])).await;
            let new = [("a.flac".to_string(), percent as u32 + 1)];
            let mut told = client.subscribe_snapshot();
            let told = told.wait_for(|told| rows_of(told) == new);
            tokio::time::timeout(Duration::from_secs(2), told)
                .await
                .expect("the new list")
                .unwrap();
            assert!(!watched.is_finished(), "nobody has to hear of it");
            watched.abort();
            drop(socket);
        }

        // Without an answer, the list from before the sleep is an old one.
        let mut socket = server.socket().await;
        say(&mut socket, list(&[("a.flac", 60.0)])).await;
        becomes(&client, Freshness::Live).await;
        server.refuses.store(HANGS, Ordering::SeqCst);
        sleep_for(Duration::from_secs(3_600));
        let woke = Instant::now();
        becomes(&client, Freshness::Stale).await;
        assert!(woke.elapsed() < Duration::from_millis(3_500));
    }

    #[tokio::test]
    async fn a_list_from_before_a_sleep_is_not_called_up_to_date() {
        let mut server = Server::new().await;
        let client = client_of(&server);
        client.connect().await.unwrap();
        let mut asleep = server.socket().await;
        say(&mut asleep, list(&[("a.flac", 41.0)])).await;
        becomes(&client, Freshness::Live).await;
        assert!(client.retry_now().await, "nothing is wrong with it");

        sleep_for(Duration::from_secs(40));
        // The app is opened again.
        let opened = tokio::spawn({
            let client = client.clone();
            async move { client.connect().await }
        });
        let woke = Instant::now();
        let mut socket = server.socket().await;
        assert!(woke.elapsed() < Duration::from_millis(500), "at once");
        assert!(!opened.is_finished(), "no list came yet");
        say(&mut socket, list(&[("a.flac", 77.0)])).await;
        opened.await.unwrap().unwrap();
        let new = [("a.flac".to_string(), 77)];
        assert_eq!(rows_of(&client.snapshot().await), new);
    }

    #[tokio::test]
    async fn a_press_during_an_attempt_that_fails_is_followed_by_one_more_at_once() {
        let mut server = Server::new().await;
        let client = client_of(&server);
        client.connect().await.unwrap();
        let mut socket = server.socket().await;
        say(&mut socket, list(&[("a.flac", 41.0)])).await;
        becomes(&client, Freshness::Live).await;
        // Some attempts fail, so that the pauses grow, and the last one hangs.
        server.refuses.store(503, Ordering::SeqCst);
        drop(socket);
        becomes(&client, Freshness::Stale).await;
        for _ in 0..4 {
            assert!(!client.retry_now().await);
        }
        server.refuses.store(HANGS, Ordering::SeqCst);
        let hangs = tokio::spawn({
            let client = client.clone();
            async move { client.retry_now().await }
        });
        tokio::time::sleep(Duration::from_millis(200)).await;
        let dials = server.dials();

        // The phone found another network.
        server.refuses.store(0, Ordering::SeqCst);
        let pressed = tokio::spawn({
            let client = client.clone();
            async move { client.retry_now().await }
        });
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(server.dials(), dials, "there is never a second one");
        pass(DIAL_TIMEOUT).await;
        let failed = Instant::now();
        let mut socket = server.socket().await;
        assert!(failed.elapsed() < Duration::from_millis(500), "no pause");
        assert!(!hangs.await.unwrap());
        assert!(!pressed.is_finished(), "its own attempt runs");
        say(&mut socket, list(&[("a.flac", 77.0)])).await;
        assert!(pressed.await.unwrap());
        assert_eq!(server.dials(), dials + 1);
    }

    fn request(job: &str) -> FollowedRequest {
        FollowedRequest {
            request_id: format!("request of {job}"),
            job_id: job.into(),
            artist: "Artist".into(),
            title: job.into(),
        }
    }

    /// The next news, as what it says of which song.
    async fn told(news: &mut broadcast::Receiver<TransferEvent>) -> (String, &'static str) {
        let next = tokio::time::timeout(Duration::from_secs(5), news.recv());
        let news = match next.await.expect("news").unwrap() {
            TransferEvent::AcquireAndPlay(news) => news,
            TransferEvent::Unconfirmed(request) => return (request.title, "not known"),
            TransferEvent::RevisionsSync { .. } => return ("hello".into(), "hello"),
            TransferEvent::Imported { title, .. } => return (title, "new on the list"),
            other => panic!("{other:?}"),
        };
        let says = match news.stage {
            AcquireAndPlayStage::Ready {
                navidrome_song_id: None,
                ..
            } => "in the library",
            AcquireAndPlayStage::Ready { .. } => "plays",
            AcquireAndPlayStage::Failed { .. } => "failed",
            AcquireAndPlayStage::NeedsManualChoice { .. } => "needs a source",
            AcquireAndPlayStage::Acquiring { .. } => "goes on",
            stage => panic!("{stage:?}"),
        };
        (news.title, says)
    }

    fn news_of(request: &FollowedRequest, stage: AcquireAndPlayStage) -> DownloadEvent {
        DownloadEvent::AcquireAndPlay(AcquireAndPlayEvent {
            request_id: request.request_id.clone(),
            artist: request.artist.clone(),
            title: request.title.clone(),
            recording_mbid: None,
            stage,
        })
    }

    #[tokio::test]
    async fn the_end_of_a_song_that_was_missed_is_told_after_the_next_list() {
        let mut server = Server::new().await;
        let client = client_of(&server);
        server.answers("nobody knows", Answer::Refuses(404));
        let ends = [
            ("done", "in the library"),
            ("failed", "failed"),
            ("needs_source_choice", "needs a source"),
            ("nobody knows", "not known"),
            ("of a newer server", "not known"),
        ];
        // The connection can be asked for because of the first song.
        client.follow(request(ends[0].0)).await;
        client.connect().await.unwrap();
        for (job, _) in &ends[1..] {
            client.follow(request(job)).await;
        }
        for job in ["searching", "downloading", "heard"] {
            client.follow(request(job)).await;
        }
        // Songs are asked for one after the other, so its end says that nothing else was.
        client.follow(request("cancelled")).await;
        let mut news = client.subscribe_events();
        let mut socket = server.socket().await;
        let ready = AcquireAndPlayStage::Ready {
            navidrome_song_id: Some("song".into()),
            codec: None,
            is_lossy: false,
            already_owned: false,
            backend_id: None,
        };
        say(&mut socket, news_of(&request("heard"), ready)).await;
        assert_eq!(told(&mut news).await, ("heard".into(), "plays"));
        let moving = DownloadProgress {
            job_id: Some("downloading".into()),
            ..row("d.flac", 10.0)
        };
        say(&mut socket, DownloadEvent::Snapshot(vec![moving.clone()])).await;

        for (job, end) in ends.into_iter().chain([("cancelled", "failed")]) {
            assert_eq!(told(&mut news).await, (job.into(), end));
        }
        let mut asked: Vec<_> = ends.iter().map(|(job, _)| *job).collect();
        asked.extend(["searching", "cancelled"]);
        assert_eq!(
            server.take_asked(),
            asked,
            "not what is listed or was heard"
        );
        let rows = rows_of(&client.snapshot().await);
        assert!(rows.contains(&("Artist - done".into(), 100)), "{rows:?}");

        // Only what nobody could say is asked for once more, and what still goes on. It goes on
        // after all, which is said once.
        let goes_on = Answer::Says("downloading");
        let rounds = [
            (Answer::Refuses(500), Some("not known")),
            (goes_on, Some("goes on")),
            (goes_on, None),
        ];
        for (round, (answer, says)) in rounds.into_iter().enumerate() {
            server.answers("nobody knows", answer);
            let last = FollowedRequest {
                request_id: format!("last of round {round}"),
                ..request("cancelled")
            };
            client.follow(last).await;
            say(&mut socket, DownloadEvent::Snapshot(vec![moving.clone()])).await;
            if let Some(says) = says {
                assert_eq!(told(&mut news).await, ("nobody knows".into(), says));
            }
            let newer = "of a newer server";
            assert_eq!(told(&mut news).await, (newer.into(), "not known"));
            assert_eq!(told(&mut news).await, ("cancelled".into(), "failed"));
            let asked = ["nobody knows", newer, "searching", "cancelled"];
            assert_eq!(server.take_asked(), asked);
        }
    }

    #[tokio::test]
    async fn nothing_is_said_of_a_song_before_a_new_connection_brought_its_list() {
        let mut server = Server::new().await;
        let client = client_of(&server);
        client.connect().await.unwrap();
        let mut news = client.subscribe_events();
        client.follow(request("searching")).await;
        let mut socket = server.socket().await;
        say(&mut socket, list(&[])).await;
        server.is_asked_for("searching").await;
        server.take_asked();

        // Nothing can be asked for while the line is broken.
        server.answers("searching", Answer::BreaksOff);
        drop(socket);
        let mut socket = server.socket().await;
        say(&mut socket, hello()).await;
        assert_eq!(told(&mut news).await.1, "hello");
        assert_eq!(server.take_asked(), [""; 0], "there is no list yet");

        // It breaks again during the question.
        for breaks in [
            Answer::BreaksOff,
            Answer::Hangs,
            Answer::Refuses(502),
            Answer::Refuses(524),
        ] {
            server.answers("searching", breaks);
            say(&mut socket, list(&[])).await;
            server.is_asked_for("searching").await;
            drop(socket);
            // The pauses between the attempts get longer.
            tokio::spawn({
                let client = client.clone();
                async move { client.retry_now().await }
            });
            socket = server.socket().await;
            say(&mut socket, hello()).await;
            assert_eq!(told(&mut news).await.1, "hello");
            assert_eq!(server.take_asked(), ["searching"], "once for each list");
        }

        server.answers("searching", Answer::Says("done"));
        say(&mut socket, list(&[])).await;
        let end = ("searching".to_string(), "in the library");
        assert_eq!(told(&mut news).await, end);
    }

    #[tokio::test]
    async fn a_question_without_an_answer_is_asked_again_over_the_same_connection() {
        let mut server = Server::new().await;
        let client = client_of(&server);
        client.connect().await.unwrap();
        let mut news = client.subscribe_events();
        let mut socket = server.socket().await;
        // They are asked for one after the other, so the last end that is told says that the
        // answers before it were read.
        let songs = ["done", "seen", "needs_source_choice", "failed", "cancelled"];
        for job in songs {
            client.follow(request(job)).await;
        }
        for job in &songs[..4] {
            server.answers(job, Answer::Refuses(502));
        }
        say(&mut socket, list(&[])).await;
        assert_eq!(told(&mut news).await, ("cancelled".into(), "failed"));
        assert_eq!(server.take_asked(), songs);

        // One of them moves after all, so its own news will tell.
        let seen = DownloadProgress {
            job_id: Some("seen".into()),
            ..row("s.flac", 10.0)
        };
        say(&mut socket, DownloadEvent::Progress(vec![seen])).await;
        server.answers("failed", Answer::Says("failed"));
        pass_connected(&mut socket, Duration::from_secs(4)).await;
        assert_eq!(server.take_asked(), [""; 0], "after 4 s");
        pass_connected(&mut socket, Duration::from_secs(1)).await;
        assert_eq!(told(&mut news).await, ("failed".into(), "failed"));
        let asked = ["done", "needs_source_choice", "failed"];
        assert_eq!(server.take_asked(), asked, "after 5 s");

        for job in &asked[..2] {
            server.answers(job, Answer::Says(job));
        }
        pass_connected(&mut socket, Duration::from_secs(29)).await;
        assert_eq!(server.take_asked(), [""; 0], "after 29 s more");
        pass_connected(&mut socket, Duration::from_secs(1)).await;
        let of_choice = ("needs_source_choice".to_string(), "needs a source");
        assert_eq!(told(&mut news).await, of_choice);
        assert_eq!(server.take_asked(), asked[..2], "after 30 s more");
        assert!(news.try_recv().is_err(), "its own news may still come");
        pass_connected(&mut socket, Duration::from_secs(3)).await;
        assert_eq!(told(&mut news).await, ("done".into(), "in the library"));

        pass_connected(&mut socket, Duration::from_secs(60)).await;
        assert_eq!(server.take_asked(), [""; 0], "every song is answered");
        assert_eq!(server.dials(), 1);
    }

    #[tokio::test]
    async fn a_song_is_played_by_its_own_news_that_comes_after_the_answer() {
        let mut server = Server::new().await;
        let client = client_of(&server);
        client.connect().await.unwrap();
        let mut news = client.subscribe_events();
        let mut socket = server.socket().await;
        client.follow(request("done")).await;
        client.follow(request("failed")).await;
        server.answers("done", Answer::Refuses(502));
        say(&mut socket, list(&[])).await;
        assert_eq!(told(&mut news).await, ("failed".into(), "failed"));
        server.take_asked();

        server.answers("done", Answer::Says("done"));
        pass_connected(&mut socket, Duration::from_secs(5)).await;
        server.is_asked_for("done").await;
        assert!(news.try_recv().is_err());
        let ready = AcquireAndPlayStage::Ready {
            navidrome_song_id: Some("song".into()),
            codec: None,
            is_lossy: false,
            already_owned: false,
            backend_id: None,
        };
        say(&mut socket, news_of(&request("done"), ready)).await;
        assert_eq!(told(&mut news).await, ("done".into(), "plays"));
        pass_connected(&mut socket, Duration::from_secs(3)).await;
        say(&mut socket, hello()).await;
        assert_eq!(told(&mut news).await.1, "hello", "it is told once");
    }

    #[tokio::test]
    async fn a_new_list_waits_for_no_question_that_is_asked_again() {
        let mut server = Server::new().await;
        let client = client_of(&server);
        client.connect().await.unwrap();
        let mut news = client.subscribe_events();
        let mut socket = server.socket().await;
        client.follow(request("searching")).await;
        client.follow(request("cancelled")).await;
        server.answers("searching", Answer::Refuses(502));
        say(&mut socket, list(&[])).await;
        assert_eq!(told(&mut news).await, ("cancelled".into(), "failed"));
        server.take_asked();

        client.follow(request("done")).await;
        say(&mut socket, list(&[])).await;
        assert_eq!(told(&mut news).await, ("done".into(), "in the library"));
        assert_eq!(server.take_asked(), ["searching", "done"]);
    }

    #[tokio::test]
    async fn a_song_that_went_on_under_another_job_ended_as_that_one_did() {
        let mut server = Server::new().await;
        let client = client_of(&server);
        server.answers("first", Answer::GoesOnAs("done"));
        client.connect().await.unwrap();
        client.follow(request("first")).await;
        let mut news = client.subscribe_events();
        let mut socket = server.socket().await;
        let of_done = DownloadProgress {
            job_id: Some("done".into()),
            index: Some(IndexState::Listed),
            ..row("d.flac", 100.0).with_state(DownloadState::Imported)
        };
        say(&mut socket, DownloadEvent::Snapshot(vec![of_done])).await;
        assert_eq!(told(&mut news).await, ("d".into(), "new on the list"));
        assert_eq!(told(&mut news).await, ("first".into(), "in the library"));
        assert_eq!(server.take_asked(), ["first", "done"]);
        let rows = rows_of(&client.snapshot().await);
        assert_eq!(rows, [("d.flac".to_string(), 100)], "one row for it");
    }

    #[tokio::test]
    async fn a_song_that_goes_on_under_another_job_is_told_with_that_one_and_followed_there() {
        let mut server = Server::new().await;
        let client = client_of(&server);
        server.answers("first", Answer::GoesOnAs("downloading"));
        client.connect().await.unwrap();
        client.follow(request("first")).await;
        let mut news = client.subscribe_events();
        let mut socket = server.socket().await;
        say(&mut socket, list(&[])).await;
        let next = tokio::time::timeout(Duration::from_secs(5), news.recv());
        match next.await.expect("news").unwrap() {
            TransferEvent::AcquireAndPlay(AcquireAndPlayEvent {
                stage: AcquireAndPlayStage::Acquiring { job_id, .. },
                ..
            }) => assert_eq!(job_id.as_deref(), Some("downloading")),
            other => panic!("{other:?}"),
        }
        assert_eq!(server.take_asked(), ["first", "downloading"]);

        // Songs are asked for one after the other, so the end of this one says that nothing else was.
        client.follow(request("cancelled")).await;
        let moving = DownloadProgress {
            job_id: Some("downloading".into()),
            ..row("d.flac", 10.0)
        };
        say(&mut socket, DownloadEvent::Snapshot(vec![moving])).await;
        assert_eq!(told(&mut news).await, ("cancelled".into(), "failed"));
        assert_eq!(server.take_asked(), ["cancelled"], "it is in sight under that job");
    }

    #[tokio::test]
    async fn a_failure_that_came_before_its_request_was_followed_is_told_once() {
        let mut server = Server::new().await;
        let client = client_of(&server);
        client.connect().await.unwrap();
        let mut news = client.subscribe_events();
        let mut socket = server.socket().await;
        let failure = Failure::new(
            FailureCode::SearchNoResults,
            Stage::SourceSearch,
            RetryAdvice::SameSourceLater,
            "",
        );
        let failed = AcquireAndPlayStage::Failed { failure };
        say(&mut socket, news_of(&request("failed"), failed)).await;
        assert_eq!(told(&mut news).await, ("failed".into(), "failed"));
        client.follow(request("failed")).await;
        client.follow(request("done")).await;
        say(&mut socket, list(&[])).await;
        assert_eq!(told(&mut news).await, ("done".into(), "in the library"));
        assert_eq!(server.take_asked(), ["done"]);
    }

    #[tokio::test]
    async fn the_songs_of_another_account_are_not_asked_for() {
        let mut server = Server::new().await;
        let client = client_of(&server);
        client.connect().await.unwrap();
        client.follow(request("done")).await;
        let _first = server.socket().await;
        *client.soulbeet_auth.write().await = signed_in("second");
        client.account_changed().await;
        let mut second = server.socket().await;
        client.follow(request("failed")).await;
        let mut news = client.subscribe_events();
        say(&mut second, list(&[])).await;
        assert_eq!(told(&mut news).await, ("failed".into(), "failed"));
        assert_eq!(server.take_asked(), ["failed"]);
    }

    /// Ends the connection, and refuses the account when it dials again.
    async fn is_refused(server: &Server, client: &TransfersClient, socket: WebSocket) {
        server.refuses.store(401, Ordering::SeqCst);
        drop(socket);
        client.retry_now().await;
        assert_eq!(becomes(client, Freshness::Off).await, []);
        server.refuses.store(0, Ordering::SeqCst);
    }

    #[tokio::test]
    async fn the_songs_of_an_account_are_still_asked_for_after_it_was_refused() {
        let mut server = Server::new().await;
        let client = client_of(&server);
        client.connect().await.unwrap();
        let mut news = client.subscribe_events();
        let mut socket = server.socket().await;
        say(&mut socket, list(&[("a.flac", 41.0)])).await;
        becomes(&client, Freshness::Live).await;
        client.follow(request("done")).await;
        is_refused(&server, &client, socket).await;
        client.connect().await.unwrap();
        let mut socket = server.socket().await;
        say(&mut socket, list(&[])).await;
        assert_eq!(told(&mut news).await, ("done".into(), "in the library"));
        assert_eq!(server.take_asked(), ["done"]);

        // Another account asks for its own songs only.
        client.follow(request("failed")).await;
        is_refused(&server, &client, socket).await;
        *client.soulbeet_auth.write().await = signed_in("second");
        client.connect().await.unwrap();
        client.follow(request("cancelled")).await;
        let mut socket = server.socket().await;
        say(&mut socket, list(&[])).await;
        assert_eq!(told(&mut news).await, ("cancelled".into(), "failed"));
        assert_eq!(server.take_asked(), ["cancelled"]);
    }

    #[tokio::test]
    async fn renewal_during_reconnect_keeps_the_list_and_retries_a_late_refusal() {
        let mut server = Server::new().await;
        let client = client_of(&server);
        client.connect().await.unwrap();
        let mut socket = server.socket().await;
        say(&mut socket, list(&[("song.flac", 41.0)])).await;
        let songs = becomes(&client, Freshness::Live).await;

        server.refuses.store(DELAYED_401, Ordering::SeqCst);
        drop(socket);
        tokio::time::timeout(Duration::from_secs(8), server.refusal.wait())
            .await
            .unwrap();
        {
            let mut auth = client.soulbeet_auth.write().await;
            client
                .renew_auth(&mut auth, SoulbeetAuth::Bearer("renewed".into()))
                .await;
        }
        server.refuses.store(0, Ordering::SeqCst);
        server.refusal.wait().await;
        let _renewed = server.socket().await;
        assert_eq!(rows_of(&client.snapshot().await), songs);
    }

    #[tokio::test]
    async fn the_next_account_never_sees_the_list_of_the_last_one() {
        let mut server = Server::new().await;
        let client = client_of(&server);
        client.connect().await.unwrap();
        let mut first = server.socket().await;
        say(&mut first, list(&[("private.flac", 41.0)])).await;
        becomes(&client, Freshness::Live).await;

        *client.soulbeet_auth.write().await = signed_in("second");
        client.account_changed().await;
        assert_eq!(becomes(&client, Freshness::Asking).await, []);
        let mut second = server.socket().await;
        say(&mut first, list(&[("private.flac", 43.0)])).await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(rows_of(&client.snapshot().await), []);
        say(&mut second, list(&[("own.flac", 5.0)])).await;
        let own = becomes(&client, Freshness::Live).await;
        assert_eq!(own, [("own.flac".to_string(), 5)]);

        *client.soulbeet_auth.write().await = None;
        client.account_changed().await;
        assert_eq!(becomes(&client, Freshness::Off).await, []);
        let dials = server.dials();
        assert!(!client.retry_now().await);
        tokio::time::sleep(Duration::from_millis(1500)).await;
        assert_eq!(
            server.dials(),
            dials,
            "nobody asks for a signed out account"
        );
    }

    #[tokio::test]
    async fn a_missed_song_stays_until_another_account_or_the_end_of_its_session() {
        let mut server = Server::new().await;
        let client = client_of(&server);
        let names = |rows: Vec<(String, u32)>| -> Vec<String> {
            rows.into_iter().map(|(name, _)| name).collect()
        };
        let missed = missed_row("missed.flac", LibraryCheck::Missed { at: Some(3) });
        let both = || DownloadEvent::Snapshot(vec![missed.clone(), row("moves.flac", 41.0)]);
        client.connect().await.unwrap();
        let mut socket = server.socket().await;
        say(&mut socket, both()).await;
        assert_eq!(becomes(&client, Freshness::Live).await.len(), 2);

        // The server lists only what is not over.
        drop(socket);
        becomes(&client, Freshness::Stale).await;
        let mut socket = server.socket().await;
        say(&mut socket, list(&[])).await;
        assert_eq!(names(becomes(&client, Freshness::Live).await), ["missed.flac"]);

        let moves = DownloadEvent::Progress(vec![row("moves.flac", 41.0)]);
        hear(moves, &client.feed, client.feed.gen.load(Ordering::SeqCst)).await;
        let away = client.abort_sync();
        client.finish_offline_disconnect(away).await;
        let nothing = TransferSnapshot {
            freshness: Freshness::Off,
            ..TransferSnapshot::default()
        };
        assert_eq!(client.snapshot().await, nothing);
        // The list is opened and closed, and a request ends that was sent before.
        client.forget_looks().await;
        client.update_rows(|_| ()).await;
        assert_eq!(*client.subscribe_snapshot().borrow(), nothing);
        client.connect().await.unwrap();
        assert_eq!(names(becomes(&client, Freshness::Asking).await), ["missed.flac"]);
        let mut socket = server.socket().await;
        say(&mut socket, list(&[])).await;
        assert_eq!(names(becomes(&client, Freshness::Live).await), ["missed.flac"]);

        *client.soulbeet_auth.write().await = signed_in("second");
        client.connect().await.unwrap();
        assert_eq!(becomes(&client, Freshness::Asking).await, []);
        let mut socket = server.socket().await;
        say(&mut socket, both()).await;
        assert_eq!(becomes(&client, Freshness::Live).await.len(), 2);
        client.disconnect().await;
        client.connect().await.unwrap();
        let mut socket = server.socket().await;
        say(&mut socket, list(&[])).await;
        assert_eq!(becomes(&client, Freshness::Live).await, []);
    }

    #[tokio::test]
    async fn a_refused_account_is_not_asked_for_again_and_a_broken_server_is() {
        let mut server = Server::new().await;
        let client = client_of(&server);
        client.connect().await.unwrap();
        let mut socket = server.socket().await;
        say(&mut socket, list(&[("a.flac", 41.0)])).await;
        becomes(&client, Freshness::Live).await;

        server.refuses.store(503, Ordering::SeqCst);
        drop(socket);
        assert_eq!(becomes(&client, Freshness::Stale).await.len(), 1);
        assert!(!client.retry_now().await);
        assert_eq!(client.snapshot().await.freshness, Freshness::Stale);

        server.refuses.store(401, Ordering::SeqCst);
        client.retry_now().await;
        assert_eq!(becomes(&client, Freshness::Off).await, []);
        let dials = server.dials();
        assert!(!client.retry_now().await);
        tokio::time::sleep(Duration::from_millis(1500)).await;
        assert_eq!(server.dials(), dials);
        let refused = client.connect().await;
        assert!(matches!(
            refused,
            Err(CoreError::ServerHttp { status: 401, .. })
        ));
    }

    #[tokio::test]
    async fn nothing_of_a_connection_that_ended_is_passed_on() {
        let feed = Feed::new();
        let mut events = feed.events_tx.subscribe();
        let ended = feed.gen.fetch_add(1, Ordering::SeqCst);
        hear(hello(), &feed, ended).await;
        assert!(events.try_recv().is_err());
        hear(hello(), &feed, ended + 1).await;
        assert!(events.try_recv().is_ok());
    }

    #[test]
    fn a_device_slept_when_only_its_clock_went_on() {
        let (awake, clock) = (Instant::now(), SystemTime::now());
        let after = |awake_for, passed| {
            let now = (
                awake + Duration::from_secs(awake_for),
                clock + Duration::from_secs(passed),
            );
            has_slept((awake, clock), now)
        };
        assert!(!after(10, 10));
        assert!(!after(60, 60), "a busy device is not a sleeping one");
        assert!(after(10, 600));
        let set_back = (awake, clock - Duration::from_secs(600));
        assert!(!has_slept((awake, clock), set_back));
    }
}
