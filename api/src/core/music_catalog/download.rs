//! Fetches a published catalog: its manifest first, then part by part.

use std::fs::OpenOptions;
use std::future::Future;
use std::io::{Seek, SeekFrom};
use std::path::Path;
use std::time::Duration;

use axum::body::Bytes;
use reqwest::{header::RANGE, redirect, Client, RequestBuilder, Response};
use soulbeet::local_catalog::manifest::{
    Listed, Manifest, Part, Unpacker, VerifyingKey, MAX_MANIFEST_BYTES, MAX_SIGNATURE_BYTES,
    SIGNATURE_SUFFIX,
};
use tokio::sync::{mpsc, watch};
use tracing::warn;
use url::Url;

use super::blocking;
use super::store::{Id, Kind, Store};
use super::trouble::{Halt, Trouble};
use crate::capped_body::{read_capped, CappedBodyError};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_REDIRECTS: usize = 5;
/// Chunks between the network and the disk.
const CHUNKS_WAITING: usize = 32;

/// Stops work at the next step once the administrator or the server says so.
#[derive(Clone)]
pub(super) struct Halts(pub watch::Receiver<Option<Halt>>);

impl Halts {
    pub(super) async fn guard<T>(
        &self,
        work: impl Future<Output = Result<T, Trouble>>,
    ) -> Result<T, Trouble> {
        let mut halts = self.0.clone();
        let halted = async {
            match halts.wait_for(Option::is_some).await.map(|halt| *halt) {
                Ok(Some(halt)) => halt,
                _ => std::future::pending().await,
            }
        };
        tokio::select! {
            biased;
            halt = halted => Err(Trouble::Halted(halt)),
            done = work => done,
        }
    }

    pub(super) fn check(&self) -> Result<(), Trouble> {
        match *self.0.borrow() {
            Some(halt) => Err(Trouble::Halted(halt)),
            None => Ok(()),
        }
    }
}

/// A manifest whose signature holds, with the bytes that were signed.
#[derive(Clone)]
pub(super) struct Signed {
    pub manifest: Manifest,
    pub bytes: Vec<u8>,
    pub signature: String,
}

/// One file to install, with the manifest that lists it.
#[derive(Clone)]
pub(super) struct Wanted {
    pub kind: Kind,
    pub listed: Listed,
    pub signed: Signed,
}

impl Wanted {
    pub(super) fn id(&self) -> Id {
        Id {
            kind: self.kind,
            generation: self.listed.generation,
        }
    }
}

pub(super) struct Source {
    client: Client,
    manifest_url: Url,
    keys: Vec<VerifyingKey>,
    /// Between attempts at the same part.
    pauses: Vec<Duration>,
}

impl Source {
    pub(super) fn new(
        manifest_url: Url,
        keys: Vec<VerifyingKey>,
        idle: Duration,
        pauses: Vec<Duration>,
    ) -> Self {
        let redirects = redirect::Policy::custom(|attempt| {
            if attempt.url().scheme() != "https" {
                attempt.error("redirected to an address without encryption")
            } else if attempt.previous().len() > MAX_REDIRECTS {
                attempt.error("too many redirects")
            } else {
                attempt.follow()
            }
        });
        let client = Client::builder()
            .user_agent(soulbeet::polite::USER_AGENT)
            .connect_timeout(CONNECT_TIMEOUT)
            // For each read. The whole file has no limit, a slow line needs hours.
            .read_timeout(idle)
            .redirect(redirects)
            .build()
            .expect("failed to build HTTP client");
        Self {
            client,
            manifest_url,
            keys,
            pauses,
        }
    }

    pub(super) fn verified(&self, bytes: Vec<u8>, signature: String) -> Result<Signed, Trouble> {
        let manifest =
            Manifest::verified(&bytes, &signature, &self.keys).map_err(Trouble::Manifest)?;
        Ok(Signed {
            manifest,
            bytes,
            signature,
        })
    }

    pub(super) fn address(&self) -> &str {
        self.manifest_url.as_str()
    }

    pub(super) async fn manifest(&self) -> Result<Signed, Trouble> {
        let mut signature_url = self.manifest_url.clone();
        signature_url.set_path(&format!("{}{SIGNATURE_SUFFIX}", self.manifest_url.path()));
        let bytes = self
            .small(self.manifest_url.clone(), MAX_MANIFEST_BYTES)
            .await?;
        let signature = self.small(signature_url, MAX_SIGNATURE_BYTES).await?;
        self.verified(bytes, String::from_utf8_lossy(&signature).into_owned())
    }

    async fn small(&self, url: Url, cap: usize) -> Result<Vec<u8>, Trouble> {
        read_capped(self.get(url).await?, cap)
            .await
            .map_err(|e| match e {
                CappedBodyError::TooLarge { .. } => Trouble::Damaged(e.to_string()),
                CappedBodyError::Read(e) => unreachable_server(e),
            })
    }

