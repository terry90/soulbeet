//! The one connection a list of transfers comes over: who keeps it, how long it is trusted, and
//! what a list says of itself while there is none.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, SystemTime};

use futures::{SinkExt, StreamExt};
use shared::download::DownloadEvent;
use tokio::net::TcpStream;
use tokio::sync::{broadcast, oneshot, watch, Notify, RwLock};
use tokio::task::JoinHandle;
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::{HeaderName, HeaderValue};
use tokio_tungstenite::tungstenite::{Error as WsError, Message};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};
use url::Url;

use super::{
    build_snapshot, collect_newly_imported, hear, TransferEvent, TransferSnapshot, TransfersInner,
};
use crate::error::{CoreError, CoreResult};
use crate::models::SoulbeetAuth;

const INITIAL_RECONNECT_BACKOFF: Duration = Duration::from_secs(1);
const MAX_RECONNECT_BACKOFF: Duration = Duration::from_secs(30);
const HEALTHY_CONNECTION_RESET: Duration = Duration::from_secs(10);
const DIAL_TIMEOUT: Duration = Duration::from_secs(10);
const PING_INTERVAL: Duration = Duration::from_secs(25);
const WS_WRITE_TIMEOUT: Duration = Duration::from_secs(15);
/// How long a server may take to answer a ping, or anything else to come in its place.
const PING_ANSWER: Duration = Duration::from_secs(10);
/// How often to look whether the device slept, and how much of its time tells that.
const SLEEP_CHECK: Duration = Duration::from_secs(10);
const SLEPT: Duration = Duration::from_secs(20);
const EVENT_BROADCAST_CAPACITY: usize = 256;

type TransfersWsStream = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// How long the first list may take on a connection that is open. A slow server gets more time
/// with every attempt.
fn first_list_wait(failures: u32) -> Duration {
    Duration::from_secs(15) * 2u32.pow(failures.min(3))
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
    /// Somebody wants the list now.
    pressed: Arc<Notify>,
    /// Counts the attempts that are over.
    attempts: watch::Sender<u64>,
}

impl Feed {
    pub(super) fn new() -> Self {
        Self {
            inner: Arc::default(),
            snapshot_tx: watch::channel(TransferSnapshot::default()).0,
            events_tx: broadcast::channel(EVENT_BROADCAST_CAPACITY).0,
            gen: Arc::default(),
            started: Instant::now(),
            pressed: Arc::default(),
            attempts: watch::channel(0).0,
        }
    }

