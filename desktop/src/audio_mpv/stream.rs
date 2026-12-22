//! Seekable media transport. mpv receives a short-lived identifier, never an authenticated URL.

use std::{
    collections::HashMap,
    ffi::{c_char, c_int, c_void, CStr},
    future::Future,
    panic::{catch_unwind, AssertUnwindSafe},
    sync::atomic::{AtomicUsize, Ordering},
    sync::{Arc, LazyLock, Mutex, Weak},
};

use bytes::Bytes;
use client_core::SoulbeetCore;
use libmpv2::{mpv_error, Mpv};
use libmpv2_sys::{mpv_stream_cb_add_ro, mpv_stream_cb_info};
use reqwest::{header, Response, StatusCode};
use tokio::{runtime::Handle, sync::watch};
use ui::PlaybackFailure;

use crate::playback_cause;

// A protocol stays registered past mpv_destroy. Registry entries only live while a track is held.
static STREAMS: LazyLock<Mutex<HashMap<String, Weak<Stream>>>> = LazyLock::new(Mutex::default);

pub struct Stream {
    uri: String,
    url: String,
    core: Weak<SoulbeetCore>,
    session: bool,
    runtime: Handle,
    failure: Mutex<Option<PlaybackFailure>>,
}

impl Stream {
    pub fn new(core: &Arc<SoulbeetCore>, url: String, session: bool) -> Arc<Self> {
        let stream = Arc::new(Self {
            uri: format!("soulbeet://{}", uuid::Uuid::new_v4()),
            url,
            core: Arc::downgrade(core),
            session,
            runtime: Handle::current(),
            failure: Mutex::default(),
        });
        STREAMS
            .lock()
            .unwrap()
            .insert(stream.uri.clone(), Arc::downgrade(&stream));
        stream
    }

    pub fn uri(&self) -> &str {
        &self.uri
    }

    /// Why the last read got nothing, until a later one succeeds.
    pub(super) fn failure(&self) -> Option<PlaybackFailure> {
        *self.failure.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn set_failure(&self, failure: Option<PlaybackFailure>) {
        *self.failure.lock().unwrap_or_else(|e| e.into_inner()) = failure;
    }

    async fn request(&self, offset: u64) -> Result<Response, PlaybackFailure> {
        let core = self.core.upgrade().ok_or(PlaybackFailure::NoServer)?;
        if core.is_offline_only() {
            return Err(PlaybackFailure::OfflineOnly);
        }
        let mut req = core
            .http_client()
            .get(&self.url)
            .header(header::RANGE, format!("bytes={offset}-"))
            .header(header::ACCEPT_ENCODING, "identity");
        if self.session {
            let headers = core.playback_session_headers(&self.url).await;
            if headers.is_empty() {
                return Err(PlaybackFailure::NoServer);
            }
            for (name, value) in headers {
                req = req.header(name, value);
            }
        }
        req.send().await.map_err(|err| {
            let failure = playback_cause::from_request_error(&err);
            tracing::warn!("Stream request failed: {}", err.without_url());
            failure
        })
    }
}

impl std::fmt::Debug for Stream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Stream").field(&self.uri).finish()
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        STREAMS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.uri);
    }
}

#[derive(Default)]
struct Reader {
    response: Option<Response>,
    pending: Bytes,
    position: u64,
    length: Option<u64>,
    seekable: bool,
    refused: Option<PlaybackFailure>,
}

fn range_length(value: &str, offset: u64) -> Option<u64> {
    let (interval, total) = value.strip_prefix("bytes ")?.split_once('/')?;
    let (first, last) = interval.split_once('-')?;
    let total = total.parse::<u64>().ok()?;
    (first.parse::<u64>().ok()? == offset
        && offset < total
        && last.parse::<u64>().ok()? == total - 1)
        .then_some(total)
}