    /// Whether `parts` can be downloaded, without doing that.
    pub(super) async fn are_served(&self, parts: &[Part]) -> Result<(), Trouble> {
        for part in parts {
            let first_byte = (self.client.get(self.part_url(part)?)).header(RANGE, "bytes=0-0");
            self.send(first_byte).await?;
        }
        Ok(())
    }

    fn part_url(&self, part: &Part) -> Result<Url, Trouble> {
        (self.manifest_url.join(&part.name)).map_err(|e| Trouble::Unreachable(e.to_string()))
    }

    async fn get(&self, url: Url) -> Result<Response, Trouble> {
        self.send(self.client.get(url)).await
    }

    async fn send(&self, request: RequestBuilder) -> Result<Response, Trouble> {
        let response = (request.send().await).map_err(unreachable_server)?;
        let status = response.status();
        match status.as_u16() {
            _ if status.is_success() => Ok(response),
            status @ (401 | 403 | 404 | 410) => Err(Trouble::NotServed(status)),
            status => Err(Trouble::Unreachable(format!(
                "the server answered {status}"
            ))),
        }
    }

    /// Downloads the parts after the first `done` ones, each only while the rest still `fits` on
    /// the disk. `progress` hears how many bytes of the transfer are here.
    pub(super) async fn parts<F: Future<Output = bool>>(
        &self,
        wanted: &Wanted,
        done: usize,
        store: &Store,
        halts: &Halts,
        fits: impl Fn() -> F,
        progress: impl Fn(u64),
    ) -> Result<(), Trouble> {
        let (parts, file) = (&wanted.listed.parts, store.staged_file(wanted.kind));
        let mut here: u64 = parts[..done].iter().map(|part| part.bytes).sum();
        for (n, part) in parts.iter().enumerate().skip(done) {
            let mut pauses = self.pauses.iter();
            let mut was_damaged = false;
            loop {
                progress(here);
                if !fits().await {
                    return Err(Trouble::NoRoom);
                }
                let got = self
                    .part(part, &file, halts, |bytes| progress(here + bytes))
                    .await;
                let Err(trouble) = got else {
                    break;
                };
                let may_pass = match trouble {
                    Trouble::Unreachable(_) => true,
                    // Once more: a part that arrives wrong twice is published wrong.
                    Trouble::Damaged(_) => !std::mem::replace(&mut was_damaged, true),
                    _ => false,
                };
                let Some(pause) = pauses.next().filter(|_| may_pass) else {
                    return Err(trouble);
                };
                warn!(
                    "Part {} of the music catalog failed, trying again: {trouble:?}",
                    n + 1
                );
                let pause = async {
                    tokio::time::sleep(*pause).await;
                    Ok(())
                };
                halts.guard(pause).await?;
            }
            let store = store.clone();
            blocking(move || store.count_parts(n + 1).map_err(Trouble::disk)).await?;
            here += part.bytes;
        }
        progress(here);
        Ok(())
    }

    async fn part(
        &self,
        part: &Part,
        file: &Path,
        halts: &Halts,
        progress: impl Fn(u64),
    ) -> Result<(), Trouble> {
        let (chunks, to_write) = mpsc::channel(CHUNKS_WAITING);
        let writing = {
            let (part, file) = (part.clone(), file.to_path_buf());
            tokio::task::spawn_blocking(move || write_part(&part, &file, to_write))
        };
        let sent = halts.guard(self.send_part(part, chunks, progress)).await;
        // Awaited in every case, so that nothing writes to the file afterwards.
        let written = writing.await;
        sent?;
        written.unwrap_or_else(|e| Err(Trouble::Disk(std::io::Error::other(e))))
    }

    async fn send_part(
        &self,
        part: &Part,
        chunks: mpsc::Sender<Bytes>,
        progress: impl Fn(u64),
    ) -> Result<(), Trouble> {
        let mut response = self.get(self.part_url(part)?).await?;
        let mut received = 0;
        while let Some(chunk) = response.chunk().await.map_err(unreachable_server)? {
            received += chunk.len() as u64;
            if chunks.send(chunk).await.is_err() {
                // The writer gave up and says why.
                return Ok(());
            }
            progress(received.min(part.bytes));
        }
        Ok(())
    }
}

fn unreachable_server(e: reqwest::Error) -> Trouble {
    let e = e.without_url();
    let cause = std::error::Error::source(&e).map(|cause| format!(": {cause}"));
    Trouble::Unreachable(format!("{e}{}", cause.unwrap_or_default()))
}

fn write_part(part: &Part, file: &Path, mut chunks: mpsc::Receiver<Bytes>) -> Result<(), Trouble> {
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(file)
        .map_err(Trouble::disk)?;
    // Drops what an interrupted attempt at this part left.
    file.set_len(part.offset).map_err(Trouble::disk)?;
    (file.seek(SeekFrom::Start(part.offset))).map_err(Trouble::disk)?;
    let mut unpacker = Unpacker::new(part, file).map_err(Trouble::disk)?;
    while let Some(chunk) = chunks.blocking_recv() {
        unpacker.write(&chunk)?;
    }
    unpacker.finish()?.sync_all().map_err(Trouble::disk)
}