    fn now(&self) -> u64 {
        u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    pub(super) async fn snapshot(&self) -> TransferSnapshot {
        build_snapshot(&*self.inner.read().await, self.now())
    }

    /// Changes the list and tells everyone in the same order.
    pub(super) async fn change<T>(&self, change: impl FnOnce(&mut TransfersInner, u64) -> T) -> T {
        let mut inner = self.inner.write().await;
        self.changed(&mut inner, change)
    }

    /// None once a newer connection, or none at all, took the place of this one.
    async fn change_as<T>(
        &self,
        gen: u64,
        change: impl FnOnce(&mut TransfersInner, u64) -> T,
    ) -> Option<T> {
        let mut inner = self.inner.write().await;
        (self.gen.load(Ordering::SeqCst) == gen).then(|| self.changed(&mut inner, change))
    }

    pub(super) async fn is_of(&self, account: &Option<SoulbeetAuth>) -> bool {
        self.inner.read().await.account == *account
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

    fn changed<T>(
        &self,
        inner: &mut TransfersInner,
        change: impl FnOnce(&mut TransfersInner, u64) -> T,
    ) -> T {
        let now = self.now();
        let changed = change(inner, now);
        let _ = self.snapshot_tx.send(build_snapshot(inner, now));
        changed
    }

    /// Tells everyone who waits for the attempt that runs.
    fn attempt_is_over(&self) {
        self.attempts.send_modify(|attempts| *attempts += 1);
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
        auth: Arc<RwLock<Option<SoulbeetAuth>>>,
    ) -> oneshot::Receiver<CoreResult<()>> {
        let (tell_first, first) = oneshot::channel();
        let mut task = self.task();
        let gen = feed.gen.fetch_add(1, Ordering::SeqCst) + 1;
        let feed = feed.clone();
        let next = tokio::spawn(async move {
            tokio::select! {
                () = supervise(&feed, gen, &ws_url, &auth, tell_first) => {}
                () = feed.tell_time() => {}
            }
        });
        if let Some(last) = task.replace(next) {
            last.abort();
        }
        first
    }

    /// Ends the connection without waiting for a lock. Returns the turn that began, so that
    /// `clear` leaves a newer connection alone.
    pub(super) fn abort(&self, feed: &Feed) -> u64 {
        let mut task = self.task();
        let gen = feed.gen.fetch_add(1, Ordering::SeqCst) + 1;
        if let Some(task) = task.take() {
            task.abort();
        }
        feed.attempt_is_over();
        gen
    }

    /// Forgets the list of the account whose connection ended.
    pub(super) async fn clear(feed: &Feed, gen: u64) {
        feed.change_as(gen, |inner, _| inner.stop()).await;
    }

    /// Asks for the list now. That ends the pause before the next attempt, joins the one that
    /// runs, or checks a connection that is open: there is never a second one. Resolves once the
    /// attempt is over, to whether the list is up to date.
    pub(super) async fn retry_now(&self, feed: &Feed) -> bool {
        let mut attempts = feed.attempts.subscribe();
        let is_live = feed.snapshot().await.freshness.allows_changes();
        feed.pressed.notify_waiters();
        if !is_live && self.is_running() {
            let _ = attempts.changed().await;
            return feed.snapshot().await.freshness.allows_changes();
        }
        is_live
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
        let account = auth.read().await.clone();
        let begins = |inner: &mut TransfersInner, now| inner.start(account.clone(), now);
        if feed.change_as(gen, begins).await.is_none() {
            return;
        }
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
                tracing::warn!("Transfers WS rejected with HTTP 401/403; stopping reconnect loop");
                tell(Err(refused));
                Supervisor::clear(feed, gen).await;
                feed.attempt_is_over();
                return;
            }
            Err(err) => {
                tracing::debug!("Transfers WS dial failed ({err})");
                tell(Err(err));
            }
        }
        // Heard from here on, so that no press falls between the attempt and its pause.
        let pressed = feed.pressed.notified();
        let gone = |inner: &mut TransfersInner, now| {
            inner.connected = false;
            inner.watch.gone(now);
        };
        if feed.change_as(gen, gone).await.is_none() {
            return;
        }
        feed.attempt_is_over();
        if was_healthy {
            // Often back at once, before anybody has to hear of it.
            backoff = INITIAL_RECONNECT_BACKOFF;
            continue;
        }
        tokio::select! {
            () = tokio::time::sleep(backoff) => {}
            () = pressed => {}
        }
        backoff = (backoff * 2).min(MAX_RECONNECT_BACKOFF);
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
    let mut look = tokio::time::interval_at(Instant::now() + SLEEP_CHECK, SLEEP_CHECK);
    let mut looked = (Instant::now(), SystemTime::now());

    loop {
        let must_ask = tokio::select! {
            () = &mut first_list, if !has_list => {
                tracing::warn!("No list of transfers on an open connection; trying another one");
                return false;
            }
            () = &mut answer, if is_asked => {
                tracing::warn!("Transfers WS does not answer; closing half-open socket");
                return has_list;
            }
            _ = ping.tick() => true,
            () = feed.pressed.notified() => true,
            _ = look.tick() => {
                let now = (Instant::now(), SystemTime::now());
                let slept = has_slept(looked, now);
                looked = now;
                slept
            }
            frame = source.next() => {
                let Some(Ok(message)) = frame else {
                    return has_list;
                };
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

/// Whether the device slept in between: its clock went on, and nothing else did.
fn has_slept(before: (Instant, SystemTime), now: (Instant, SystemTime)) -> bool {
    let awake = now.0.saturating_duration_since(before.0);
    (now.1.duration_since(before.1)).is_ok_and(|passed| passed >= awake + SLEPT)
}

#[cfg(test)]
mod tests {
    use std::net::SocketAddr;
    use std::sync::atomic::{AtomicU16, AtomicUsize};

    use axum::extract::ws::{Message as Frame, WebSocket, WebSocketUpgrade};
    use axum::http::StatusCode;
    use axum::response::IntoResponse;
    use axum::routing::get;
    use axum::Router;
    use shared::download::{DownloadProgress, DownloadState};
    use shared::events::DomainRevisions;
    use shared::freshness::Freshness;
    use tokio::sync::mpsc;

    use super::*;
    use crate::transfers::TransfersClient;

    /// A server that hands every socket it accepts to the test, and does nothing with it.
    struct Server {
        addr: SocketAddr,
        sockets: mpsc::UnboundedReceiver<WebSocket>,
        accepted: mpsc::UnboundedSender<WebSocket>,
        dials: Arc<AtomicUsize>,
        refuses: Arc<AtomicU16>,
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
            let updates = move |ws: WebSocketUpgrade| async move {
                dials.fetch_add(1, Ordering::SeqCst);
                match StatusCode::from_u16(refuses.load(Ordering::SeqCst)) {
                    Ok(refused) => refused.into_response(),
                    Err(_) => ws.on_upgrade(|socket| async move {
                        let _ = accepted.send(socket);
                    }),
                }
            };
            let app = Router::new().route("/api/downloads/updates", get(updates));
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
