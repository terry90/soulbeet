//! Resilient WebSocket client with automatic reconnection.
//!
//! Runtime hooks compile under the `web` feature; what decides when to connect again is also
//! compiled under `test`, so server-only CI runs test it.

#[cfg(any(feature = "web", test))]
use std::cell::RefCell;
#[cfg(any(feature = "web", test))]
use std::future::Future;
#[cfg(any(feature = "web", test))]
use std::rc::Rc;

#[cfg(any(feature = "web", test))]
use futures::channel::oneshot;

#[cfg(feature = "web")]
use {
    dioxus::logger::tracing::{info, warn},
    dioxus::prelude::*,
    futures::future::{select, Either},
    futures::pin_mut,
    gloo_timers::future::TimeoutFuture,
    serde::de::DeserializeOwned,
    std::cell::Cell,
    wasm_bindgen::closure::Closure,
    wasm_bindgen::JsCast,
};

/// Configuration for WebSocket reconnection behavior.
#[derive(Clone)]
pub struct ReconnectConfig {
    /// Initial delay before first reconnection attempt (in milliseconds).
    pub base_delay_ms: u32,
    /// Maximum delay between reconnection attempts (in milliseconds).
    pub max_delay_ms: u32,
}

impl Default for ReconnectConfig {
    fn default() -> Self {
        Self {
            base_delay_ms: 1_000,
            max_delay_ms: 30_000,
        }
    }
}

impl ReconnectConfig {
    fn calculate_delay(&self, retry_count: u32) -> u32 {
        let base_delay = self
            .base_delay_ms
            .saturating_mul(2u32.saturating_pow(retry_count.min(5)));
        let delay = base_delay.min(self.max_delay_ms);
        let jitter = (delay / 4).saturating_mul(retry_count % 4) / 4;
        delay.saturating_add(jitter)
    }
}

/// Computes the retry count to pass into `calculate_delay` after a socket exits.
///
/// In WASM (`gloo-net`), `WebSocket::open` resolves synchronously while the socket
/// is still in `CONNECTING`, before the HTTP 101 handshake finishes. Only a connection that
/// brought the message it was opened for (`was_answered`) resets backoff back to 1: a server that
/// greets and then closes is not back yet.
fn next_retry_count(current: u32, was_answered: bool) -> u32 {
    if was_answered {
        1
    } else {
        current.saturating_add(1)
    }
}

/// A listener of the window or its document that goes with its value.
#[cfg(feature = "web")]
struct Listener {
    target: Option<web_sys::EventTarget>,
    event: &'static str,
    heard: Closure<dyn FnMut()>,
}

#[cfg(feature = "web")]
impl Drop for Listener {
    fn drop(&mut self) {
        if let Some(target) = &self.target {
            let heard = self.heard.as_ref().unchecked_ref();
            let _ = target.remove_event_listener_with_callback(self.event, heard);
        }
    }
}

#[cfg(feature = "web")]
fn listen_on(is_document: bool, event: &'static str, heard: impl FnMut() + 'static) -> Listener {
    let window = web_sys::window();
    let target: Option<web_sys::EventTarget> = match is_document {
        true => (window.and_then(|window| window.document())).map(Into::into),
        false => window.map(Into::into),
    };
    let heard = Closure::<dyn FnMut()>::new(heard);
    if let Some(target) = &target {
        let _ = target.add_event_listener_with_callback(event, heard.as_ref().unchecked_ref());
    }
    Listener {
        target,
        event,
        heard,
    }
}

/// Resolves when the page is shown again, or gets the focus from another window.
#[cfg(feature = "web")]
pub(crate) async fn comes_to_front() {
    let (tell, mut shown) = futures::channel::mpsc::unbounded();
    let _listeners = [(true, "visibilitychange"), (false, "focus")].map(|(is_document, event)| {
        let tell = tell.clone();
        listen_on(is_document, event, move || {
            if !is_hidden() {
                let _ = tell.unbounded_send(());
            }
        })
    });
    futures::StreamExt::next(&mut shown).await;
}

