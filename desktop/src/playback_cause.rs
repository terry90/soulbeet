//! Turns the errors of a load or a stream into the cause the listener reads.

use std::error::Error;
use std::io::{self, ErrorKind};
use std::net::UdpSocket;

use client_core::error::CoreError;
use ui::PlaybackFailure;

pub fn from_core_error(err: &CoreError) -> PlaybackFailure {
    match err {
        CoreError::NotConfigured(_) => PlaybackFailure::NoServer,
        CoreError::Offline(_) => PlaybackFailure::OfflineOnly,
        CoreError::Subsonic { code, .. } => PlaybackFailure::from_subsonic_code(*code),
        CoreError::ServerHttp { status, .. } => PlaybackFailure::from_http_status(*status),
        CoreError::Http(err) => from_request_error(err),
        _ => PlaybackFailure::Load,
    }
}

pub fn from_request_error(err: &reqwest::Error) -> PlaybackFailure {
    if let Some(status) = err.status() {
        return PlaybackFailure::from_http_status(status.as_u16());
    }
    let mut source = err.source();
    while let Some(cause) = source {
        if err.is_connect() && cause.to_string() == "dns error" {
            return unknown_name(has_route());
        }
        if cause.downcast_ref::<io::Error>().is_some_and(|io| {
            matches!(
                io.kind(),
                ErrorKind::NetworkUnreachable | ErrorKind::NetworkDown
            )
        }) {
            return PlaybackFailure::Offline;
        }
        source = cause.source();
    }
    PlaybackFailure::Server
}

/// The server's name was not found. That says nothing about the server itself.
fn unknown_name(has_route: bool) -> PlaybackFailure {
    if has_route {
        PlaybackFailure::Load
    } else {
        PlaybackFailure::Offline
    }
}

/// Whether this computer has a way out. Connecting a UDP socket picks a route and sends nothing.
fn has_route() -> bool {
    [("0.0.0.0:0", "192.0.2.1:9"), ("[::]:0", "[2001:db8::1]:9")]
        .into_iter()
        .any(|(from, to)| UdpSocket::bind(from).is_ok_and(|socket| socket.connect(to).is_ok()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_error_of_the_core_has_one_cause() {
        for (err, cause) in [
            (
                CoreError::NotConfigured("navidrome"),
                PlaybackFailure::NoServer,
            ),
            (
                CoreError::Offline("track 1 not cached".into()),
                PlaybackFailure::OfflineOnly,
            ),
            (
                CoreError::Subsonic {
                    code: 70,
                    message: String::new(),
                },
                PlaybackFailure::Missing,
            ),
            (
                CoreError::Subsonic {
                    code: 40,
                    message: String::new(),
                },
                PlaybackFailure::NoServer,
            ),
            (
                CoreError::ServerHttp {
                    status: 503,
                    body: String::new(),
                },
                PlaybackFailure::Server,
            ),
            (CoreError::AudioStorageFull, PlaybackFailure::Load),
        ] {
            assert_eq!(from_core_error(&err), cause, "{err}");
        }
    }

    #[tokio::test]
    async fn a_refused_connection_means_the_server_does_not_answer() {
        let port = {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            listener.local_addr().unwrap().port()
        };
        let err = reqwest::Client::new()
            .get(format!("http://127.0.0.1:{port}/"))
            .send()
            .await
            .unwrap_err();
        assert_eq!(from_request_error(&err), PlaybackFailure::Server);
    }

    #[tokio::test]
    async fn a_name_that_is_not_found_never_blames_the_server() {
        let err = reqwest::Client::new()
            .get("http://music.invalid/")
            .send()
            .await
            .unwrap_err();
        assert_eq!(from_request_error(&err), unknown_name(has_route()));
        assert_eq!(unknown_name(true), PlaybackFailure::Load);
        assert_eq!(unknown_name(false), PlaybackFailure::Offline);
    }
}
