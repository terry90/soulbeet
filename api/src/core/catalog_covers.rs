//! Front covers of catalog releases, asked of the Cover Art Archive once and kept on disk. The one
//! shown least recently makes room.

use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, SystemTime};

use axum::body::Bytes;
use axum::extract::{Path as UrlPath, Query, State as With};
use axum::http::header::{
    CACHE_CONTROL, CONTENT_TYPE, ETAG, IF_NONE_MATCH, LOCATION, X_CONTENT_TYPE_OPTIONS,
};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use shared::catalog_admin::CATALOG_RESERVE_BYTES;
use shared::catalog_cover::CATALOG_COVER_PREFIX;
use shared::catalog_key::canonical_mbid;
use tokio::sync::{watch, Semaphore};
use tokio::time::Instant;
use url::Url;

use crate::capped_body::read_capped;
use crate::mcp::status::free_space;
use crate::server_fns::AuthSession;

/// Where `COVERART_HOST` does not name a test double.
const ARCHIVE: &str = "https://coverartarchive.org";
const USER_AGENT: &str = concat!(
    "Soulbeet/",
    env!("CARGO_PKG_VERSION"),
    " ( https://github.com/terry90/soulbeet )"
);
const MAX_KEPT_BYTES: u64 = 1_000_000_000;
const MAX_PICTURE_BYTES: usize = 2 * 1024 * 1024;
/// A file takes at least this much of a disk.
const BLOCK: u64 = 4096;
const AT_ONCE: usize = 6;
/// Those of one listener, under way and waiting for their turn.
const MAX_FETCHES: usize = AT_ONCE + 128;
const MAX_REMEMBERED: usize = 20_000;
const MISSING_FOR: Duration = Duration::from_secs(24 * 3600);
const FAILED_FOR: Duration = Duration::from_secs(5 * 60);
const FETCH_WITHIN: Duration = Duration::from_secs(12);
const ANSWER_WITHIN: Duration = Duration::from_secs(15);
/// How exact the order of use is after a restart.
const NOTE_USE_AFTER: Duration = Duration::from_secs(3600);
/// How long the archive is left alone after `AT_ONCE` failures in a row.
const PAUSE: Duration = Duration::from_secs(60);
const MAX_REDIRECTS: usize = 5;

#[derive(Debug, Clone)]
struct Picture {
    kind: &'static str,
    bytes: Bytes,
}

#[derive(Debug, Clone)]
enum Cover {
    Found(Picture),
    /// The archive has none.
    Missing,
    /// It could not be asked.
    Unavailable,
}

enum NoPicture {
    NotThere,
    Failed(String),
}

/// What to do about a picture that is not known to be missing.
enum Next {
    /// It is on disk, as written at this count.
    Read(u64),
    Wait(watch::Receiver<Option<Cover>>),
}

struct Kept {
    size: u64,
    /// Its place in `by_use`.
    used: u64,
    /// Changes when the file is written anew.
    written: u64,
}

/// The fetches of one listener. They take turns before they queue up with those of others, so that
/// nobody waits for more than the few of them that are under way.
struct Line {
    turns: Arc<Semaphore>,
    fetches: usize,
}

#[derive(Default)]
struct State {
    kept: HashMap<String, Kept>,
    by_use: BTreeMap<u64, String>,
    bytes: u64,
    uses: u64,
    /// Until when not to ask again, and whether asking failed.
    missing: HashMap<String, (Instant, bool)>,
    fetching: HashMap<String, watch::Receiver<Option<Cover>>>,
    lines: HashMap<String, Line>,
    failed_in_a_row: usize,
    paused_until: Option<Instant>,
}

impl State {
    fn is_paused(&self) -> bool {
        self.paused_until
            .is_some_and(|until| until > Instant::now())
    }

    fn note(&mut self, has_failed: bool) {
        self.failed_in_a_row = if has_failed {
            self.failed_in_a_row + 1
        } else {
            0
        };
        if self.failed_in_a_row >= AT_ONCE {
            self.paused_until = Some(Instant::now() + PAUSE);
        }
    }

    fn put(&mut self, name: &str, size: u64) {
        self.forget(name);
        self.uses += 1;
        let (used, written) = (self.uses, self.uses);
        self.kept.insert(
            name.to_string(),
            Kept {
                size,
                used,
                written,
            },
        );
        self.by_use.insert(used, name.to_string());
        self.bytes += size;
    }

    /// Notes a use of a kept file, and tells which writing of it that is.
    fn touch(&mut self, name: &str) -> Option<u64> {
        let kept = self.kept.get_mut(name)?;
        self.by_use.remove(&kept.used);
        self.uses += 1;
        kept.used = self.uses;
        self.by_use.insert(kept.used, name.to_string());
        Some(kept.written)
    }

    fn forget(&mut self, name: &str) {
        if let Some(kept) = self.kept.remove(name) {
            self.by_use.remove(&kept.used);
            self.bytes -= kept.size;
        }
    }

    fn make_room(&mut self, dir: &Path, cap: u64) {
        while self.bytes > cap {
            let Some(name) = self.by_use.values().next().cloned() else {
                return;
            };
            self.forget(&name);
            if let Err(e) = fs::remove_file(dir.join(&name)) {
                tracing::warn!("Could not remove an old cover: {e}");
            }
        }
    }
}

/// Takes a fetch off the list of those under way, however it ends.
struct Underway {
    covers: Arc<CatalogCovers>,
    name: String,
    listener: String,
}

impl Drop for Underway {
    fn drop(&mut self) {
        let mut state = self.covers.state();
        state.fetching.remove(&self.name);
        if let Some(line) = state.lines.get_mut(&self.listener) {
            line.fetches -= 1;
            if line.fetches == 0 {
                state.lines.remove(&self.listener);
            }
        }
    }
}