/// Sleeps for `delay_ms`, returning early (`true`) if the page returns to the foreground
/// (`visibilitychange` with `!document.hidden()`) or regains connectivity (`online`).
#[cfg(feature = "web")]
pub(crate) async fn sleep_or_wake_on_foreground(delay_ms: u32) -> bool {
    let (tell, woken) = futures::channel::mpsc::unbounded();
    let _listeners = [
        listen_on(true, "visibilitychange", {
            let tell = tell.clone();
            move || {
                if !is_hidden() {
                    let _ = tell.unbounded_send(());
                }
            }
        }),
        listen_on(false, "online", move || {
            let _ = tell.unbounded_send(());
        }),
    ];
    let woken = async {
        let mut woken = woken;
        futures::StreamExt::next(&mut woken).await
    };
    pin_mut!(woken);
    matches!(
        select(woken, TimeoutFuture::new(delay_ms)).await,
        Either::Left((Some(()), _))
    )
}

/// How long a page may be out of sight before its connection is not trusted any more. A browser
/// does not tell that the other end is gone.
#[cfg(feature = "web")]
const TRUSTED_HIDDEN_MS: f64 = 30_000.0;
#[cfg(feature = "web")]
const CLOCK_CHECK_MS: u32 = 2_000;
/// How long a connection may be quiet before the server is asked whether it is still there, and
/// how long the answer may take. The page does not see the pings that keep a connection open.
#[cfg(feature = "web")]
const QUIET_MS: f64 = 30_000.0;
#[cfg(feature = "web")]
const ANSWER_MS: u32 = 10_000;
/// How long a new connection may take until its first message. The server greets at once.
#[cfg(feature = "web")]
const GREETING_MS: u32 = 10_000;

/// How long a connection whose server greeted may go without the message it is opened for, by how
/// many before it failed. A slow server gets more time with every attempt.
#[cfg(any(feature = "web", test))]
fn first_message_wait(failures: u32) -> u32 {
    15_000 * 2u32.pow(failures.min(3))
}

/// The hand on a supervisor from outside: asks for an attempt, and tells when it is over.
#[cfg(any(feature = "web", test))]
#[derive(Clone, Default)]
pub struct Redial(Rc<RefCell<RedialState>>);

#[cfg(any(feature = "web", test))]
#[derive(Default)]
struct RedialState {
    phase: Phase,
    /// Who waits for the attempt that runs, or for the next one.
    asking: Vec<oneshot::Sender<()>>,
    /// Who asked while an attempt ran. Should that one fail, they get one of their own.
    asking_again: Vec<oneshot::Sender<()>>,
}

#[cfg(any(feature = "web", test))]
#[derive(Default)]
enum Phase {
    /// Nothing is missing, or nobody would make an attempt.
    #[default]
    Idle,
    Running,
    /// Ends when somebody asks.
    Pausing(oneshot::Sender<()>),
}

#[cfg(any(feature = "web", test))]
impl Redial {
    /// Ends the pause before the next attempt. There is never a second one beside one that runs:
    /// should that one fail, another follows at once. Resolves once the attempt that was asked for
    /// is over.
    pub fn now(&self) -> impl Future<Output = ()> + 'static {
        let (tell, over) = oneshot::channel();
        let mut state = self.0.borrow_mut();
        match std::mem::take(&mut state.phase) {
            // Nothing keeps `tell`, so it is over at once.
            Phase::Idle => {}
            Phase::Running => {
                state.phase = Phase::Running;
                state.asking_again.push(tell);
            }
            Phase::Pausing(wake) => {
                state.phase = Phase::Running;
                state.asking.push(tell);
                let _ = wake.send(());
            }
        }
        async move {
            let _ = over.await;
        }
    }

    fn begins(&self) {
        self.0.borrow_mut().phase = Phase::Running;
    }

    /// The attempt brought what it was for, or nobody makes one any more.
    pub fn is_over(&self) {
        *self.0.borrow_mut() = RedialState::default();
    }

    /// Whether somebody asked for another attempt while this one ran.
    fn failed(&self) -> bool {
        let mut state = self.0.borrow_mut();
        state.asking = std::mem::take(&mut state.asking_again);
        !state.asking.is_empty()
    }

    /// Resolves once somebody does not want to wait for the end of the pause.
    fn is_pressed(&self) -> oneshot::Receiver<()> {
        let (wake, pressed) = oneshot::channel();
        self.0.borrow_mut().phase = Phase::Pausing(wake);
        pressed
    }
}

