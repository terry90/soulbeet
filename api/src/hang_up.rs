//! Tells a server function that its client is gone: Dioxus runs it on a task of its own, which
//! goes on after a hang-up.

use std::convert::Infallible;
use std::future::Future;

use axum::extract::{FromRequestParts, Request};
use axum::http::request::Parts;
use axum::middleware::Next;
use axum::response::Response;
use tokio::sync::watch;

/// Whoever sent the request.
#[derive(Clone)]
pub struct Client(watch::Receiver<()>);

/// Axum drops this when the connection closes, and `Client` hears it.
pub async fn notice(mut request: Request, next: Next) -> Response {
    let (_connected, client) = watch::channel(());
    request.extensions_mut().insert(Client(client));
    next.run(request).await
}

/// Not there on a request that did not come through `notice`, which then counts as connected.
pub struct OptionalClient(Option<Client>);

impl<S: Send + Sync> FromRequestParts<S> for OptionalClient {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Infallible> {
        Ok(Self(parts.extensions.get().cloned()))
    }
}

impl OptionalClient {
    /// What `answer` gives. None, with `answer` dropped, once the client hangs up.
    pub async fn wait_for<T>(self, answer: impl Future<Output = T>) -> Option<T> {
        let hung_up = async {
            match self.0 {
                Some(Client(mut connected)) => while connected.changed().await.is_ok() {},
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            answer = answer => Some(answer),
            () = hung_up => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    use axum::routing::get;
    use axum::Router;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};
    use tokio::sync::mpsc;

    /// A server that answers after `takes`, on a task of its own as Dioxus does, and says what
    /// became of the wait.
    async fn call(takes: Duration) -> (TcpStream, mpsc::UnboundedReceiver<Option<()>>) {
        let (tell, told) = mpsc::unbounded_channel();
        let answer = get(move |client: OptionalClient| async move {
            let wait = tokio::spawn(async move {
                let waited = client.wait_for(tokio::time::sleep(takes)).await;
                tell.send(waited).unwrap();
            });
            wait.await.unwrap();
            "answered"
        });
        let app = Router::new()
            .route("/", answer)
            .layer(axum::middleware::from_fn(notice));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let mut stream = TcpStream::connect(address).await.unwrap();
        let request = b"GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n";
        stream.write_all(request).await.unwrap();
        (stream, told)
    }

    #[tokio::test]
    async fn a_client_that_hangs_up_ends_the_wait_for_its_answer() {
        let (stream, mut told) = call(Duration::from_secs(60)).await;
        let too_early = tokio::time::timeout(Duration::from_millis(200), told.recv()).await;
        assert!(too_early.is_err(), "the client is still there");
        drop(stream);
        let waited = tokio::time::timeout(Duration::from_secs(5), told.recv()).await;
        assert_eq!(waited.unwrap(), Some(None));
    }

    #[tokio::test]
    async fn a_client_that_stays_gets_its_answer() {
        let (mut stream, mut told) = call(Duration::from_millis(20)).await;
        let mut response = String::new();
        stream.read_to_string(&mut response).await.unwrap();
        assert!(response.ends_with("answered"), "{response}");
        assert_eq!(told.recv().await, Some(Some(())));
    }
}