struct CatalogCovers {
    dir: PathBuf,
    upstream: Url,
    cap: u64,
    free: fn(&Path) -> Result<u64, String>,
    http: reqwest::Client,
    slots: Semaphore,
    scanned: OnceLock<()>,
    state: Mutex<State>,
}

fn upstream_from(host: Option<String>) -> Url {
    host.as_deref()
        .map(str::trim)
        .filter(|host| !host.is_empty())
        .and_then(|host| Url::parse(&format!("http://{host}")).ok())
        .unwrap_or_else(|| Url::parse(ARCHIVE).expect("the archive's address is one"))
}

/// The name a picture is kept under, which also says where the archive has it.
fn is_art(name: &str) -> bool {
    name.split_once('_').is_some_and(|(of, mbid)| {
        matches!(of, "release" | "release-group") && canonical_mbid(mbid).as_deref() == Some(mbid)
    })
}

/// By its first bytes, whatever anyone calls it.
fn picture_kind(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [0xFF, 0xD8, 0xFF, ..] => Some("image/jpeg"),
        [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1A, b'\n', ..] => Some("image/png"),
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => Some("image/gif"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("image/webp"),
        _ => None,
    }
}

fn on_disk(bytes: u64) -> u64 {
    bytes.next_multiple_of(BLOCK)
}