#[cfg(feature = "web")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SocketState {
    /// An account signed in, and its first connection is on its way.
    Asking,
    /// The first message came.
    Open,
    /// The connection ended, or could not be made.
    Gone,
    /// Nobody is signed in.
    Off,
}

/// What a supervised connection is for.
#[cfg(feature = "web")]
pub struct Supervised<C, M, I, S, R> {
    pub connect: C,
    pub on_message: M,
    /// Whether this is the message the connection is opened for.
    pub is_awaited: I,
    pub on_state: S,
    /// Whether the server answers a request of this account. Asked for a connection that is quiet,
    /// and after an attempt without any answer: a refused one looks the same to a browser.
    pub still_answers: R,
}

#[cfg(feature = "web")]
type SharedSocket<C, M, I, S, R> = Rc<RefCell<Supervised<C, M, I, S, R>>>;

/// Keeps one connection for the account that is signed in, and none without one. Another account
/// starts over, and hears nothing of what the connection before it still had to say.
#[cfg(feature = "web")]
pub fn use_supervised_websocket<T, C, Fut, M, I, S, R, Checked>(
    account: ReadSignal<Option<String>>,
    redial: Redial,
    config: ReconnectConfig,
    socket: Supervised<C, M, I, S, R>,
) where
    T: DeserializeOwned + 'static,
    C: Fn() -> Fut + 'static,
    Fut: Future<Output = Result<dioxus::fullstack::Websocket<(), T>, ServerFnError>> + 'static,
    M: FnMut(T) + 'static,
    I: Fn(&T) -> bool + 'static,
    S: FnMut(SocketState) + 'static,
    R: Fn() -> Checked + 'static,
    Checked: Future<Output = bool> + 'static,
{
    let socket = use_hook(|| Rc::new(RefCell::new(socket)));
    let running = use_hook(|| Rc::new(RefCell::new(None::<dioxus::core::Task>)));
    use_effect(move || {
        let account = account();
        if let Some(before) = running.borrow_mut().take() {
            before.cancel();
        }
        redial.is_over();
        if account.is_none() {
            (socket.borrow_mut().on_state)(SocketState::Off);
            return;
        }
        (socket.borrow_mut().on_state)(SocketState::Asking);
        *running.borrow_mut() = Some(spawn(supervise(
            Rc::clone(&socket),
            redial.clone(),
            config.clone(),
        )));
    });
}

#[cfg(feature = "web")]
async fn supervise<T, C, Fut, M, I, S, R, Checked>(
    socket: SharedSocket<C, M, I, S, R>,
    redial: Redial,
    config: ReconnectConfig,
) where
    T: DeserializeOwned + 'static,
    C: Fn() -> Fut,
    Fut: Future<Output = Result<dioxus::fullstack::Websocket<(), T>, ServerFnError>>,
    M: FnMut(T),
    I: Fn(&T) -> bool,
    S: FnMut(SocketState),
    R: Fn() -> Checked,
    Checked: Future<Output = bool>,
{
    let mut failures: u32 = 0;
    loop {
        redial.begins();
        info!(
            "Connecting to WebSocket (attempt {})",
            failures.saturating_add(1)
        );
        let heard = Heard::default();
        let dial = (socket.borrow().connect)();
        let has_moved = match dial.await {
            Ok(connection) => {
                let receive = receive_messages(connection, &socket, &heard, &redial);
                let ask = || (socket.borrow().still_answers)();
                let leave = is_left_behind(&heard, first_message_wait(failures), ask);
                pin_mut!(receive);
                pin_mut!(leave);
                match select(receive, leave).await {
                    Either::Left(((), _)) => false,
                    Either::Right((has_moved, _)) => has_moved,
                }
            }
            Err(e) => {
                warn!("Failed to establish WebSocket connection: {:?}", e);
                false
            }
        };
        (socket.borrow_mut().on_state)(SocketState::Gone);
        if has_moved {
            // The page is back, or on another network: the next connection need not wait.
            continue;
        }
        if redial.failed() {
            failures = 0;
            continue;
        }
        failures = next_retry_count(failures, heard.awaited.get());
        let delay = config.calculate_delay(failures);
        warn!(
            "WebSocket disconnected, reconnecting in {}ms (attempt {})",
            delay, failures
        );
        let pause = async {
            let slept = sleep_or_wake_on_foreground(delay);
            // Signs out here when the server ended the session.
            let checked = async {
                if heard.last.get().is_none() {
                    let answer = (socket.borrow().still_answers)();
                    answers_in_time(answer).await;
                }
            };
            pin_mut!(slept);
            pin_mut!(checked);
            match select(slept, checked).await {
                Either::Left((true, _)) => true,
                Either::Left((false, checked)) => {
                    checked.await;
                    false
                }
                Either::Right(((), slept)) => slept.await,
            }
        };
        pin_mut!(pause);
        match select(pause, redial.is_pressed()).await {
            Either::Left((false, _)) => {}
            // The page is back, or somebody asked.
            _ => failures = 0,
        }
    }
}