impl Reader {
    async fn seek(&mut self, stream: &Stream, offset: u64) -> Result<(), PlaybackFailure> {
        if self.response.is_some() && self.position == offset {
            return Ok(());
        }
        if self.length.is_some_and(|len| offset > len) {
            return Err(PlaybackFailure::Load);
        }
        if self.length == Some(offset) {
            self.position = offset;
            self.pending = Bytes::new();
            self.response = None;
            return Ok(());
        }

        let response = stream.request(offset).await?;
        let headers = response.headers();
        let mime = headers
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok());
        if response.status().is_success()
            && client_core::subsonic::is_subsonic_error_content_type(mime)
        {
            let mime = mime.map(str::to_owned);
            return Err(refusal(response, mime.as_deref()).await);
        }
        let (length, seekable) = match response.status() {
            StatusCode::PARTIAL_CONTENT => {
                let total = headers
                    .get(header::CONTENT_RANGE)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| range_length(v, offset))
                    .ok_or(PlaybackFailure::Load)?;
                if response
                    .content_length()
                    .is_some_and(|len| len != total - offset)
                {
                    return Err(PlaybackFailure::Load);
                }
                (Some(total), true)
            }
            StatusCode::OK if offset == 0 => (response.content_length(), false),
            status => return Err(PlaybackFailure::from_http_status(status.as_u16())),
        };
        if self.length.is_some() && self.length != length {
            return Err(PlaybackFailure::Load);
        }
        self.length = length;
        self.seekable = seekable;
        self.position = offset;
        self.response = Some(response);
        self.pending = Bytes::new();
        Ok(())
    }

    async fn read(&mut self, stream: &Stream, limit: usize) -> Result<Bytes, PlaybackFailure> {
        if limit == 0 || self.length == Some(self.position) {
            return Ok(Bytes::new());
        }
        if let Some(failure) = self.refused {
            return Err(failure);
        }
        if self.response.is_none() {
            let opening = self.length.is_none();
            if let Err(failure) = self.seek(stream, self.position).await {
                // Each format mpv tries reads again. They all share the first answer.
                self.refused = opening.then_some(failure);
                return Err(failure);
            }
        }
        while self.pending.is_empty() {
            let Some(chunk) = self
                .response
                .as_mut()
                .ok_or(PlaybackFailure::Load)?
                .chunk()
                .await
                .map_err(|err| playback_cause::from_request_error(&err))?
            else {
                if self.length.is_some_and(|len| self.position != len) {
                    return Err(PlaybackFailure::Server);
                }
                return Ok(Bytes::new());
            };
            self.pending = chunk;
        }
        let n = limit.min(self.pending.len());
        self.position = self
            .position
            .checked_add(n as u64)
            .filter(|position| self.length.is_none_or(|len| *position <= len))
            .ok_or(PlaybackFailure::Load)?;
        Ok(self.pending.split_to(n))
    }
}

/// Reads the reason from the small answer that came in place of the song.
async fn refusal(mut response: Response, mime: Option<&str>) -> PlaybackFailure {
    let mut body = Vec::new();
    while let Ok(Some(chunk)) = response.chunk().await {
        body.extend_from_slice(&chunk);
        if body.len() > 16 * 1024 {
            return PlaybackFailure::Load;
        }
    }
    playback_cause::from_core_error(&client_core::subsonic::parse_subsonic_error_bytes(
        &body, mime,
    ))
}

struct Connection {
    stream: Arc<Stream>,
    reader: Mutex<Reader>,
    cancelled: watch::Sender<bool>,
}

impl Connection {
    /// `Err(None)` when mpv gave up waiting, which is no failure of the song.
    fn wait<T>(
        &self,
        io: impl Future<Output = Result<T, PlaybackFailure>>,
    ) -> Result<T, Option<PlaybackFailure>> {
        let mut cancel = self.cancelled.subscribe();
        if *cancel.borrow() {
            return Err(None);
        }
        self.stream.runtime.block_on(async {
            tokio::select! {
                biased;
                _ = cancel.changed() => Err(None),
                result = io => result.map_err(Some),
            }
        })
    }
}

// A cancel callback may already be running when close starts. Use an opaque,
// never-reused number as the cookie, and take a strong reference for each call.
// No callback dereferences the cookie or holds this registry lock during I/O.
static CONNECTIONS: LazyLock<Mutex<HashMap<usize, Arc<Connection>>>> =
    LazyLock::new(Mutex::default);
static NEXT_ID: AtomicUsize = AtomicUsize::new(1);

fn connection(cookie: *mut c_void) -> Option<Arc<Connection>> {
    CONNECTIONS.lock().ok()?.get(&cookie.addr()).cloned()
}

unsafe extern "C" fn open(
    _: *mut c_void,
    uri: *mut c_char,
    info: *mut mpv_stream_cb_info,
) -> c_int {
    catch_unwind(|| {
        let Some(stream) = (unsafe { CStr::from_ptr(uri) })
            .to_str()
            .ok()
            .and_then(|id| STREAMS.lock().ok()?.get(id)?.upgrade())
        else {
            return mpv_error::LoadingFailed;
        };
        let Ok(id) =
            NEXT_ID.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
        else {
            return mpv_error::LoadingFailed;
        };
        let conn = Arc::new(Connection {
            stream,
            reader: Mutex::default(),
            cancelled: watch::channel(false).0,
        });
        CONNECTIONS.lock().unwrap().insert(id, conn);
        // libmpv supplies a valid URI and an output slot for this registration.
        unsafe {
            info.write(mpv_stream_cb_info {
                cookie: std::ptr::without_provenance_mut(id),
                read_fn: Some(read),
                seek_fn: Some(seek),
                size_fn: Some(size),
                cancel_fn: Some(cancel),
                close_fn: Some(close),
            });
        }
        0
    })
    .unwrap_or(mpv_error::LoadingFailed)
}