fn read_kept(path: &Path) -> Option<Picture> {
    let mut file = File::open(path).ok()?;
    let mut bytes = Vec::new();
    (&mut file)
        .take(MAX_PICTURE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > MAX_PICTURE_BYTES {
        return None;
    }
    let kind = picture_kind(&bytes)?;
    let noted = file.metadata().and_then(|file| file.modified());
    if noted.is_ok_and(|at| at.elapsed().is_ok_and(|age| age > NOTE_USE_AFTER)) {
        if let Err(e) = file.set_modified(SystemTime::now()) {
            tracing::debug!("Could not note the use of a cover: {e}");
        }
    }
    Some(Picture {
        kind,
        bytes: bytes.into(),
    })
}

impl CatalogCovers {
    fn new(
        dir: PathBuf,
        upstream: Url,
        cap: u64,
        free: fn(&Path) -> Result<u64, String>,
    ) -> Arc<Self> {
        let http = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(5))
            .build()
            .expect("an HTTP client for covers");
        Arc::new(Self {
            dir,
            upstream,
            cap,
            free,
            http,
            slots: Semaphore::new(AT_ONCE),
            scanned: OnceLock::new(),
            state: Mutex::default(),
        })
    }

    fn from_env() -> Arc<Self> {
        Self::new(
            crate::config::CONFIG.catalog().dir.join("covers"),
            upstream_from(std::env::var("COVERART_HOST").ok()),
            MAX_KEPT_BYTES,
            free_space,
        )
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The front cover of `release`, else of its `group`. Both are canonical MBIDs.
    async fn cover(self: &Arc<Self>, listener: &str, release: &str, group: Option<&str>) -> Cover {
        if self.scanned.get().is_none() {
            let covers = self.clone();
            // Others wait inside `get_or_init`, also when this request is given up.
            let scan = tokio::task::spawn_blocking(move || {
                covers.scanned.get_or_init(|| covers.scan());
            });
            if let Err(e) = scan.await {
                tracing::warn!("Could not look through the kept covers: {e}");
            }
        }
        let own = self.art(listener, format!("release_{release}")).await;
        match (own, group) {
            (Cover::Missing, Some(group)) => {
                self.art(listener, format!("release-group_{group}")).await
            }
            (own, _) => own,
        }
    }

    /// Counts what an earlier run left, least recently used first.
    fn scan(&self) {
        let entries = match fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return,
            Err(e) => return tracing::warn!("Could not look through the kept covers: {e}"),
        };
        let mut found = Vec::new();
        for entry in entries.flatten() {
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if name.strip_suffix(".part").is_some_and(is_art) {
                // Left half written by a run that stopped.
                let _ = fs::remove_file(entry.path());
            } else if is_art(&name) {
                if let Ok(file) = entry.metadata() {
                    let used = file.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                    found.push((used, name, file.len()));
                }
            }
        }
        found.sort();
        let mut state = self.state();
        for (_, name, bytes) in found {
            state.put(&name, on_disk(bytes));
        }
        state.make_room(&self.dir, self.cap);
    }

    async fn art(self: &Arc<Self>, listener: &str, name: String) -> Cover {
        // Twice, for a kept file that turns out broken and a fetch that was given up just now.
        for _ in 0..2 {
            let next = {
                let mut state = self.state();
                if let Some(written) = state.touch(&name) {
                    Next::Read(written)
                } else if let Some((_, failed)) =
                    (state.missing.get(&name)).filter(|(until, _)| *until > Instant::now())
                {
                    return match failed {
                        true => Cover::Unavailable,
                        false => Cover::Missing,
                    };
                } else if let Some(fetch) = state.fetching.get(&name) {
                    Next::Wait(fetch.clone())
                } else if state.is_paused()
                    || (state.lines.get(listener)).is_some_and(|line| line.fetches >= MAX_FETCHES)
                {
                    return Cover::Unavailable;
                } else {
                    Next::Wait(self.start_fetch(&mut state, listener, name.clone()))
                }
            };
            match next {
                Next::Read(written) => {
                    let path = self.dir.join(&name);
                    let read = tokio::task::spawn_blocking(move || read_kept(&path)).await;
                    if let Ok(Some(picture)) = read {
                        return Cover::Found(picture);
                    }
                    self.discard(&name, written);
                }
                Next::Wait(mut fetch) => {
                    let answer = fetch.wait_for(Option::is_some);
                    match tokio::time::timeout(ANSWER_WITHIN, answer).await {
                        Ok(Ok(answer)) => return answer.clone().unwrap_or(Cover::Unavailable),
                        Ok(Err(_)) => continue,
                        Err(_) => return Cover::Unavailable,
                    }
                }
            }
        }
        Cover::Unavailable
    }

    /// Drops a broken file, unless a new one has taken its place.
    fn discard(&self, name: &str, written: u64) {
        let mut state = self.state();
        if state
            .kept
            .get(name)
            .is_some_and(|kept| kept.written == written)
        {
            state.forget(name);
            let _ = fs::remove_file(self.dir.join(name));
        }
    }

    /// Fetches on a task of its own, so that a listener who scrolls on leaves it running for the
    /// next one. One that has not begun by then is given up.
    fn start_fetch(
        self: &Arc<Self>,
        state: &mut State,
        listener: &str,
        name: String,
    ) -> watch::Receiver<Option<Cover>> {
        let line = (state.lines.entry(listener.to_string())).or_insert_with(|| Line {
            turns: Arc::new(Semaphore::new(AT_ONCE)),
            fetches: 0,
        });
        line.fetches += 1;
        let turns = line.turns.clone();
        let (answer, waiting) = watch::channel(None);
        state.fetching.insert(name.clone(), waiting.clone());
        let underway = Underway {
            covers: self.clone(),
            name,
            listener: listener.to_string(),
        };
        let covers = self.clone();
        tokio::spawn(async move {
            let _turn = turns.acquire().await;
            let _slot = covers.slots.acquire().await;
            // `fetching` holds one receiver itself.
            let fetched = match answer.receiver_count() > 1 {
                true => Some(covers.fetch(&underway.name).await),
                false => None,
            };
            // First, so that whoever comes now does not wait for an answer that was given.
            drop(underway);
            if fetched.is_some() {
                answer.send_replace(fetched);
            }
        });
        waiting
    }

    async fn fetch(self: &Arc<Self>, name: &str) -> Cover {
        if self.state().is_paused() {
            return Cover::Unavailable;
        }
        let downloaded = tokio::time::timeout(FETCH_WITHIN, self.download(name))
            .await
            .unwrap_or_else(|_| Err(NoPicture::Failed("no answer in time".into())));
        (self.state()).note(matches!(downloaded, Err(NoPicture::Failed(_))));
        match downloaded {
            Ok(picture) => {
                self.keep(name.to_string(), picture.bytes.clone()).await;
                Cover::Found(picture)
            }
            Err(NoPicture::NotThere) => {
                self.remember(name, MISSING_FOR, false);
                Cover::Missing
            }
            Err(NoPicture::Failed(why)) => {
                tracing::warn!("Could not fetch the cover {name}: {why}");
                self.remember(name, FAILED_FOR, true);
                Cover::Unavailable
            }
        }
    }

    fn may_follow(&self, next: &Url) -> bool {
        next.origin() == self.upstream.origin()
            || next.scheme() == "https"
                && next
                    .host_str()
                    .is_some_and(|host| host == "archive.org" || host.ends_with(".archive.org"))
    }

    async fn download(&self, name: &str) -> Result<Picture, NoPicture> {
        let failed = |why: &dyn std::fmt::Display| NoPicture::Failed(why.to_string());
        let path = format!("{}/front-250", name.replacen('_', "/", 1));
        let mut url = self.upstream.join(&path).map_err(|e| failed(&e))?;
        for _ in 0..=MAX_REDIRECTS {
            let response = self.http.get(url.clone()).send().await;
            let response = response.map_err(|e| failed(&e))?;
            let status = response.status();
            if status.is_redirection() {
                url = (response.headers().get(LOCATION))
                    .and_then(|to| url.join(to.to_str().ok()?).ok())
                    .filter(|next| self.may_follow(next))
                    .ok_or_else(|| failed(&"sent somewhere else"))?;
            } else if status == reqwest::StatusCode::NOT_FOUND {
                return Err(NoPicture::NotThere);
            } else if !status.is_success() {
                return Err(failed(&status));
            } else {
                let bytes = read_capped(response, MAX_PICTURE_BYTES).await;
                let bytes = bytes.map_err(|e| failed(&e))?;
                let kind = picture_kind(&bytes).ok_or_else(|| failed(&"not a picture"))?;
                return Ok(Picture {
                    kind,
                    bytes: bytes.into(),
                });
            }
        }
        Err(failed(&"too many redirects"))
    }

    fn remember(&self, name: &str, for_long: Duration, failed: bool) {
        let now = Instant::now();
        let mut state = self.state();
        if state.missing.len() >= MAX_REMEMBERED {
            state.missing.retain(|_, (until, _)| *until > now);
            if state.missing.len() >= MAX_REMEMBERED {
                state.missing.clear();
            }
        }
        state
            .missing
            .insert(name.to_string(), (now + for_long, failed));
    }

    async fn keep(self: &Arc<Self>, name: String, bytes: Bytes) {
        let covers = self.clone();
        let stored = tokio::task::spawn_blocking(move || covers.store(&name, &bytes)).await;
        if let Err(e) = stored.map_err(io::Error::other).and_then(|stored| stored) {
            tracing::warn!("Could not keep a cover: {e}");
        }
    }

    /// Whole or not at all: written beside its place, flushed, then moved in.
    fn store(&self, name: &str, bytes: &[u8]) -> io::Result<()> {
        fs::create_dir_all(&self.dir)?;
        let part = self.dir.join(format!("{name}.part"));
        let written = File::create(&part).and_then(|mut file| {
            file.write_all(bytes)?;
            file.sync_all()
        });
        let has_little_room = (self.free)(&self.dir).is_ok_and(|free| free < CATALOG_RESERVE_BYTES);
        let mut state = self.state();
        // An almost full disk gets no fuller.
        let cap = if has_little_room {
            self.cap.min(state.bytes)
        } else {
            self.cap
        };
        if let Err(e) = written.and_then(|()| fs::rename(&part, self.dir.join(name))) {
            let _ = fs::remove_file(&part);
            return Err(e);
        }
        state.put(name, on_disk(bytes.len() as u64));
        state.make_room(&self.dir, cap);
        Ok(())
    }
}

