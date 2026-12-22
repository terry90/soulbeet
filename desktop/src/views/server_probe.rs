//! Asks the server at the typed address which ways to sign in it offers.

use std::time::Duration;

use dioxus::prelude::*;

use crate::auth_handoff::{fetch_login_options, normalize_server_url, DesktopLoginOptions};

/// How long the address must stay as it is before the server is asked.
const TYPING_PAUSE: Duration = Duration::from_millis(400);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerProbe {
    /// There is no address to ask at yet.
    Idle,
    Checking,
    Failed,
    Ready(DesktopLoginOptions),
}

/// Follows `address`. Only the answer to the latest question counts, so a
/// slow server never speaks for the one typed after it. The callback asks
/// again at once.
pub fn use_server_probe(address: Signal<String>) -> (ReadSignal<ServerProbe>, Callback<()>) {
    let mut state = use_signal(|| ServerProbe::Idle);
    let mut latest = use_signal(|| 0u64);
    let ask = use_callback(move |(address, wait): (String, Duration)| {
        let question = latest.peek().wrapping_add(1);
        latest.set(question);
        let Ok(base) = normalize_server_url(&address) else {
            state.set(ServerProbe::Idle);
            return;
        };
        state.set(ServerProbe::Checking);
        spawn(async move {
            tokio::time::sleep(wait).await;
            if *latest.peek() != question {
                return;
            }
            let answer = fetch_login_options(&base).await;
            if *latest.peek() == question {
                state.set(answer.map_or(ServerProbe::Failed, ServerProbe::Ready));
            }
        });
    });
    use_effect(move || ask.call((address(), TYPING_PAUSE)));
    let again = use_callback(move |()| ask.call((address.peek().clone(), Duration::ZERO)));
    (state.into(), again)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    thread_local! {
        static ADDRESS: RefCell<Option<Signal<String>>> = const { RefCell::new(None) };
        static AGAIN: Cell<Option<Callback<()>>> = const { Cell::new(None) };
        static SEEN: RefCell<Vec<ServerProbe>> = const { RefCell::new(Vec::new()) };
    }

    #[allow(non_snake_case)]
    fn Harness() -> Element {
        let address = use_signal(String::new);
        let (probe, again) = use_server_probe(address);
        ADDRESS.set(Some(address));
        AGAIN.set(Some(again));
        SEEN.with(|seen| seen.borrow_mut().push(probe()));
        rsx! {}
    }

    /// Answers every question after `delay` and counts them.
    async fn server(
        delay: Duration,
        status: &'static str,
        body: &'static str,
    ) -> (String, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let asked = Arc::new(AtomicUsize::new(0));
        let count = asked.clone();
        tokio::spawn(async move {
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                count.fetch_add(1, Ordering::SeqCst);
                tokio::spawn(async move {
                    let mut request = [0u8; 2048];
                    let _ = stream.read(&mut request).await;
                    tokio::time::sleep(delay).await;
                    let answer = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(answer.as_bytes()).await;
                });
            }
        });
        (base, asked)
    }

    async fn run(dom: &mut VirtualDom, time: Duration) {
        let _ = tokio::time::timeout(time, async {
            loop {
                dom.wait_for_work().await;
                dom.render_immediate(&mut dioxus::core::NoOpMutations);
            }
        })
        .await;
    }

    fn type_address(dom: &VirtualDom, text: &str) {
        let mut address = ADDRESS.with(|a| a.borrow().unwrap());
        dom.in_runtime(|| address.set(text.to_string()));
    }

    fn provider(name: &str) -> ServerProbe {
        ServerProbe::Ready(DesktopLoginOptions {
            sso_provider: Some(name.to_string()),
            proxy_auth_enabled: false,
        })
    }

    fn last() -> ServerProbe {
        SEEN.with(|seen| seen.borrow().last().unwrap().clone())
    }

    #[tokio::test]
    async fn a_slow_server_never_speaks_for_the_one_typed_after_it() {
        let (slow, slow_asked) = server(
            Duration::from_millis(900),
            "200 OK",
            r#"{"sso_provider":"First"}"#,
        )
        .await;
        let (quick, _) = server(Duration::ZERO, "200 OK", r#"{"sso_provider":"Second"}"#).await;
        let mut dom = VirtualDom::new(Harness);
        dom.rebuild_in_place();

        type_address(&dom, &slow);
        run(&mut dom, Duration::from_millis(700)).await;
        assert_eq!(slow_asked.load(Ordering::SeqCst), 1);
        assert_eq!(last(), ServerProbe::Checking);

        type_address(&dom, &quick);
        run(&mut dom, Duration::from_millis(1500)).await;
        assert_eq!(last(), provider("Second"));
        assert!(!SEEN.with(|seen| seen.borrow().contains(&provider("First"))));
    }

    #[tokio::test]
    async fn a_failed_question_is_asked_again_once_per_press() {
        let (base, asked) = server(Duration::ZERO, "503 Service Unavailable", "<html>").await;
        let mut dom = VirtualDom::new(Harness);
        dom.rebuild_in_place();
        assert_eq!(last(), ServerProbe::Idle);

        type_address(&dom, &base);
        run(&mut dom, Duration::from_millis(900)).await;
        assert_eq!(last(), ServerProbe::Failed);
        assert_eq!(asked.load(Ordering::SeqCst), 1);

        dom.in_runtime(|| AGAIN.get().unwrap().call(()));
        run(&mut dom, Duration::from_millis(400)).await;
        assert_eq!(last(), ServerProbe::Failed);
        assert_eq!(asked.load(Ordering::SeqCst), 2);
    }
}
