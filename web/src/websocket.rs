//! Resilient WebSocket client with automatic reconnection.
//!
//! Runtime hooks compile under the `web` feature; pure backoff logic is also
//! compiled under `test` so server-only CI runs execute the backoff unit tests.

#[cfg(feature = "web")]
use dioxus::logger::tracing::{info, warn};
#[cfg(feature = "web")]
use dioxus::prelude::*;
#[cfg(feature = "web")]
use gloo_timers::future::TimeoutFuture;
#[cfg(feature = "web")]
use serde::de::DeserializeOwned;
#[cfg(feature = "web")]
use std::cell::RefCell;
#[cfg(feature = "web")]
use std::future::Future;
#[cfg(feature = "web")]
use std::rc::Rc;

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
/// is still in `CONNECTING`, before the HTTP 101 handshake finishes. Only once at
/// least one server frame has arrived (`received_any == true`) do we know the
/// connection actually opened and should reset backoff back to 1.
fn next_retry_count(current: u32, received_any: bool) -> u32 {
    if received_any {
        1
    } else {
        current.saturating_add(1)
    }
}

#[cfg(feature = "web")]
#[allow(dead_code)]
pub fn use_resilient_websocket<T, F, Fut, C>(connect: C, on_message: F)
where
    T: DeserializeOwned + 'static,
    F: FnMut(T) + 'static,
    C: Fn() -> Fut + 'static,
    Fut: Future<Output = Result<dioxus::fullstack::Websocket<(), T>, ServerFnError>> + 'static,
{
    use_resilient_websocket_with_config(connect, on_message, ReconnectConfig::default())
}

#[cfg(feature = "web")]
#[allow(dead_code)]
pub fn use_resilient_websocket_with_config<T, F, Fut, C>(
    connect: C,
    on_message: F,
    config: ReconnectConfig,
) where
    T: DeserializeOwned + 'static,
    F: FnMut(T) + 'static,
    C: Fn() -> Fut + 'static,
    Fut: Future<Output = Result<dioxus::fullstack::Websocket<(), T>, ServerFnError>> + 'static,
{
    use_resilient_websocket_with_state(connect, on_message, |_| {}, config)
}

#[cfg(feature = "web")]
pub fn use_resilient_websocket_with_state<T, F, S, Fut, C>(
    connect: C,
    on_message: F,
    on_state_change: S,
    config: ReconnectConfig,
) where
    T: DeserializeOwned + 'static,
    F: FnMut(T) + 'static,
    S: FnMut(bool) + 'static,
    C: Fn() -> Fut + 'static,
    Fut: Future<Output = Result<dioxus::fullstack::Websocket<(), T>, ServerFnError>> + 'static,
{
    // Store callbacks in Rc<RefCell> to allow sharing across async boundaries
    let connect = use_hook(|| Rc::new(connect));
    let on_message = use_hook(|| Rc::new(RefCell::new(on_message)));
    let on_state_change = use_hook(|| Rc::new(RefCell::new(on_state_change)));

    use_future(move || {
        let connect = Rc::clone(&connect);
        let on_message = Rc::clone(&on_message);
        let on_state_change = Rc::clone(&on_state_change);
        let config = config.clone();

        async move {
            let mut retry_count: u32 = 0;

            loop {
                info!(
                    "Connecting to WebSocket (attempt {})",
                    retry_count.saturating_add(1)
                );

                let mut received_any = false;
                match connect().await {
                    Ok(socket) => {
                        received_any =
                            receive_messages(socket, &on_message, &on_state_change).await;
                    }
                    Err(e) => {
                        warn!("Failed to establish WebSocket connection: {:?}", e);
                    }
                }
                on_state_change.borrow_mut()(false);

                retry_count = next_retry_count(retry_count, received_any);
                let delay = config.calculate_delay(retry_count);

                warn!(
                    "WebSocket disconnected, reconnecting in {}ms (attempt {})",
                    delay, retry_count
                );
                TimeoutFuture::new(delay).await;
            }
        }
    });
}

#[cfg(feature = "web")]
async fn receive_messages<T, F, S>(
    socket: dioxus::fullstack::Websocket<(), T>,
    on_message: &Rc<RefCell<F>>,
    on_state_change: &Rc<RefCell<S>>,
) -> bool
where
    T: DeserializeOwned,
    F: FnMut(T),
    S: FnMut(bool),
{
    let mut received_any = false;
    loop {
        match socket.recv().await {
            Ok(data) => {
                if !received_any {
                    received_any = true;
                    on_state_change.borrow_mut()(true);
                }
                on_message.borrow_mut()(data);
            }
            Err(e) => {
                warn!("WebSocket receive error: {:?}", e);
                break;
            }
        }
    }
    received_any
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
}