/// The byte route of the covers, to merge into the app's router.
pub fn router() -> Router {
    router_with(CatalogCovers::from_env())
}

fn router_with(covers: Arc<CatalogCovers>) -> Router {
    Router::new()
        .route(
            &format!("{CATALOG_COVER_PREFIX}{{release}}"),
            get(get_cover),
        )
        .with_state(covers)
}

#[derive(Deserialize)]
struct CoverQuery {
    group: Option<String>,
}

async fn get_cover(
    With(covers): With<Arc<CatalogCovers>>,
    AuthSession(listener): AuthSession,
    UrlPath(release): UrlPath<String>,
    Query(query): Query<CoverQuery>,
    headers: HeaderMap,
) -> Response {
    let group = query.group.as_deref();
    answer(&covers, &listener.user_id, &release, group, &headers).await
}

async fn answer(
    covers: &Arc<CatalogCovers>,
    listener: &str,
    release: &str,
    group: Option<&str>,
    headers: &HeaderMap,
) -> Response {
    let release = canonical_mbid(release);
    let (Some(release), Ok(group)) = (
        release,
        group
            .map(|group| canonical_mbid(group).ok_or(()))
            .transpose(),
    ) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let picture = match covers.cover(listener, &release, group.as_deref()).await {
        Cover::Found(picture) => picture,
        Cover::Missing => {
            let cache = [(CACHE_CONTROL, "private, max-age=300")];
            return (StatusCode::NOT_FOUND, cache).into_response();
        }
        Cover::Unavailable => {
            let cache = [(CACHE_CONTROL, "no-store")];
            return (StatusCode::SERVICE_UNAVAILABLE, cache).into_response();
        }
    };
    let digest: String = (Sha256::digest(&picture.bytes).iter().take(16))
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let tag = HeaderValue::from_str(&format!("\"{digest}\"")).expect("hex is a header value");
    let kept = [
        (
            CACHE_CONTROL,
            HeaderValue::from_static("private, max-age=604800"),
        ),
        (ETAG, tag.clone()),
    ];
    if headers.get(IF_NONE_MATCH) == Some(&tag) {
        return (StatusCode::NOT_MODIFIED, kept).into_response();
    }
    let kind = [
        (CONTENT_TYPE, HeaderValue::from_static(picture.kind)),
        (X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff")),
    ];
    (kept, kind, picture.bytes).into_response()
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use axum::body::{to_bytes, Body};
    use axum::http::{header::LOCATION, Request, Uri};
    use tower::ServiceExt;

    use super::*;
    use crate::connection::test_util::serve_on_loopback;

    const RELEASE: &str = "49cb7f86-ab04-4108-a527-3b73e2961584";
    const ANNA: &str = "anna";
    const GROUP: &str = "1b022e01-4da6-387b-8658-8678046e4cef";

    /// The `n`th release of a test.
    fn release(n: usize) -> String {
        format!("00000000-0000-4000-8000-{n:012x}")
    }

    fn jpeg(of: &str) -> Vec<u8> {
        [&[0xFF, 0xD8, 0xFF, 0xE0], of.as_bytes()].concat()
    }

    fn picture(of: &str) -> Response {
        (StatusCode::OK, jpeg(of)).into_response()
    }

    fn not_there() -> Response {
        StatusCode::NOT_FOUND.into_response()
    }

    /// An archive on this computer.
    struct Archive {
        url: String,
        asked: Arc<Mutex<Vec<String>>>,
        /// Answers are given once this has a permit for each.
        gate: Arc<Semaphore>,
        most_at_once: Arc<AtomicUsize>,
    }

    impl Archive {
        async fn new(answer: impl Fn(&str) -> Response + Clone + Send + Sync + 'static) -> Self {
            let archive = Self::held(answer).await;
            archive.gate.add_permits(Semaphore::MAX_PERMITS / 2);
            archive
        }

        /// One that answers nothing before the test says so.
        async fn held(answer: impl Fn(&str) -> Response + Clone + Send + Sync + 'static) -> Self {
            let asked = Arc::new(Mutex::new(Vec::new()));
            let gate = Arc::new(Semaphore::new(0));
            let most_at_once = Arc::new(AtomicUsize::new(0));
            let at_once = Arc::new(AtomicUsize::new(0));
            let app = {
                let (asked, gate, most) = (asked.clone(), gate.clone(), most_at_once.clone());
                Router::new().fallback(move |uri: Uri| {
                    let (asked, gate, most) = (asked.clone(), gate.clone(), most.clone());
                    let (at_once, answer) = (at_once.clone(), answer.clone());
                    async move {
                        asked.lock().unwrap().push(uri.path().to_string());
                        most.fetch_max(
                            at_once.fetch_add(1, Ordering::SeqCst) + 1,
                            Ordering::SeqCst,
                        );
                        gate.acquire().await.unwrap().forget();
                        at_once.fetch_sub(1, Ordering::SeqCst);
                        answer(uri.path())
                    }
                })
            };
            let (address, _) = serve_on_loopback(app).await;
            Self {
                url: format!("http://{address}"),
                asked,
                gate,
                most_at_once,
            }
        }

        fn asked(&self) -> Vec<String> {
            self.asked.lock().unwrap().clone()
        }

        fn kept_in(&self, dir: &Path, cap: u64) -> Arc<CatalogCovers> {
            CatalogCovers::new(
                dir.to_path_buf(),
                Url::parse(&self.url).unwrap(),
                cap,
                |dir| {
                    let told = std::fs::read_to_string(dir.join("free"));
                    Ok(told.map_or(u64::MAX, |told| told.parse().unwrap()))
                },
            )
        }

        fn covers(&self, dir: &tempfile::TempDir) -> Arc<CatalogCovers> {
            self.kept_in(dir.path(), MAX_KEPT_BYTES)
        }
    }

    fn bytes_of(cover: Cover) -> Vec<u8> {
        match cover {
            Cover::Found(picture) => picture.bytes.to_vec(),
            other => panic!("no picture: {other:?}"),
        }
    }

    fn files(dir: &tempfile::TempDir) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    fn release_path(release: &str) -> String {
        format!("/release/{release}/front-250")
    }

    #[tokio::test]
    async fn a_cover_is_asked_for_once_and_then_read_from_disk() {
        let archive = Archive::new(picture).await;
        let dir = tempfile::tempdir().unwrap();
        let covers = archive.covers(&dir);

        for _ in 0..3 {
            let cover = covers.cover(ANNA, RELEASE, Some(GROUP)).await;
            assert_eq!(bytes_of(cover), jpeg(&release_path(RELEASE)));
        }

        assert_eq!(archive.asked(), [release_path(RELEASE)]);
        assert_eq!(files(&dir), [format!("release_{RELEASE}")]);
    }

    #[tokio::test]
    async fn a_release_without_art_shows_that_of_its_group() {
        let archive = Archive::new(|path| match path.starts_with("/release/") {
            true => not_there(),
            false => picture(path),
        })
        .await;
        let dir = tempfile::tempdir().unwrap();
        let covers = archive.covers(&dir);
        let group_path = format!("/release-group/{GROUP}/front-250");

        for _ in 0..2 {
            let cover = covers.cover(ANNA, RELEASE, Some(GROUP)).await;
            assert_eq!(bytes_of(cover), jpeg(&group_path));
        }

        assert_eq!(archive.asked(), [release_path(RELEASE), group_path]);
        assert_eq!(files(&dir), [format!("release-group_{GROUP}")]);
    }

    #[tokio::test]
    async fn art_that_is_nowhere_is_asked_about_again_a_day_later() {
        let archive = Archive::new(|_| not_there()).await;
        let dir = tempfile::tempdir().unwrap();
        let covers = archive.covers(&dir);

        for _ in 0..2 {
            assert!(matches!(
                covers.cover(ANNA, RELEASE, Some(GROUP)).await,
                Cover::Missing
            ));
        }
        assert_eq!(archive.asked().len(), 2);

        later(Duration::from_secs(23 * 3600)).await;
        assert!(matches!(
            covers.cover(ANNA, RELEASE, Some(GROUP)).await,
            Cover::Missing
        ));
        assert_eq!(archive.asked().len(), 2);

        later(Duration::from_secs(3600 + 1)).await;
        assert!(matches!(
            covers.cover(ANNA, RELEASE, Some(GROUP)).await,
            Cover::Missing
        ));
        assert_eq!(archive.asked().len(), 4);
    }

    async fn later(by: Duration) {
        tokio::time::pause();
        tokio::time::advance(by).await;
        tokio::time::resume();
    }

    #[tokio::test]
    async fn a_failure_is_left_alone_for_a_few_minutes() {
        let archive = Archive::new(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response()).await;
        let dir = tempfile::tempdir().unwrap();
        let covers = archive.covers(&dir);

        for _ in 0..2 {
            let cover = covers.cover(ANNA, RELEASE, Some(GROUP)).await;
            assert!(matches!(cover, Cover::Unavailable));
        }
        // The group is not shown in the place of art that may well be there.
        assert_eq!(archive.asked(), [release_path(RELEASE)]);

        later(FAILED_FOR + Duration::from_secs(1)).await;
        covers.cover(ANNA, RELEASE, Some(GROUP)).await;
        assert_eq!(archive.asked().len(), 2);
    }

    #[tokio::test]
    async fn listeners_who_ask_together_make_one_request() {
        let archive = Archive::held(picture).await;
        let dir = tempfile::tempdir().unwrap();
        let covers = archive.covers(&dir);

        let asked: Vec<_> = (0..20)
            .map(|_| {
                let covers = covers.clone();
                tokio::spawn(async move { covers.cover(ANNA, RELEASE, None).await })
            })
            .collect();
        tokio::time::sleep(Duration::from_millis(100)).await;
        archive.gate.add_permits(100);

        for one in asked {
            assert_eq!(bytes_of(one.await.unwrap()), jpeg(&release_path(RELEASE)));
        }
        assert_eq!(archive.asked().len(), 1);
    }

    #[tokio::test]
    async fn a_request_that_is_given_up_still_fills_the_cache() {
        let archive = Archive::held(picture).await;
        let dir = tempfile::tempdir().unwrap();
        let covers = archive.covers(&dir);

        let given_up =
            tokio::time::timeout(Duration::from_millis(50), covers.cover(ANNA, RELEASE, None));
        assert!(given_up.await.is_err());
        archive.gate.add_permits(1);

        let cover = covers.cover(ANNA, RELEASE, None).await;
        assert_eq!(bytes_of(cover), jpeg(&release_path(RELEASE)));
        assert_eq!(archive.asked().len(), 1);
    }

    #[tokio::test]
    async fn the_archive_is_asked_six_things_at_a_time_and_a_long_queue_is_refused() {
        let archive = Archive::held(picture).await;
        let dir = tempfile::tempdir().unwrap();
        let covers = archive.covers(&dir);

        let queued: Vec<_> = (0..MAX_FETCHES)
            .map(|n| {
                let covers = covers.clone();
                tokio::spawn(async move { covers.cover(ANNA, &release(n), None).await })
            })
            .collect();
        tokio::time::sleep(Duration::from_millis(200)).await;

        let one_too_many = covers.cover(ANNA, &release(MAX_FETCHES), None).await;
        assert!(matches!(one_too_many, Cover::Unavailable));
        archive.gate.add_permits(Semaphore::MAX_PERMITS / 2);
        for one in queued {
            assert!(matches!(one.await.unwrap(), Cover::Found(_)));
        }
        assert_eq!(archive.most_at_once.load(Ordering::SeqCst), AT_ONCE);
        assert_eq!(archive.asked().len(), MAX_FETCHES);

        // Refused for being busy is not remembered.
        let cover = covers.cover(ANNA, &release(MAX_FETCHES), None).await;
        assert!(matches!(cover, Cover::Found(_)));
    }

    #[tokio::test]
    async fn a_listener_with_a_long_queue_does_not_keep_others_waiting() {
        let archive = Archive::held(picture).await;
        let dir = tempfile::tempdir().unwrap();
        let covers = archive.covers(&dir);
        let queued: Vec<_> = (0..MAX_FETCHES)
            .map(|n| {
                let covers = covers.clone();
                tokio::spawn(async move { covers.cover(ANNA, &release(n), None).await })
            })
            .collect();
        tokio::time::sleep(Duration::from_millis(200)).await;

        let of_ben = {
            let covers = covers.clone();
            tokio::spawn(async move { covers.cover("ben", RELEASE, None).await })
        };
        tokio::time::sleep(Duration::from_millis(100)).await;
        archive.gate.add_permits(AT_ONCE + 1);
        let of_ben = tokio::time::timeout(Duration::from_secs(5), of_ben).await;

        assert_eq!(
            bytes_of(of_ben.expect("it is next").unwrap()),
            jpeg(&release_path(RELEASE))
        );
        archive.gate.add_permits(MAX_FETCHES);
        for one in queued {
            assert!(matches!(one.await.unwrap(), Cover::Found(_)));
        }
        assert!(covers.state().lines.is_empty());
    }

    #[tokio::test]
    async fn rows_that_were_scrolled_past_are_not_fetched_before_those_in_view() {
        let archive = Archive::held(picture).await;
        let dir = tempfile::tempdir().unwrap();
        let covers = archive.covers(&dir);
        let ask = |n: usize| {
            let covers = covers.clone();
            tokio::spawn(async move { covers.cover(ANNA, &release(n), None).await })
        };
        let passed: Vec<_> = (0..30).map(ask).collect();
        tokio::time::sleep(Duration::from_millis(200)).await;
        for one in passed {
            one.abort();
        }
        let in_view = ask(99);
        tokio::time::sleep(Duration::from_millis(100)).await;
        archive.gate.add_permits(100);

        assert!(matches!(in_view.await.unwrap(), Cover::Found(_)));
        assert_eq!(archive.asked().len(), AT_ONCE + 1);

        // Scrolling back asks for them.
        assert!(matches!(ask(20).await.unwrap(), Cover::Found(_)));
    }

    #[tokio::test]
    async fn an_archive_that_is_down_does_not_hold_up_every_cover() {
        let is_down = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let archive = {
            let is_down = is_down.clone();
            Archive::new(move |path| match is_down.load(Ordering::SeqCst) {
                true => StatusCode::BAD_GATEWAY.into_response(),
                false => picture(path),
            })
            .await
        };
        let dir = tempfile::tempdir().unwrap();
        let covers = archive.covers(&dir);

        for n in 0..30 {
            let cover = covers.cover(ANNA, &release(n), None).await;
            assert!(matches!(cover, Cover::Unavailable));
        }
        assert_eq!(archive.asked().len(), AT_ONCE);

        // One more failure is enough to wait again, and one answer to go on.
        later(PAUSE + Duration::from_secs(1)).await;
        for n in 30..40 {
            covers.cover(ANNA, &release(n), None).await;
        }
        assert_eq!(archive.asked().len(), AT_ONCE + 1);
        later(PAUSE + Duration::from_secs(1)).await;
        is_down.store(false, Ordering::SeqCst);
        for n in 40..50 {
            let cover = covers.cover(ANNA, &release(n), None).await;
            assert!(matches!(cover, Cover::Found(_)));
        }
    }

    #[tokio::test]
    async fn covers_take_no_more_of_a_disk_that_is_almost_full() {
        let archive = Archive::new(picture).await;
        let dir = tempfile::tempdir().unwrap();
        let covers = archive.covers(&dir);
        for n in [1, 2] {
            covers.cover(ANNA, &release(n), None).await;
        }
        std::fs::write(dir.path().join("free"), "1999999999").unwrap();
        for n in [3, 4, 5] {
            let cover = covers.cover(ANNA, &release(n), None).await;
            assert!(matches!(cover, Cover::Found(_)));
        }
        let kept = [4, 5].map(|n| format!("release_{}", release(n)));
        assert_eq!(files(&dir)[1..], kept);
        assert_eq!(covers.state().bytes, 2 * BLOCK);
    }

    #[tokio::test]
    async fn the_cover_shown_least_recently_makes_room() {
        let archive = Archive::new(picture).await;
        let dir = tempfile::tempdir().unwrap();
        let covers = archive.kept_in(dir.path(), 3 * BLOCK);
        let kept = |of: &[usize]| {
            of.iter()
                .map(|n| format!("release_{}", release(*n)))
                .collect::<Vec<_>>()
        };

        for n in [1, 2, 3, 1, 4] {
            covers.cover(ANNA, &release(n), None).await;
        }

        assert_eq!(files(&dir), kept(&[1, 3, 4]));
        assert_eq!(covers.state().bytes, 3 * BLOCK);
    }

    #[tokio::test]
    async fn what_is_on_disk_counts_and_keeps_its_order_after_a_restart() {
        let archive = Archive::new(picture).await;
        let dir = tempfile::tempdir().unwrap();
        let before = archive.covers(&dir);
        for n in [1, 2, 3] {
            before.cover(ANNA, &release(n), None).await;
        }
        let ago = |n: usize, secs: u64| {
            let file = std::fs::File::options()
                .write(true)
                .open(dir.path().join(format!("release_{}", release(n))))
                .unwrap();
            file.set_modified(SystemTime::now() - Duration::from_secs(secs))
                .unwrap();
        };
        ago(1, 10_000);
        ago(2, 30_000);
        ago(3, 20_000);
        std::fs::write(
            dir.path().join(format!("release_{}.part", release(9))),
            "half",
        )
        .unwrap();
        std::fs::write(dir.path().join("notes.txt"), "not a cover").unwrap();

        let after = archive.kept_in(dir.path(), 3 * BLOCK);
        let cover = after.cover(ANNA, &release(1), None).await;
        assert_eq!(bytes_of(cover), jpeg(&release_path(&release(1))));
        assert_eq!(archive.asked().len(), 3);
        assert_eq!(after.state().bytes, 3 * BLOCK);

        after.cover(ANNA, &release(4), None).await;
        let mut expected: Vec<String> = [1, 3, 4]
            .map(|n| format!("release_{}", release(n)))
            .to_vec();
        expected.insert(0, "notes.txt".into());
        assert_eq!(files(&dir), expected);
    }

    #[tokio::test]
    async fn showing_a_cover_notes_the_time_on_its_file() {
        let archive = Archive::new(picture).await;
        let dir = tempfile::tempdir().unwrap();
        let covers = archive.covers(&dir);
        covers.cover(ANNA, RELEASE, None).await;
        let path = dir.path().join(format!("release_{RELEASE}"));
        let old = SystemTime::now() - Duration::from_secs(48 * 3600);
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(old).unwrap();

        covers.cover(ANNA, RELEASE, None).await;

        let noted = std::fs::metadata(&path).unwrap().modified().unwrap();
        assert!(noted.elapsed().unwrap() < Duration::from_secs(60));
    }

    #[tokio::test]
    async fn a_broken_file_is_fetched_again() {
        let archive = Archive::new(picture).await;
        let dir = tempfile::tempdir().unwrap();
        let covers = archive.covers(&dir);
        covers.cover(ANNA, RELEASE, None).await;
        let path = dir.path().join(format!("release_{RELEASE}"));

        for broken in [Some("<html>"), Some(""), None] {
            match broken {
                Some(broken) => std::fs::write(&path, broken).unwrap(),
                None => std::fs::remove_file(&path).unwrap(),
            }
            let cover = covers.cover(ANNA, RELEASE, None).await;
            assert_eq!(bytes_of(cover), jpeg(&release_path(RELEASE)));
            assert_eq!(std::fs::read(&path).unwrap(), jpeg(&release_path(RELEASE)));
        }

        assert_eq!(archive.asked().len(), 4);
        assert_eq!(covers.state().bytes, BLOCK);
    }

    #[tokio::test]
    async fn a_cover_is_shown_even_when_it_cannot_be_kept() {
        let archive = Archive::new(picture).await;
        let dir = tempfile::tempdir().unwrap();
        let in_the_way = dir.path().join("file");
        std::fs::write(&in_the_way, "not a folder").unwrap();
        let covers = archive.kept_in(&in_the_way, MAX_KEPT_BYTES);

        let cover = covers.cover(ANNA, RELEASE, None).await;

        assert_eq!(bytes_of(cover), jpeg(&release_path(RELEASE)));
    }

    #[tokio::test]
    async fn only_pictures_of_a_known_kind_are_kept() {
        let archive = Archive::new(|path| {
            let n = path.split('/').nth(2).unwrap();
            let body: &[u8] = match n.chars().last().unwrap() {
                '1' => b"<!DOCTYPE html><script>alert(1)</script>",
                '2' => b"<svg xmlns='http://www.w3.org/2000/svg'/>",
                '3' => b"",
                '4' => b"\x89PNG\r\n\x1a\nrest",
                '5' => b"GIF89arest",
                _ => b"RIFF\0\0\0\0WEBPrest",
            };
            ([(CONTENT_TYPE, "image/jpeg")], body.to_vec()).into_response()
        })
        .await;
        let dir = tempfile::tempdir().unwrap();
        let covers = archive.covers(&dir);

        for n in [1, 2, 3] {
            let cover = covers.cover(ANNA, &release(n), None).await;
            assert!(matches!(cover, Cover::Unavailable), "{n}");
        }
        assert!(!dir.path().join(format!("release_{}", release(1))).exists());
        for (n, kind) in [(4, "image/png"), (5, "image/gif"), (6, "image/webp")] {
            let Cover::Found(picture) = covers.cover(ANNA, &release(n), None).await else {
                panic!("{kind} was refused");
            };
            assert_eq!(picture.kind, kind);
        }
    }

    #[tokio::test]
    async fn a_picture_over_the_size_limit_is_refused() {
        let archive = Archive::new(|_| {
            let mut large = jpeg("large");
            large.resize(MAX_PICTURE_BYTES + 1, 0);
            large.into_response()
        })
        .await;
        let dir = tempfile::tempdir().unwrap();
        let covers = archive.covers(&dir);

        let cover = covers.cover(ANNA, RELEASE, None).await;

        assert!(matches!(cover, Cover::Unavailable));
        assert!(!dir.path().join(format!("release_{RELEASE}")).exists());
    }

    fn sent_to(to: &str) -> Response {
        (StatusCode::TEMPORARY_REDIRECT, [(LOCATION, to.to_string())]).into_response()
    }

    #[tokio::test]
    async fn a_redirect_is_followed_within_the_archive_only() {
        let elsewhere = Archive::new(picture).await;
        let target = format!("{}/stolen", elsewhere.url);
        let archive = Archive::new(move |path| match path {
            "/moved" => picture(path),
            path if path.contains(RELEASE) => sent_to("/moved"),
            _ => sent_to(&target),
        })
        .await;
        let dir = tempfile::tempdir().unwrap();
        let covers = archive.covers(&dir);

        let cover = covers.cover(ANNA, RELEASE, None).await;
        assert_eq!(bytes_of(cover), jpeg("/moved"));
        let cover = covers.cover(ANNA, GROUP, None).await;
        assert!(matches!(cover, Cover::Unavailable));
        assert!(elsewhere.asked().is_empty());
    }

    #[tokio::test]
    async fn a_redirect_that_never_ends_is_given_up() {
        let archive = Archive::new(sent_to).await;
        let dir = tempfile::tempdir().unwrap();

        let cover = archive.covers(&dir).cover(ANNA, RELEASE, None).await;

        assert!(matches!(cover, Cover::Unavailable));
        assert_eq!(archive.asked().len(), MAX_REDIRECTS + 1);
    }

    #[tokio::test]
    async fn only_hosts_of_the_internet_archive_are_followed_over_https() {
        let covers = CatalogCovers::new(PathBuf::new(), upstream_from(None), 0, free_space);
        let follows = |to: &str| covers.may_follow(&Url::parse(to).unwrap());

        for to in [
            "https://archive.org/download/mbid-1/a.jpg",
            "https://dn711103.ca.archive.org/0/items/a.jpg",
            "https://coverartarchive.org/release/1/front",
        ] {
            assert!(follows(to), "{to}");
        }
        for to in [
            "http://archive.org/download/a.jpg",
            "https://archive.org.example.com/a.jpg",
            "https://notarchive.org/a.jpg",
            "https://127.0.0.1/a.jpg",
            "http://169.254.169.254/latest",
            "file:///etc/passwd",
        ] {
            assert!(!follows(to), "{to}");
        }
    }

    #[test]
    fn a_test_double_stands_in_for_the_archive() {
        assert_eq!(upstream_from(None).as_str(), "https://coverartarchive.org/");
        assert_eq!(
            upstream_from(Some(" ".into())).host_str(),
            Some("coverartarchive.org")
        );
        assert_eq!(
            upstream_from(Some("stubs:5060".into())).as_str(),
            "http://stubs:5060/"
        );
    }

    async fn answered(
        covers: &Arc<CatalogCovers>,
        release: &str,
        group: Option<&str>,
        known: Option<&HeaderValue>,
    ) -> (StatusCode, HeaderMap, Bytes) {
        let mut headers = HeaderMap::new();
        if let Some(known) = known {
            headers.insert(IF_NONE_MATCH, known.clone());
        }
        let response = answer(covers, ANNA, release, group, &headers).await;
        let (head, body) = response.into_parts();
        let body = to_bytes(body, MAX_PICTURE_BYTES).await.unwrap();
        (head.status, head.headers, body)
    }

    #[tokio::test]
    async fn a_picture_is_kept_long_by_the_player_and_checked_by_its_tag() {
        let archive = Archive::new(picture).await;
        let dir = tempfile::tempdir().unwrap();
        let covers = archive.covers(&dir);

        let (status, headers, body) = answered(&covers, RELEASE, Some(GROUP), None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, jpeg(&release_path(RELEASE)));
        assert_eq!(headers[CONTENT_TYPE], "image/jpeg");
        assert_eq!(headers[CACHE_CONTROL], "private, max-age=604800");
        assert_eq!(headers[X_CONTENT_TYPE_OPTIONS], "nosniff");

        let tag = headers[ETAG].clone();
        let (status, headers, body) = answered(&covers, RELEASE, None, Some(&tag)).await;
        assert_eq!(status, StatusCode::NOT_MODIFIED);
        assert_eq!(headers[ETAG], tag);
        assert!(body.is_empty());
    }

    #[tokio::test]
    async fn no_picture_is_kept_only_briefly() {
        let archive = Archive::new(|path| match path.contains(GROUP) {
            true => StatusCode::BAD_GATEWAY.into_response(),
            false => not_there(),
        })
        .await;
        let dir = tempfile::tempdir().unwrap();
        let covers = archive.covers(&dir);

        let (status, headers, _) = answered(&covers, RELEASE, None, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(headers[CACHE_CONTROL], "private, max-age=300");

        let (status, headers, _) = answered(&covers, GROUP, None, None).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(headers[CACHE_CONTROL], "no-store");
    }

    #[tokio::test]
    async fn only_mbids_are_looked_up() {
        let archive = Archive::new(picture).await;
        let dir = tempfile::tempdir().unwrap();
        let covers = archive.covers(&dir);

        for (release, group) in [
            ("../../etc/passwd", None),
            ("..", None),
            ("12", None),
            (RELEASE, Some("../x")),
            (RELEASE, Some("")),
        ] {
            let (status, ..) = answered(&covers, release, group, None).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{release:?} {group:?}");
        }
        assert!(archive.asked().is_empty());
        assert!(files(&dir).is_empty());
    }

    #[tokio::test]
    async fn nobody_who_is_not_signed_in_gets_a_cover() {
        let archive = Archive::new(picture).await;
        let dir = tempfile::tempdir().unwrap();
        let app = router_with(archive.covers(&dir));

        for address in [
            format!("/api/catalog/cover/{RELEASE}"),
            format!("/api/catalog/cover/{RELEASE}?group={GROUP}"),
            "/api/catalog/cover/..%2F..%2Fetc".to_string(),
        ] {
            let request = Request::get(&address).body(Body::empty()).unwrap();
            let response = app.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{address}");
        }
        assert!(archive.asked().is_empty());
    }
}