/// What came over one connection.
#[cfg(feature = "web")]
#[derive(Default)]
struct Heard {
    /// When the last message came, by the clock of the computer.
    last: Cell<Option<f64>>,
    awaited: Cell<bool>,
}

#[cfg(feature = "web")]
async fn receive_messages<T, C, M, I, S, R>(
    connection: dioxus::fullstack::Websocket<(), T>,
    socket: &RefCell<Supervised<C, M, I, S, R>>,
    heard: &Heard,
    redial: &Redial,
) where
    T: DeserializeOwned,
    M: FnMut(T),
    I: Fn(&T) -> bool,
    S: FnMut(SocketState),
{
    loop {
        match connection.recv().await {
            Ok(message) => {
                let mut socket = socket.borrow_mut();
                if (heard.last.replace(Some(js_sys::Date::now()))).is_none() {
                    (socket.on_state)(SocketState::Open);
                }
                let is_awaited = (socket.is_awaited)(&message);
                (socket.on_message)(message);
                if is_awaited {
                    heard.awaited.set(true);
                    redial.is_over();
                }
            }
            Err(e) => {
                warn!("WebSocket receive error: {:?}", e);
                break;
            }
        }
    }
}

/// Resolves once an open connection cannot be trusted any more: with true when a new one is worth
/// it at once, with false when the network or the server went or the awaited message did not come.
#[cfg(feature = "web")]
async fn is_left_behind<Checked: Future<Output = bool>>(
    heard: &Heard,
    first_wait: u32,
    still_answers: impl Fn() -> Checked,
) -> bool {
    let (tell, told) = futures::channel::mpsc::unbounded();
    let _listeners = {
        let hidden_since = Cell::new(is_hidden().then(js_sys::Date::now));
        let tell_visible = tell.clone();
        [
            listen_on(false, "offline", {
                let tell = tell.clone();
                move || {
                    let _ = tell.unbounded_send(false);
                }
            }),
            listen_on(false, "online", move || {
                let _ = tell.unbounded_send(true);
            }),
            listen_on(true, "visibilitychange", move || {
                if is_hidden() {
                    hidden_since.set(Some(js_sys::Date::now()));
                } else if (hidden_since.take())
                    .is_some_and(|since| js_sys::Date::now() - since >= TRUSTED_HIDDEN_MS)
                {
                    let _ = tell_visible.unbounded_send(true);
                }
            }),
        ]
    };
    let late = async {
        TimeoutFuture::new(GREETING_MS).await;
        if heard.last.get().is_some() {
            TimeoutFuture::new(first_wait.saturating_sub(GREETING_MS)).await;
        }
        if heard.awaited.get() {
            std::future::pending::<()>().await;
        }
    };
    // A computer that slept with the page in sight tells nothing but the time.
    let slept = async {
        loop {
            let before = js_sys::Date::now();
            TimeoutFuture::new(CLOCK_CHECK_MS).await;
            let passed = js_sys::Date::now() - before;
            if !is_hidden() && passed >= f64::from(CLOCK_CHECK_MS) + TRUSTED_HIDDEN_MS {
                break;
            }
        }
    };
    let died = async {
        let mut trusted_at = js_sys::Date::now();
        loop {
            let last = heard.last.get();
            let left = last.unwrap_or(0.0).max(trusted_at) + QUIET_MS - js_sys::Date::now();
            if left > 0.0 {
                // The clock may have been set back.
                TimeoutFuture::new(left.min(QUIET_MS).ceil() as u32).await;
                continue;
            }
            if !is_hidden() && !answers_in_time(still_answers()).await && heard.last.get() == last {
                break;
            }
            trusted_at = js_sys::Date::now();
        }
    };
    let told = async {
        let mut told = told;
        futures::StreamExt::next(&mut told).await.unwrap_or(false)
    };
    pin_mut!(late);
    pin_mut!(slept);
    pin_mut!(died);
    pin_mut!(told);
    match select(told, select(slept, select(late, died))).await {
        Either::Left((has_moved, _)) => has_moved,
        Either::Right((Either::Left(_), _)) => true,
        Either::Right((Either::Right(_), _)) => false,
    }
}