unsafe extern "C" fn read(cookie: *mut c_void, buf: *mut c_char, n: u64) -> i64 {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(conn) = connection(cookie) else {
            return -1;
        };
        let Ok(mut reader) = conn.reader.lock() else {
            return -1;
        };
        let chunk = match conn.wait(reader.read(&conn.stream, n as usize)) {
            Ok(chunk) => chunk,
            Err(failure) => {
                // mpv can interpret read errors as a clean EOF. Preserve the difference
                // until a successful read or a new connection recovers the stream.
                if failure.is_some() {
                    conn.stream.set_failure(failure);
                }
                return -1;
            }
        };
        if !chunk.is_empty() {
            conn.stream.set_failure(None);
            // The read callback owns a writable buffer of n bytes for this call.
            unsafe { std::ptr::copy_nonoverlapping(chunk.as_ptr(), buf.cast(), chunk.len()) };
        }
        chunk.len() as i64
    }))
    .unwrap_or(-1)
}

unsafe extern "C" fn seek(cookie: *mut c_void, position: i64) -> i64 {
    catch_unwind(|| {
        let Some(conn) = connection(cookie) else {
            return -1;
        };
        let Ok(offset) = u64::try_from(position) else {
            return -1;
        };
        let Ok(mut reader) = conn.reader.lock() else {
            return -1;
        };
        // mpv probes seek(0) before installing the cancellation callback. Defer I/O
        // until read so a stalled opening request can always be interrupted.
        if offset == 0 && reader.position == 0 && reader.response.is_none() {
            return 0;
        }
        if reader.response.is_some() && !reader.seekable && offset != reader.position {
            return i64::from(mpv_error::Unsupported);
        }
        if conn.wait(reader.seek(&conn.stream, offset)).is_err() {
            return i64::from(mpv_error::Generic);
        }
        position
    })
    .unwrap_or(-1)
}

unsafe extern "C" fn size(cookie: *mut c_void) -> i64 {
    catch_unwind(|| {
        let Some(conn) = connection(cookie) else {
            return -1;
        };
        let length = conn
            .reader
            .lock()
            .ok()
            .and_then(|r| r.length)
            .and_then(|n| i64::try_from(n).ok())
            .unwrap_or(i64::from(mpv_error::Unsupported));
        length
    })
    .unwrap_or(-1)
}

unsafe extern "C" fn cancel(cookie: *mut c_void) {
    let _ = catch_unwind(|| {
        if let Some(conn) = connection(cookie) {
            conn.cancelled.send_replace(true);
        }
    });
}

unsafe extern "C" fn close(cookie: *mut c_void) {
    let _ = catch_unwind(|| {
        let conn = CONNECTIONS.lock().unwrap().remove(&cookie.addr());
        drop(conn);
    });
}

pub(super) fn register(mpv: &Mpv) -> Result<(), String> {
    // All callback state is held by the cookie. No borrowed data crosses registration.
    let result = unsafe {
        mpv_stream_cb_add_ro(
            mpv.ctx.as_ptr(),
            c"soulbeet".as_ptr(),
            std::ptr::null_mut(),
            Some(open),
        )
    };
    if result < 0 {
        return Err(format!("Cannot register playback stream: {result}"));
    }
    Ok(())
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use client_core::models::{ClientConfig, DevicePlatform, NavidromeCredentials, SoulbeetAuth};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    pub(in crate::audio_mpv) async fn test_core(
        dir: &std::path::Path,
        base: &str,
    ) -> Arc<SoulbeetCore> {
        Arc::new(
            SoulbeetCore::init(ClientConfig {
                db_path: dir.join("client.db"),
                cache_dir: dir.join("cache"),
                cover_art_dir: dir.join("covers"),
                soulbeet_base_url: Some(base.into()),
                soulbeet_auth: Some(SoulbeetAuth::SessionCookie("mpv-e2e".into())),
                navidrome: Some(NavidromeCredentials {
                    base_url: "/api/navidrome-proxy".into(),
                    username: "test".into(),
                    subsonic_salt: String::new(),
                    subsonic_token: String::new(),
                    api_version: "1.16.1".into(),
                    client_name: "Soulbeet".into(),
                }),
                device_id: uuid::Uuid::new_v4().to_string(),
                device_name: "desktop".into(),
                platform: DevicePlatform::Desktop,
                offline_only: false,
                cache_policy: Default::default(),
            })
            .await
            .unwrap(),
        )
    }

    #[tokio::test]
    async fn seek_reopens_with_fresh_auth_and_checks_the_actual_range_redirect() {
        let tmp = tempfile::tempdir().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let core = test_core(tmp.path(), &base).await;
        let url = format!("{base}/api/navidrome-proxy/rest/stream?u=test&id=42");
        let stream = Stream::new(&core, url, true);
        assert!(!format!("{stream:?}").contains("test"));
        let server = tokio::spawn(async move {
            for (offset, session) in [(0, "mpv-e2e"), (3, "new"), (1, "new")] {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut bytes = Vec::new();
                while !bytes.ends_with(b"\r\n\r\n") {
                    bytes.push(socket.read_u8().await.unwrap());
                }
                let request = String::from_utf8(bytes).unwrap().to_ascii_lowercase();
                assert!(request.starts_with("get /api/navidrome-proxy/rest/stream?u=test&id=42 "));
                assert!(request.contains(&format!("\r\nrange: bytes={offset}-\r\n")));
                assert!(request.contains(&format!("\r\ncookie: auth_token={session}\r\n")));
                assert!(!request.contains("referer:"));
                let response = if offset == 1 {
                    "HTTP/1.1 307 Temporary Redirect\r\nLocation: /other-service\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_owned()
                } else {
                    format!("HTTP/1.1 206 Partial Content\r\nContent-Type: audio/wav\r\nContent-Range: bytes {offset}-5/6\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",6-offset,&"abcdef"[offset..])
                };
                socket.write_all(response.as_bytes()).await.unwrap();
            }
            assert!(
                tokio::time::timeout(std::time::Duration::from_millis(200), listener.accept())
                    .await
                    .is_err()
            );
        });
        let mut reader = Reader::default();
        assert_eq!(reader.read(&stream, 2).await.unwrap(), "ab");
        assert_eq!(reader.length, Some(6));
        core.set_soulbeet_auth(Some(SoulbeetAuth::SessionCookie("new".into())))
            .await;
        reader.seek(&stream, 3).await.unwrap();
        assert_eq!(reader.read(&stream, 8).await.unwrap(), "def");
        assert!(reader.seek(&stream, 1).await.is_err());
        core.set_soulbeet_auth(None).await;
        assert!(reader.seek(&stream, 2).await.is_err());
        server.await.unwrap();
    }

    #[tokio::test]
    async fn a_refused_stream_names_its_cause() {
        let tmp = tempfile::tempdir().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let core = test_core(tmp.path(), &base).await;
        let url = format!("{base}/api/navidrome-proxy/rest/stream?u=test&id=42");
        let stream = Stream::new(&core, url, true);
        let refused = |code: u32| {
            let body = format!(
                r#"{{"subsonic-response":{{"status":"failed","version":"1.16.1","error":{{"code":{code},"message":"no"}}}}}}"#
            );
            format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
        };
        let status = |line: &str| {
            format!("HTTP/1.1 {line}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
        };
        let cases = [
            (status("503 Service Unavailable"), PlaybackFailure::Server),
            (status("401 Unauthorized"), PlaybackFailure::NoServer),
            (status("500 Internal Server Error"), PlaybackFailure::Load),
            (refused(70), PlaybackFailure::Missing),
            (refused(40), PlaybackFailure::NoServer),
            (String::new(), PlaybackFailure::Server),
        ];
        for (answer, cause) in cases {
            let mut reader = Reader::default();
            let (result, ()) = tokio::join!(reader.seek(&stream, 0), async {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = Vec::new();
                while !request.ends_with(b"\r\n\r\n") {
                    request.push(socket.read_u8().await.unwrap());
                }
                socket.write_all(answer.as_bytes()).await.unwrap();
            });
            assert_eq!(result, Err(cause), "{answer}");
        }
        core.set_offline_only(true);
        let offline = Reader::default().seek(&stream, 0).await;
        assert_eq!(offline, Err(PlaybackFailure::OfflineOnly));
    }

    #[test]
    fn rejects_inconsistent_or_partial_byte_ranges() {
        assert_eq!(range_length("bytes 5-9/10", 5), Some(10));
        for value in ["bytes 0-9/10", "bytes 5-6/10", "bytes 5-9/*", "bytes 5-4/0"] {
            assert_eq!(range_length(value, 5), None);
        }
    }
}