/// Whether the server gave its answer, as long as anybody can wait for one.
#[cfg(feature = "web")]
async fn answers_in_time(answer: impl Future<Output = bool>) -> bool {
    pin_mut!(answer);
    matches!(
        select(answer, TimeoutFuture::new(ANSWER_MS)).await,
        Either::Left((true, _))
    )
}

#[cfg(feature = "web")]
fn is_hidden() -> bool {
    web_sys::window()
        .and_then(|window| window.document())
        .is_some_and(|document| document.hidden())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_handshakes_increment_retry_count_and_back_off() {
        let cfg = ReconnectConfig::default();
        let mut retry = 0;
        let mut delays = Vec::new();
        for _ in 0..5 {
            retry = next_retry_count(retry, false);
            delays.push(cfg.calculate_delay(retry));
        }
        assert_eq!(retry, 5);
        assert!(delays[0] < delays[1] && delays[1] < delays[2] && delays[2] < delays[3]);
        assert!(delays[4] >= cfg.max_delay_ms);
    }

    #[test]
    fn confirmed_session_resets_backoff_on_disconnect() {
        let retry_after_failures = next_retry_count(next_retry_count(0, false), false);
        assert_eq!(retry_after_failures, 2);
        assert_eq!(next_retry_count(retry_after_failures, true), 1);
    }

    #[test]
    fn a_slow_server_gets_more_time_with_every_attempt_and_never_forever() {
        let waits: Vec<u32> = (0..6).map(first_message_wait).collect();
        assert_eq!(waits, [15_000, 30_000, 60_000, 120_000, 120_000, 120_000]);
    }

    fn is_done(waiting: &mut (impl Future<Output = ()> + Unpin)) -> bool {
        use futures::FutureExt;
        waiting.now_or_never().is_some()
    }

    #[test]
    fn presses_end_one_pause_and_all_hear_of_the_one_attempt() {
        let redial = Redial::default();
        redial.begins();
        assert!(!redial.failed());
        let mut paused = redial.is_pressed();
        assert_eq!(paused.try_recv(), Ok(None));
        let mut first = Box::pin(redial.now());
        assert_eq!(paused.try_recv(), Ok(Some(())));

        redial.begins();
        let mut second = Box::pin(redial.now());
        assert!(!is_done(&mut first) && !is_done(&mut second));
        redial.is_over();
        assert!(is_done(&mut first) && is_done(&mut second));
    }

    #[test]
    fn a_press_during_an_attempt_that_fails_gets_another_one_at_once() {
        let redial = Redial::default();
        redial.begins();
        assert!(!redial.failed());
        let _paused = redial.is_pressed();
        let mut first = Box::pin(redial.now());
        redial.begins();
        let mut second = Box::pin(redial.now());
        assert!(redial.failed(), "without a pause");
        assert!(is_done(&mut first), "its attempt is over");
        assert!(!is_done(&mut second), "its own runs now");
        redial.begins();
        assert!(!redial.failed(), "the pauses are back");
        assert!(is_done(&mut second));
    }

    #[test]
    fn a_press_never_waits_for_an_attempt_that_nobody_makes() {
        let redial = Redial::default();
        assert!(is_done(&mut Box::pin(redial.now())), "nobody signed in");
        redial.begins();
        redial.is_over();
        assert!(is_done(&mut Box::pin(redial.now())), "the list is there");
        redial.begins();
        let mut pressed = Box::pin(redial.now());
        redial.is_over();
        assert!(is_done(&mut pressed), "signed out meanwhile");
    }
}
