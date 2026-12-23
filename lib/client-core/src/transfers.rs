mod pairing;

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use shared::download::{
    apply_check, apply_discard, apply_snapshot, begin_check, begin_import, clear_history,
    dismiss_rows, note_checks, undo_check, undo_import, AcquireAndPlayEvent, AutoDownloadEvent,
    DiscardOutcome, DiscardReply, DownloadEvent, DownloadProgress, DownloadState, ImportChoice,
    IndexState, JobDiagnostics, KeptImport, LibraryLook, LibraryLookAnswer, MatchChoices, SkipKind,
    MAX_LIBRARY_LOOKS,
};
use shared::events::{CurationPatch, DomainRevisions, StateDomain};
use shared::navidrome::DiscoveryProgress;
use shared::notifications::UserNotificationDto;
use shared::transfers::{
    attention_count, can_stop, is_active, song_name, song_status, transfer_cards, ListedSongs,
    LookEnd, LooksSeen, SongStatus, TransferCard, TransferRefusal,
};
use tokio::net::TcpStream;
use tokio::sync::{broadcast, watch, Mutex as TokioMutex, RwLock};
use tokio::task::JoinHandle;
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::{HeaderName, HeaderValue};
use tokio_tungstenite::tungstenite::{Error as WsError, Message};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};
use url::Url;

use crate::connect::http_to_ws_url;
use crate::error::{CoreError, CoreResult};
use crate::models::SoulbeetAuth;
use crate::one_star::OneStarRule;

const INITIAL_RECONNECT_BACKOFF: Duration = Duration::from_secs(1);
const MAX_RECONNECT_BACKOFF: Duration = Duration::from_secs(30);
const HEALTHY_CONNECTION_RESET: Duration = Duration::from_secs(10);
const DIAL_TIMEOUT: Duration = Duration::from_secs(10);
const PING_INTERVAL: Duration = Duration::from_secs(25);
const WS_WRITE_TIMEOUT: Duration = Duration::from_secs(15);
const READ_LIVENESS_TIMEOUT: Duration = Duration::from_secs(65);
const EVENT_BROADCAST_CAPACITY: usize = 256;

type TransfersWsStream = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// Plain-language lifecycle state for a server transfer row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferState {
    Queued,
    Downloading,
    /// Behind other imports.
    Waiting,
    /// Being imported.
    Organizing,
    /// Imported, and the library is about to show it.
    Adding,
    InLibrary,
    /// It was there before the download.
    AlreadyInLibrary,
    /// Imported, and nobody says whether the library shows it.
    Imported,
    NeedsMatch,
    /// Imported, but the library does not show it.
    NeedsAttention,
    Failed,
    Cancelled,
}

impl From<SongStatus> for TransferState {
    fn from(status: SongStatus) -> Self {
        match status {
            SongStatus::NeedsMatch => Self::NeedsMatch,
            SongStatus::NeedsAttention => Self::NeedsAttention,
            SongStatus::Failed => Self::Failed,
            SongStatus::Queued => Self::Queued,
            SongStatus::Downloading(_) => Self::Downloading,
            SongStatus::Waiting => Self::Waiting,
            SongStatus::Organizing => Self::Organizing,
            SongStatus::Adding => Self::Adding,
            SongStatus::InLibrary => Self::InLibrary,
            SongStatus::AlreadyInLibrary => Self::AlreadyInLibrary,
            SongStatus::Imported => Self::Imported,
            SongStatus::Cancelled => Self::Cancelled,
        }
    }
}

/// Typed, plain-language representation of one server download/import row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TransferItem {
    pub id: String,
    /// Server key (remote path / item identifier) used by match-picker and retry endpoints.
    pub item: String,
    pub source: String,
    pub backend: Option<String>,
    pub batch_id: Option<String>,
    pub batch_label: Option<String>,
    pub title: String,
    pub artist: String,
    pub state: TransferState,
    /// Progress percentage in `0.0..=100.0`.
    pub progress: f64,
    pub speed_bps: f64,
    pub size_bytes: u64,
    pub transferred_bytes: u64,
    pub error: Option<String>,
    pub skip_reason: Option<String>,
    pub candidate_count: Option<u32>,
    pub can_cancel: bool,
    pub needs_attention: bool,
    pub is_active: bool,
}

/// Live snapshot of all server transfers tracked over `WS /api/downloads/updates`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TransferSnapshot {
    pub connected: bool,
    /// How many complete lists came. What was said before the last one may be lost.
    pub lists: u32,
    pub items: Vec<TransferItem>,
    /// The same downloads as the list shows them, in its order.
    pub cards: Vec<TransferCard>,
    /// How the last look at the library ended that did not find every song, by the key of the
    /// card, since [`TransfersClient::forget_looks`].
    pub looks: HashMap<String, LookEnd>,
    /// The songs still on their way.
    pub active_count: u32,
    /// The cards that wait for their listener.
    pub needs_attention_count: u32,
}

/// Discrete events emitted by [`TransfersClient`] as frames arrive from `/api/downloads/updates`.
#[derive(Debug, Clone)]
pub enum TransferEvent {
    /// Retained for compatibility; live snapshots are delivered via [`TransfersClient::subscribe_snapshot`]
    /// rather than pushed onto the discrete `events_tx` broadcast channel so rapid progress ticks
    /// cannot overflow discrete events.
    Snapshot(TransferSnapshot),
    Imported {
        item: String,
        title: String,
        batch_id: Option<String>,
    },
    AcquireAndPlay(AcquireAndPlayEvent),
    AutoDownload(AutoDownloadEvent),
    RevisionsSync {
        server_epoch: String,
        revisions: DomainRevisions,
    },
    DomainChanged {
        domain: StateDomain,
        rev: u64,
        curation_patch: Option<CurationPatch>,
        resource_id: Option<String>,
    },
    DiscoveryProgress(Box<DiscoveryProgress>),
    Notification {
        notification: Box<UserNotificationDto>,
        rev: u64,
    },
}

#[derive(Default)]
struct TransfersInner {
    /// Whose downloads these are.
    account: Option<SoulbeetAuth>,
    one_star: Arc<OneStarRule>,
    connected: bool,
    /// Asked to stay away from the server. Its rows are kept, but nobody sees them.
    is_offline: bool,
    lists: u32,
    raw_rows: HashMap<String, DownloadProgress>,
    reported_imported: HashSet<String>,
    looks: LooksSeen,
}

impl TransfersInner {
    /// Forgets the downloads. The rule about one star is the one the whole app asks, so it stays.
    fn start_over(&mut self, account: Option<SoulbeetAuth>) {
        *self = Self {
            account,
            one_star: self.one_star.clone(),
            ..Self::default()
        };
    }

    fn snapshot(&mut self) -> TransferSnapshot {
        if self.is_offline {
            return TransferSnapshot::default();
        }
        let cards = transfer_cards(self.raw_rows.values());
        let looks = (cards.iter())
            .filter_map(|card| {
                let (check, last) = (card.check(), card.last_check());
                let end = (self.looks).see(&card.key, check, last, card.cut_short())?;
                Some((card.key.clone(), end))
            })
            .collect();
        let items: Vec<TransferItem> = (cards.iter())
            .flat_map(|card| (card.rows.iter()).map(|row| map_transfer_item(row, card.is_album)))
            .collect();
        let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        TransferSnapshot {
            connected: self.connected,
            lists: self.lists,
            active_count: count(items.iter().filter(|item| item.is_active).count()),
            needs_attention_count: count(attention_count(&cards)),
            items,
            cards,
            looks,
        }
    }
}

/// Live client for Soulbeet's `/api/downloads/updates` WebSocket and transfer/account actions.
pub struct TransfersClient {
    http: Client,
    soulbeet_base_url: Option<String>,
    soulbeet_auth: Arc<RwLock<Option<SoulbeetAuth>>>,
    inner: Arc<RwLock<TransfersInner>>,
    snapshot_tx: watch::Sender<TransferSnapshot>,
    events_tx: broadcast::Sender<TransferEvent>,
    tasks: Arc<StdMutex<Vec<JoinHandle<()>>>>,
    cancel_tx: Arc<StdMutex<Option<watch::Sender<bool>>>>,
    conn_gen: Arc<AtomicU64>,
    connect_op_lock: TokioMutex<()>,
    one_star: Arc<OneStarRule>,
}

impl TransfersClient {
    pub fn new(
        http: Client,
        soulbeet_base_url: Option<String>,
        soulbeet_auth: Arc<RwLock<Option<SoulbeetAuth>>>,
    ) -> Self {
        let (snapshot_tx, _) = watch::channel(TransferSnapshot::default());
        let (events_tx, _) = broadcast::channel(EVENT_BROADCAST_CAPACITY);
        Self {
            http,
            soulbeet_base_url,
            soulbeet_auth,
            inner: Arc::new(RwLock::new(TransfersInner::default())),
            snapshot_tx,
            events_tx,
            tasks: Arc::new(StdMutex::new(Vec::new())),
            cancel_tx: Arc::new(StdMutex::new(None)),
            conn_gen: Arc::new(AtomicU64::new(0)),
            connect_op_lock: TokioMutex::new(()),
            one_star: Arc::default(),
        }
    }

    /// Learns here whether a change of this setting would be heard of.
    pub(crate) fn with_one_star(mut self, one_star: Arc<OneStarRule>) -> Self {
        self.inner = Arc::new(RwLock::new(TransfersInner {
            one_star: one_star.clone(),
            ..Default::default()
        }));
        self.one_star = one_star;
        self
    }

    pub fn subscribe_snapshot(&self) -> watch::Receiver<TransferSnapshot> {
        self.snapshot_tx.subscribe()
    }

    pub fn subscribe_events(&self) -> broadcast::Receiver<TransferEvent> {
        self.events_tx.subscribe()
    }

    pub async fn snapshot(&self) -> TransferSnapshot {
        self.inner.write().await.snapshot()
    }

    /// The songs on the list, to find those a catalog names.
    pub async fn listed_songs(&self) -> ListedSongs {
        ListedSongs::of(self.inner.read().await.raw_rows.values())
    }

    /// Connects to `ws(s)://<soulbeet_base_url>/api/downloads/updates?snapshot=true` and runs a
    /// supervised reconnect loop with exponential backoff until `disconnect()` or `Drop`.
    pub async fn connect(&self) -> CoreResult<()> {
        let base = self
            .soulbeet_base_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or(CoreError::NotConfigured("soulbeet_base_url"))?;
        let ws_base = http_to_ws_url(base, "/api/downloads/updates")?;
        let mut ws_url = Url::parse(&ws_base)?;
        ws_url
            .query_pairs_mut()
            .append_pair("snapshot", "true")
            .append_pair("events", "true")
            .append_pair("notifications", "true");

        let gen = {
            let _op_guard = self.connect_op_lock.lock().await;
            self.abort_sync();
            let account = self.soulbeet_auth.read().await.clone();
            let mut st = self.inner.write().await;
            // The server sends only what is not over, so the rest stays for the same account.
            if st.account != account {
                st.start_over(account);
            }
            st.connected = false;
            st.is_offline = false;
            let _ = self.snapshot_tx.send(st.snapshot());
            self.conn_gen.fetch_add(1, Ordering::SeqCst) + 1
        };

        let dial_result = dial_transfers_ws(&ws_url, &self.soulbeet_auth).await;

        let _op_guard = self.connect_op_lock.lock().await;
        if self.conn_gen.load(Ordering::SeqCst) != gen {
            return Err(CoreError::WebSocket(
                "transfers connect cancelled".to_string(),
            ));
        }

        let (initial_conn, initial_err) = match dial_result {
            Ok(stream) => {
                let snap = {
                    let mut st = self.inner.write().await;
                    st.connected = true;
                    st.snapshot()
                };
                let _ = self.snapshot_tx.send(snap);
                (Some(stream), None)
            }
            Err(err @ CoreError::ServerHttp { status: 401 | 403, .. }) => {
                return Err(err);
            }
            Err(err) => (None, Some(err)),
        };

        let (cancel_tx, mut cancel_rx) = watch::channel(false);
        let soulbeet_auth = self.soulbeet_auth.clone();
        let inner = self.inner.clone();
        let snapshot_tx = self.snapshot_tx.clone();
        let events_tx = self.events_tx.clone();
        let conn_gen = self.conn_gen.clone();
        let one_star = self.one_star.clone();

        let had_initial_failure = initial_conn.is_none();
        let supervisor_task = tokio::spawn(async move {
            let mut current_conn = initial_conn;
            let mut backoff = INITIAL_RECONNECT_BACKOFF;

            if had_initial_failure {
                tokio::select! {
                    _ = cancel_rx.changed() => return,
                    _ = tokio::time::sleep(backoff) => {}
                }
                backoff = (backoff * 2).min(MAX_RECONNECT_BACKOFF);
            }

            loop {
                if *cancel_rx.borrow() || conn_gen.load(Ordering::SeqCst) != gen {
                    break;
                }

                let ws_stream = match current_conn.take() {
                    Some(stream) => stream,
                    None => {
                        let dial = tokio::select! {
                            _ = cancel_rx.changed() => break,
                            res = dial_transfers_ws(&ws_url, &soulbeet_auth) => res,
                        };
                        match dial {
                            Ok(stream) => {
                                if conn_gen.load(Ordering::SeqCst) != gen {
                                    break;
                                }
                                let snap = {
                                    let mut st = inner.write().await;
                                    st.connected = true;
                                    st.snapshot()
                                };
                                let _ = snapshot_tx.send(snap);
                                stream
                            }
                            Err(CoreError::ServerHttp {
                                status: 401 | 403, ..
                            }) => {
                                tracing::warn!(
                                    "Transfers WS rejected with HTTP 401/403; stopping reconnect loop"
                                );
                                break;
                            }
                            Err(err) => {
                                tracing::debug!(
                                    "Transfers WS dial failed ({err}); retrying in {}s",
                                    backoff.as_secs()
                                );
                                tokio::select! {
                                    _ = cancel_rx.changed() => break,
                                    _ = tokio::time::sleep(backoff) => {}
                                }
                                backoff = (backoff * 2).min(MAX_RECONNECT_BACKOFF);
                                continue;
                            }
                        }
                    }
                };

                let connected_at = Instant::now();
                run_single_connection(
                    ws_stream,
                    gen,
                    &conn_gen,
                    &inner,
                    &snapshot_tx,
                    &events_tx,
                    &mut cancel_rx,
                )
                .await;
                one_star.line_lost(gen);

                if conn_gen.load(Ordering::SeqCst) == gen {
                    let snap = {
                        let mut st = inner.write().await;
                        st.connected = false;
                        st.snapshot()
                    };
                    let _ = snapshot_tx.send(snap);
                }

                if *cancel_rx.borrow() || conn_gen.load(Ordering::SeqCst) != gen {
                    break;
                }

                if connected_at.elapsed() >= HEALTHY_CONNECTION_RESET {
                    backoff = INITIAL_RECONNECT_BACKOFF;
                }

                tokio::select! {
                    _ = cancel_rx.changed() => break,
                    _ = tokio::time::sleep(backoff) => {}
                }
                backoff = (backoff * 2).min(MAX_RECONNECT_BACKOFF);
            }
        });

        {
            let mut guard = self
                .cancel_tx
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            *guard = Some(cancel_tx);
        }
        {
            let mut tasks = self
                .tasks
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            for handle in tasks.drain(..) {
                handle.abort();
            }
            *tasks = vec![supervisor_task];
        }

        if let Some(err) = initial_err {
            return Err(err);
        }
        Ok(())
    }

    /// Ends the connection and forgets the downloads.
    pub async fn disconnect(&self) {
        let _op_guard = self.connect_op_lock.lock().await;
        self.abort_sync();
        let mut st = self.inner.write().await;
        st.start_over(None);
        let _ = self.snapshot_tx.send(st.snapshot());
    }

    /// Synchronously cancels the reconnect supervisor and aborts active socket tasks without
    /// waiting on async locks (used by `SoulbeetCore::set_offline_only(true)`).
    /// Returns the newly claimed generation so `finish_offline_disconnect` can clear
    /// `connected = false` without touching a newer `connect()` session.
    pub(crate) fn abort_sync(&self) -> u64 {
        let gen = self.conn_gen.fetch_add(1, Ordering::SeqCst) + 1;
        self.one_star.lines_ended(gen);
        {
            let mut guard = self
                .cancel_tx
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(tx) = guard.take() {
                let _ = tx.send(true);
            }
        }
        {
            let mut tasks = self
                .tasks
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            for handle in tasks.drain(..) {
                handle.abort();
            }
        }
        gen
    }

    pub(crate) async fn finish_offline_disconnect(&self, aborted_gen: u64) {
        let _op_guard = self.connect_op_lock.lock().await;
        if self.conn_gen.load(Ordering::SeqCst) != aborted_gen {
            return;
        }
        let mut st = self.inner.write().await;
        st.connected = false;
        // Those that are over are back with the next connection of their account.
        st.is_offline = true;
        st.raw_rows.retain(|_, row| !row.in_flight());
        let _ = self.snapshot_tx.send(st.snapshot());
    }

    /// Stops the downloads of `items`, one after the other. Tells why the server refused one, if
    /// it did.
    pub async fn stop_downloads(&self, items: &[String]) -> CoreResult<()> {
        let asked: Vec<DownloadProgress> = {
            let rows = &self.inner.read().await.raw_rows;
            items
                .iter()
                .filter_map(|item| rows.get(item).cloned())
                .collect()
        };
        let mut stopped = Ok(());
        for row in asked {
            // It can end while the songs before it are stopped. The list can also be emptied by
            // then, so a missing song has not ended.
            let row = match self.inner.read().await.raw_rows.get(&row.item) {
                Some(now) if !can_stop(now) => continue,
                Some(now) => now.clone(),
                None => row,
            };
            let answer = self.cancel_download(&row.id, &row.source, row.backend.as_deref());
            if let Err(refused) = answer.await {
                stopped = Err(refused);
            }
        }
        stopped
    }

    /// Cancels an active transfer on the server (`POST /api/downloads/cancel`).
    async fn cancel_download(
        &self,
        id: &str,
        source: &str,
        backend: Option<&str>,
    ) -> CoreResult<()> {
        if id.trim().is_empty() || source.trim().is_empty() {
            return Err(CoreError::InvalidInput(
                "transfer id and source must not be empty".to_string(),
            ));
        }
        let url = self.endpoint_url("/api/downloads/cancel")?;
        let body = json!({
            "req": {
                "id": id,
                "source": source,
                "backend": backend,
            }
        });
        self.post_unit(&url, &body).await
    }

    /// Loads Match Picker candidates for a skipped import (`POST /api/downloads/import-choices`).
    pub async fn fetch_import_choices(&self, item: &str) -> CoreResult<MatchChoices> {
        if item.trim().is_empty() {
            return Err(CoreError::InvalidInput(
                "item key must not be empty".to_string(),
            ));
        }
        let url = self.endpoint_url("/api/downloads/import-choices")?;
        let resp = self
            .authorized_post(&url)
            .await
            .json(&json!({ "item": item }))
            .send()
            .await?;
        if !resp.status().is_success() {
            return Err(self.import_refused(item, resp).await);
        }
        Ok(resp.json::<MatchChoices>().await?)
    }

    /// What the server recorded about a download (`POST /api/downloads/diagnostics`).
    pub async fn job_diagnostics(&self, job_id: &str) -> CoreResult<JobDiagnostics> {
        let url = self.endpoint_url("/api/downloads/diagnostics")?;
        let body = json!({ "job_id": job_id });
        let resp = self.authorized_post(&url).await.json(&body).send().await?;
        if !resp.status().is_success() {
            let status = resp.status().as_u16();
            return Err(transfer_refused(
                status,
                &resp.text().await.unwrap_or_default(),
            ));
        }
        Ok(resp.json().await?)
    }

    /// Resolves a skipped or failed import (`POST /api/downloads/retry-import`).
    pub async fn resolve_import_choice(
        &self,
        item: &str,
        choice: ImportChoice,
    ) -> CoreResult<()> {
        if item.trim().is_empty() {
            return Err(CoreError::InvalidInput(
                "item key must not be empty".to_string(),
            ));
        }
        // One that is on its way already says what becomes of it.
        if !self.update_rows(|rows| begin_import(rows, item)).await {
            return Ok(());
        }
        let answer = self.retry_import(item, choice).await;
        if answer.is_err() {
            self.update_rows(|rows| undo_import(rows, item)).await;
        }
        answer
    }

    async fn retry_import(&self, item: &str, choice: ImportChoice) -> CoreResult<()> {
        let url = self.endpoint_url("/api/downloads/retry-import")?;
        let body = json!({
            "item": item,
            "choice": choice,
        });
        let resp = self.authorized_post(&url).await.json(&body).send().await?;
        if !resp.status().is_success() {
            return Err(match self.import_refused(item, resp).await {
                CoreError::TransferRefused { reason, gone } => CoreError::TransferRefused {
                    reason: reason.of_choice(&choice),
                    gone,
                },
                error => error,
            });
        }
        Ok(())
    }

    /// Nothing more is offered on a row whose download the server no longer keeps.
    async fn import_refused(&self, item: &str, resp: reqwest::Response) -> CoreError {
        let status = resp.status().as_u16();
        let error = transfer_refused(status, &resp.text().await.unwrap_or_default());
        if matches!(error, CoreError::TransferRefused { gone: true, .. }) {
            self.update_rows(|rows| apply_discard(rows, item, &DiscardReply::Gone))
                .await;
        }
        error
    }

    /// Looks in the library again for those of `items` it did not list after their import
    /// (`POST /api/downloads/check-library`). Asked twice, the server looks once.
    pub async fn check_library(&self, items: &[String]) -> CoreResult<()> {
        let looks = self.update_rows(|rows| begin_check(rows, items)).await;
        if looks.is_empty() {
            return Ok(());
        }
        let answer = self.look_again(&looks).await;
        self.update_rows(|rows| match answer {
            Ok(Some(answer)) => {
                apply_check(rows, answer);
                Ok(())
            }
            // The rows say so in place of their button.
            Ok(None) => {
                note_checks(rows, false);
                Ok(())
            }
            Err(error) => {
                undo_check(rows, &looks);
                Err(error)
            }
        })
        .await
    }

    /// The list was opened anew, so it tells no more how the looks before it ended.
    pub async fn forget_looks(&self) {
        let mut st = self.inner.write().await;
        st.looks = LooksSeen::default();
        let _ = self.snapshot_tx.send(st.snapshot());
    }

    /// None from a server that is too old to look again.
    async fn look_again(&self, looks: &[LibraryLook]) -> CoreResult<Option<LibraryLookAnswer>> {
        let url = self.endpoint_url("/api/downloads/check-library")?;
        let mut answer = LibraryLookAnswer::default();
        for looks in looks.chunks(MAX_LIBRARY_LOOKS) {
            let body = json!({ "looks": looks });
            let resp = self.authorized_post(&url).await.json(&body).send().await?;
            let status = resp.status();
            if matches!(status.as_u16(), 404 | 405) {
                return Ok(None);
            }
            if !status.is_success() {
                let body = resp.text().await.unwrap_or_default();
                return Err(transfer_refused(status.as_u16(), &body));
            }
            answer.join(resp.json().await?);
        }
        Ok(Some(answer))
    }

    /// Takes those of `items` that are finished history off the list, and returns how many. The
    /// server is not asked: it keeps no list of them, and every kept download stays kept.
    pub async fn clear_history(&self, items: &[String]) -> u32 {
        let cleared = self.update_rows(|rows| clear_history(rows, items)).await;
        u32::try_from(cleared).unwrap_or(u32::MAX)
    }

    /// Takes those of `items` off the list that ended with nothing kept, such as failed downloads,
    /// and returns how many. The server is not asked.
    pub async fn dismiss(&self, items: &[String]) -> u32 {
        let dismissed = self.update_rows(|rows| dismiss_rows(rows, items)).await;
        u32::try_from(dismissed).unwrap_or(u32::MAX)
    }

    /// Asks what discarding the download kept for `item` would delete
    /// (`POST /api/downloads/discard-preview`).
    pub async fn preview_discard(&self, item: &str) -> CoreResult<DiscardReply> {
        let url = self.endpoint_url("/api/downloads/discard-preview")?;
        let body = json!({ "item": item });
        let resp = self.authorized_post(&url).await.json(&body).send().await?;
        if !resp.status().is_success() {
            return self.discard_refused(item, resp).await;
        }
        Ok(DiscardReply::Review(resp.json().await?))
    }

    /// Discards the download kept for `item` as its listener reviewed it, `scope` being the
    /// preview's (`POST /api/downloads/discard-files`).
    pub async fn discard_downloads(&self, item: &str, scope: &str) -> CoreResult<DiscardReply> {
        let url = self.endpoint_url("/api/downloads/discard-files")?;
        let body = json!({ "item": item, "scope": scope });
        let resp = match self.authorized_post(&url).await.json(&body).send().await {
            Ok(resp) => resp,
            // The request never left.
            Err(e) if e.is_connect() => return Err(e.into()),
            Err(_) => return Ok(DiscardReply::Unconfirmed),
        };
        if resp.status().is_server_error() {
            return Ok(DiscardReply::Unconfirmed);
        }
        if !resp.status().is_success() {
            return self.discard_refused(item, resp).await;
        }
        let Ok(outcome) = resp.json::<DiscardOutcome>().await else {
            return Ok(DiscardReply::Unconfirmed);
        };
        let reply = DiscardReply::from(outcome);
        self.update_rows(|rows| apply_discard(rows, item, &reply))
            .await;
        Ok(reply)
    }

    /// A server without the reviewed discard answers 404 or 405. Nothing else is tried on it: its
    /// own discard deletes unseen.
    async fn discard_refused(
        &self,
        item: &str,
        resp: reqwest::Response,
    ) -> CoreResult<DiscardReply> {
        let status = resp.status().as_u16();
        let body = resp.text().await.unwrap_or_default();
        match status {
            404 | 405 => Ok(DiscardReply::Unsupported),
            409 if refusal_kept(&body) == Some(KeptImport::Gone) => {
                self.update_rows(|rows| apply_discard(rows, item, &DiscardReply::Gone))
                    .await;
                Ok(DiscardReply::Gone)
            }
            _ => Err(transfer_refused(status, &body)),
        }
    }

    async fn update_rows<T>(
        &self,
        change: impl FnOnce(&mut HashMap<String, DownloadProgress>) -> T,
    ) -> T {
        let mut guard = self.inner.write().await;
        let st = &mut *guard;
        let changed = change(&mut st.raw_rows);
        let rows = &st.raw_rows;
        st.reported_imported.retain(|item| rows.contains_key(item));
        let imported = collect_newly_imported(st);
        let _ = self.snapshot_tx.send(st.snapshot());
        for event in imported {
            let _ = self.events_tx.send(event);
        }
        changed
    }

    /// Changes the authenticated user's password via `POST /api/users/password`.
    ///
    /// Because changing the password invalidates prior session tokens and renews the caller's
    /// session via `Set-Cookie: auth_token=...`, this method updates the in-memory `SoulbeetAuth`
    /// cookie when a renewed token is returned and returns `Ok(Some(new_token))` so callers can
    /// persist it to disk.
    pub async fn change_password(
        &self,
        current_password: &str,
        new_password: &str,
    ) -> CoreResult<Option<String>> {
        if current_password.is_empty() {
            return Err(CoreError::InvalidInput(
                "Current password is required.".to_string(),
            ));
        }
        if new_password.is_empty() {
            return Err(CoreError::InvalidInput(
                "New password cannot be empty.".to_string(),
            ));
        }
        let url = self.endpoint_url("/api/users/password")?;
        let resp = self
            .authorized_post(&url)
            .await
            .json(&json!({
                "current_password": current_password,
                "password": new_password,
            }))
            .send()
            .await?;
        let status = resp.status();
        let renewed_token = extract_auth_cookie_from_headers(resp.headers());
        if !status.is_success() {
            let body = extract_server_error(&resp.text().await.unwrap_or_default());
            return Err(CoreError::ServerHttp {
                status: status.as_u16(),
                body,
            });
        }
        if let Some(ref token) = renewed_token {
            // `POST /api/users/password` bumps `credentials_version`, revoking prior
            // Bearer JWTs as well as old session cookies. Always adopt the renewed
            // session token so subsequent HTTP and WebSocket calls stay authenticated.
            let renewed = Some(SoulbeetAuth::SessionCookie(token.clone()));
            let mut auth_guard = self.soulbeet_auth.write().await;
            self.inner.write().await.account = renewed.clone();
            *auth_guard = renewed;
        }
        Ok(renewed_token)
    }

    fn endpoint_url(&self, path: &str) -> CoreResult<String> {
        let base = self
            .soulbeet_base_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or(CoreError::NotConfigured("soulbeet_base_url"))?;
        Ok(format!("{}{path}", base.trim_end_matches('/')))
    }

    async fn authorized_post(&self, url: &str) -> reqwest::RequestBuilder {
        self.authorized(self.http.post(url)).await
    }

    async fn authorized(&self, req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        let req = req.header("Accept", "application/json");
        match self.soulbeet_auth.read().await.as_ref() {
            Some(auth) => {
                let (name, val) = auth.header_name_and_value();
                req.header(name, val)
            }
            None => req,
        }
    }

    async fn post_unit(&self, url: &str, body: &Value) -> CoreResult<()> {
        let resp = self.authorized_post(url).await.json(body).send().await?;
        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(transfer_refused(status.as_u16(), &body));
        }
        Ok(())
    }
}

impl Drop for TransfersClient {
    fn drop(&mut self) {
        self.conn_gen.fetch_add(1, Ordering::SeqCst);
        {
            let mut guard = self
                .cancel_tx
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(tx) = guard.take() {
                let _ = tx.send(true);
            }
        }
        {
            let mut tasks = self
                .tasks
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            for handle in tasks.drain(..) {
                handle.abort();
            }
        }
    }
}

async fn dial_transfers_ws(
    ws_url: &Url,
    soulbeet_auth: &Arc<RwLock<Option<SoulbeetAuth>>>,
) -> CoreResult<TransfersWsStream> {
    let mut request = ws_url
        .as_str()
        .into_client_request()
        .map_err(|e| CoreError::WebSocket(e.to_string()))?;
    if let Some(auth) = soulbeet_auth.read().await.as_ref() {
        let (name, value) = auth.header_name_and_value();
        let header_name = HeaderName::from_bytes(name.as_bytes())
            .map_err(|e| CoreError::WebSocket(e.to_string()))?;
        let header_value =
            HeaderValue::from_str(&value).map_err(|e| CoreError::WebSocket(e.to_string()))?;
        request.headers_mut().insert(header_name, header_value);
    }

    crate::ensure_tls_provider();
    let (ws_stream, _) = tokio::time::timeout(
        DIAL_TIMEOUT,
        tokio_tungstenite::connect_async(request),
    )
    .await
    .map_err(|_| CoreError::WebSocket("transfers websocket handshake timed out".to_string()))?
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

async fn run_single_connection(
    ws_stream: TransfersWsStream,
    gen: u64,
    conn_gen: &Arc<AtomicU64>,
    inner: &Arc<RwLock<TransfersInner>>,
    snapshot_tx: &watch::Sender<TransferSnapshot>,
    events_tx: &broadcast::Sender<TransferEvent>,
    cancel_rx: &mut watch::Receiver<bool>,
) {
    let one_star = inner.read().await.one_star.clone();
    let (mut ws_sink, mut ws_source) = ws_stream.split();
    let mut ping_ticker = tokio::time::interval(PING_INTERVAL);
    ping_ticker.tick().await;
    let read_deadline = tokio::time::sleep(READ_LIVENESS_TIMEOUT);
    tokio::pin!(read_deadline);

    loop {
        if *cancel_rx.borrow() || conn_gen.load(Ordering::SeqCst) != gen {
            break;
        }

        tokio::select! {
            _ = cancel_rx.changed() => break,
            _ = &mut read_deadline => {
                tracing::warn!(
                    timeout_secs = READ_LIVENESS_TIMEOUT.as_secs(),
                    "Transfers WS read liveness timeout elapsed; closing half-open socket"
                );
                break;
            }
            _ = ping_ticker.tick() => {
                let send_res = tokio::time::timeout(
                    WS_WRITE_TIMEOUT,
                    ws_sink.send(Message::Ping(Vec::new().into())),
                )
                .await;
                if !matches!(send_res, Ok(Ok(()))) {
                    break;
                }
            }
            maybe_frame = ws_source.next() => {
                let Some(Ok(msg)) = maybe_frame else {
                    break;
                };
                read_deadline
                    .as_mut()
                    .reset(Instant::now() + READ_LIVENESS_TIMEOUT);
                one_star.line_heard(gen);
                match msg {
                    Message::Ping(payload) => {
                        let _ = tokio::time::timeout(
                            WS_WRITE_TIMEOUT,
                            ws_sink.send(Message::Pong(payload)),
                        )
                        .await;
                    }
                    Message::Pong(_) => {}
                    Message::Close(_) => break,
                    Message::Text(text) => {
                        match serde_json::from_str::<DownloadEvent>(&text) {
                            Ok(event) => {
                                handle_download_event(
                                    event,
                                    gen,
                                    conn_gen,
                                    inner,
                                    snapshot_tx,
                                    events_tx,
                                )
                                .await;
                            }
                            Err(err) => {
                                tracing::warn!("Failed to decode transfers WS text frame: {err}");
                            }
                        }
                    }
                    Message::Binary(bytes) => {
                        match serde_json::from_slice::<DownloadEvent>(&bytes) {
                            Ok(event) => {
                                handle_download_event(
                                    event,
                                    gen,
                                    conn_gen,
                                    inner,
                                    snapshot_tx,
                                    events_tx,
                                )
                                .await;
                            }
                            Err(err) => {
                                tracing::warn!("Failed to decode transfers WS binary frame: {err}");
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

async fn handle_download_event(
    event: DownloadEvent,
    gen: u64,
    conn_gen: &Arc<AtomicU64>,
    inner: &Arc<RwLock<TransfersInner>>,
    snapshot_tx: &watch::Sender<TransferSnapshot>,
    events_tx: &broadcast::Sender<TransferEvent>,
) {
    match event {
        DownloadEvent::Snapshot(rows) => {
            let (snap, imported_events) = {
                let mut st = inner.write().await;
                if conn_gen.load(Ordering::SeqCst) != gen {
                    return;
                }
                apply_snapshot(&mut st.raw_rows, rows);
                st.lists = st.lists.wrapping_add(1);
                let imported = collect_newly_imported(&mut st);
                let snap = st.snapshot();
                (snap, imported)
            };
            let _ = snapshot_tx.send(snap);
            for ev in imported_events {
                let _ = events_tx.send(ev);
            }
        }
        DownloadEvent::Progress(rows) => {
            let (snap, imported_events) = {
                let mut st = inner.write().await;
                if conn_gen.load(Ordering::SeqCst) != gen {
                    return;
                }
                for row in rows {
                    if row.in_flight() {
                        st.reported_imported.remove(&row.item);
                    }
                    st.raw_rows.insert(row.item.clone(), row);
                }
                let imported = collect_newly_imported(&mut st);
                let snap = st.snapshot();
                (snap, imported)
            };
            let _ = snapshot_tx.send(snap);
            for ev in imported_events {
                let _ = events_tx.send(ev);
            }
        }
        DownloadEvent::Replaced {
            previous_item,
            entry,
        } => {
            let (snap, imported_events) = {
                let mut st = inner.write().await;
                if conn_gen.load(Ordering::SeqCst) != gen {
                    return;
                }
                st.raw_rows.remove(&previous_item);
                st.reported_imported.remove(&previous_item);
                let entry = *entry;
                if entry.in_flight() {
                    st.reported_imported.remove(&entry.item);
                }
                st.raw_rows.insert(entry.item.clone(), entry);
                let imported = collect_newly_imported(&mut st);
                let snap = st.snapshot();
                (snap, imported)
            };
            let _ = snapshot_tx.send(snap);
            for ev in imported_events {
                let _ = events_tx.send(ev);
            }
        }
        DownloadEvent::AcquireAndPlay(ev) => {
            let _ = events_tx.send(TransferEvent::AcquireAndPlay(ev));
        }
        DownloadEvent::AutoDownload(ev) => {
            let _ = events_tx.send(TransferEvent::AutoDownload(ev));
        }
        DownloadEvent::Hello {
            server_epoch,
            revisions,
            checks_library,
            ..
        } => {
            let snap = {
                let mut st = inner.write().await;
                if conn_gen.load(Ordering::SeqCst) != gen {
                    return;
                }
                note_checks(&mut st.raw_rows, checks_library);
                st.snapshot()
            };
            let _ = snapshot_tx.send(snap);
            inner.read().await.one_star.line_opened(gen);
            let _ = events_tx.send(TransferEvent::RevisionsSync {
                server_epoch,
                revisions,
            });
        }
        DownloadEvent::DomainChanged {
            domain,
            rev,
            curation_patch,
            resource_id,
        } => {
            if domain == StateDomain::Settings {
                inner.read().await.one_star.may_have_changed();
            }
            let _ = events_tx.send(TransferEvent::DomainChanged {
                domain,
                rev,
                curation_patch,
                resource_id,
            });
        }
        DownloadEvent::DiscoveryProgress(progress) => {
            let _ = events_tx.send(TransferEvent::DiscoveryProgress(progress));
        }
        DownloadEvent::Notification { notification, rev } => {
            let _ = events_tx.send(TransferEvent::Notification { notification, rev });
        }
        DownloadEvent::LibraryImport(_)
        | DownloadEvent::Build(_)
        | DownloadEvent::LibraryCareProgress(_) => {}
    }
}

fn collect_newly_imported(st: &mut TransfersInner) -> Vec<TransferEvent> {
    let mut newly_imported = Vec::new();
    for (key, row) in &st.raw_rows {
        let in_library =
            row.state == DownloadState::Imported && row.index == Some(IndexState::Listed);
        if in_library && st.reported_imported.insert(key.clone()) {
            let same_batch = |other: &&DownloadProgress| {
                row.batch_id.is_some() && other.batch_id == row.batch_id
            };
            let in_album = st.raw_rows.values().filter(same_batch).nth(1).is_some();
            let (artist, title) = song_name(row, in_album);
            let display_title = if artist.is_empty() {
                title
            } else {
                format!("{artist} - {title}")
            };
            newly_imported.push(TransferEvent::Imported {
                item: key.clone(),
                title: display_title,
                batch_id: row.batch_id.clone(),
            });
        }
    }
    newly_imported
}

pub(crate) fn map_transfer_item(row: &DownloadProgress, in_album: bool) -> TransferItem {
    let (artist, title) = song_name(row, in_album);
    let state = TransferState::from(song_status(row));

    let (skip_reason, candidate_count) = match row.skip {
        Some(SkipKind::NoMatch { candidates }) => (Some("no_match".to_string()), candidates),
        Some(SkipKind::AlreadyInLibrary) => (Some("already_in_library".to_string()), None),
        Some(SkipKind::NothingToImport) => (Some("nothing_to_import".to_string()), None),
        None => (None, None),
    };

    let error = row
        .error
        .clone()
        .or_else(|| match &row.state {
            DownloadState::Failed(msg) if !msg.trim().is_empty() => Some(msg.clone()),
            _ => None,
        })
        .or_else(|| match &row.index {
            Some(IndexState::Failed(f)) => Some(f.message.clone()),
            _ => None,
        })
        .map(|msg| clean_user_facing_error(&msg));

    TransferItem {
        id: row.id.clone(),
        item: row.item.clone(),
        source: row.source.clone(),
        backend: row.backend.clone(),
        batch_id: row.batch_id.clone(),
        batch_label: row.batch_label.clone(),
        title,
        artist,
        state,
        progress: row.percent.clamp(0.0, 100.0),
        speed_bps: row.speed.max(0.0),
        size_bytes: row.size,
        transferred_bytes: row.transferred,
        error,
        skip_reason,
        candidate_count,
        can_cancel: can_stop(row),
        needs_attention: matches!(
            state,
            TransferState::NeedsMatch | TransferState::NeedsAttention | TransferState::Failed
        ),
        is_active: is_active(row),
    }
}

fn clean_user_facing_error(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("beets found no matches.")
        || trimmed.eq_ignore_ascii_case("beets found no matches")
    {
        return "Could not match this release automatically. Choose a match or import it with its current tags."
            .to_string();
    }
    trimmed.to_string()
}

fn extract_auth_cookie_from_headers(headers: &reqwest::header::HeaderMap) -> Option<String> {
    for val in headers.get_all(reqwest::header::SET_COOKIE) {
        let Ok(raw) = val.to_str() else {
            continue;
        };
        let first_pair = raw.split(';').next().unwrap_or("").trim();
        if let Some(token) = first_pair.strip_prefix("auth_token=") {
            let cleaned = token.trim();
            if !cleaned.is_empty() {
                return Some(cleaned.to_string());
            }
        }
    }
    None
}

/// What a server function sent beside its error, from the body of the answer.
pub fn error_details(body: &str) -> Option<Value> {
    let mut answer: Value = serde_json::from_str(body).ok()?;
    Some(answer.pointer_mut("/data/ServerError/details")?.take())
}

/// Whether the import a request was refused for is still kept, from the refusal's body.
fn refusal_kept(body: &str) -> Option<KeptImport> {
    KeptImport::of(&error_details(body)?)
}

/// The body can be a page of a proxy, so only a refusal of the server's own is read.
fn transfer_refused(status: u16, body: &str) -> CoreError {
    match error_details(body).filter(|details| !details.is_null()) {
        Some(details) => CoreError::TransferRefused {
            reason: TransferRefusal::of(&details),
            gone: refusal_kept(body) == Some(KeptImport::Gone),
        },
        None => CoreError::ServerHttp {
            status,
            body: extract_server_error(body),
        },
    }
}

/// The server's own words. The `message` beside its `data` is a debug dump of the whole error.
fn extract_server_error(body: &str) -> String {
    let answer: Value = serde_json::from_str(body).unwrap_or_default();
    let said = match answer.get("data") {
        Some(_) => answer.pointer("/data/ServerError/message"),
        None => answer.get("message").or_else(|| answer.get("error")),
    };
    (said.and_then(Value::as_str).map(str::trim))
        .filter(|said| !said.is_empty())
        .unwrap_or("Request failed")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::ws::{Message as AxumWsMsg, WebSocket, WebSocketUpgrade};
    use axum::http::{header, StatusCode};
    use axum::response::IntoResponse;
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use shared::download::{LibraryCheck, MatchKind};
    use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};
    use shared::transfers::{history_items, CheckOffer, TransferSection};

    #[test]
    fn an_album_is_one_card_and_counts_once() {
        let mut raw = HashMap::new();
        let row1 = DownloadProgress::queued(
            "t-1".into(),
            "peer_a".into(),
            "Boards of Canada/Geogaddi/01 - Ready Lets Go.flac".into(),
            10_000,
        )
        .with_batch("batch-geo".into(), "Boards of Canada - Geogaddi".into())
        .with_state(DownloadState::ImportSkipped);
        let row1 = DownloadProgress {
            retryable: true,
            skip: Some(SkipKind::NoMatch {
                candidates: Some(3),
            }),
            ..row1
        };
        let row2 = DownloadProgress::queued(
            "t-2".into(),
            "peer_a".into(),
            "Boards of Canada/Geogaddi/02 - Music Is Math.flac".into(),
            20_000,
        )
        .with_batch("batch-geo".into(), "Boards of Canada - Geogaddi".into())
        .with_state(DownloadState::InProgress);
        let row2 = DownloadProgress {
            percent: 50.0,
            ..row2
        };
        raw.insert(row1.item.clone(), row1);
        raw.insert(row2.item.clone(), row2);

        let snap = TransfersInner {
            connected: true,
            raw_rows: raw,
            ..TransfersInner::default()
        }
        .snapshot();
        assert!(snap.connected);
        assert_eq!(snap.items.len(), 2);
        assert_eq!(snap.active_count, 1);
        assert_eq!(snap.needs_attention_count, 1);

        let [card] = &snap.cards[..] else {
            panic!("{:?}", snap.cards)
        };
        assert_eq!(card.key, "batch:batch-geo");
        assert_eq!(
            (card.artist.as_str(), card.title.as_str()),
            ("Boards of Canada", "Geogaddi")
        );
        // It waits for its listener although a song of it still downloads.
        assert_eq!(card.section(), TransferSection::NeedsMatch);
        let songs: Vec<(&str, TransferState)> = (snap.items.iter())
            .map(|i| (i.title.as_str(), i.state))
            .collect();
        assert_eq!(
            songs,
            [
                ("Ready Lets Go", TransferState::NeedsMatch),
                ("Music Is Math", TransferState::Downloading),
            ]
        );
    }

    #[test]
    fn the_catalog_finds_what_is_on_its_way_by_the_keys_the_core_gives_it() {
        use crate::ffi::{keyed_album, FfiOnlineAlbumMatch, FfiStanding, FfiTransferSnapshot};
        let row = DownloadProgress {
            percent: 42.0,
            asked_album: Some(shared::download::AskedAlbum {
                artist: "Björn Åkers".into(),
                title: "Salt Lines".into(),
            }),
            ..DownloadProgress::queued("t-1".into(), "peer".into(), "x/01 Tide.flac".into(), 10)
                .with_batch("b1".into(), "Björn Åkers - Salt Lines".into())
                .with_state(DownloadState::InProgress)
        };
        let mut list = TransfersInner {
            connected: true,
            lists: 3,
            raw_rows: HashMap::from([(row.item.clone(), row)]),
            ..Default::default()
        };
        let shown = FfiTransferSnapshot::from(list.snapshot());
        assert_eq!(shown.lists, 3);
        let known = shown.on_its_way.unwrap();
        let getting = Some(&FfiStanding::Getting { percent: Some(42) });
        assert_eq!(known.requests.get("b1"), getting);
        let album = |artist: &str, title: &str| {
            keyed_album(FfiOnlineAlbumMatch {
                id: "7".into(),
                title: title.into(),
                artist: artist.into(),
                artist_id: None,
                release_date: None,
                cover_url: None,
                mbid: None,
                release_types: Vec::new(),
                track_count: None,
                provider: "deezer".into(),
                name_key: None,
                library_key: None,
            })
        };
        let found = |album: &FfiOnlineAlbumMatch| known.albums.get(album.name_key.as_ref()?);
        assert_eq!(found(&album("Bjorn Akers", "Salt lines")), getting);
        assert_eq!(found(&album("Hollow Pines", "Salt Lines")), None);
        assert_eq!(found(&album("", "Salt Lines")), None);
        assert_eq!(
            album("Björn Åkers", "Salt Lines (Deluxe Edition)").library_key,
            album("Bjorn Akers", "Salt Lines").library_key
        );
    }

    #[test]
    fn a_refused_song_keeps_the_reason_of_the_server() {
        use crate::ffi::{download_refusal, FfiTransferProblem};
        use shared::failure::{FailureCode, RetryAdvice, Stage};
        let why = shared::failure::Failure::new(
            FailureCode::TransferTimedOut,
            Stage::Transfer,
            RetryAdvice::OtherSource,
            "raw words",
        );
        let body = json!({ "data": { "ServerError": { "details": why } } }).to_string();
        let read = download_refusal(body).unwrap();
        assert_eq!(read.code, FailureCode::TransferTimedOut.as_str());
        assert_eq!(read.problem, FfiTransferProblem::TookTooLong);
        for other in ["<html>Bad gateway</html>", "{}", ""] {
            assert_eq!(download_refusal(other.into()), None, "{other}");
        }
    }

    #[tokio::test]
    async fn ws_receives_snapshot_and_imported_event_and_http_actions_work() {
        async fn ws_handler(ws: WebSocketUpgrade) -> impl IntoResponse {
            ws.on_upgrade(|mut socket: WebSocket| async move {
                let row = DownloadProgress::queued(
                    "dl-1".into(),
                    "peer1".into(),
                    "Artist/Album/01 - Song.flac".into(),
                    1024,
                )
                .with_batch("b1".into(), "Artist - Album".into())
                .with_state(DownloadState::InProgress);
                let snap_frame = serde_json::to_string(&DownloadEvent::Snapshot(vec![row])).unwrap();
                let _ = socket.send(AxumWsMsg::Text(snap_frame.into())).await;

                tokio::time::sleep(Duration::from_millis(20)).await;
                let imported = DownloadProgress {
                    index: Some(IndexState::Listed),
                    ..DownloadProgress::queued(
                        "dl-1".into(),
                        "peer1".into(),
                        "Artist/Album/01 - Song.flac".into(),
                        1024,
                    )
                    .with_batch("b1".into(), "Artist - Album".into())
                    .with_state(DownloadState::Imported)
                };
                let prog_frame =
                    serde_json::to_string(&DownloadEvent::Progress(vec![imported])).unwrap();
                let _ = socket.send(AxumWsMsg::Text(prog_frame.into())).await;
                tokio::time::sleep(Duration::from_millis(200)).await;
            })
        }

        async fn cancel_handler(Json(payload): Json<Value>) -> StatusCode {
            assert_eq!(payload["req"]["id"], "dl-1");
            assert_eq!(payload["req"]["source"], "peer1");
            StatusCode::OK
        }

        async fn choices_handler(Json(payload): Json<Value>) -> Json<MatchChoices> {
            assert_eq!(payload["item"], "Artist/Album/01 - Song.flac");
            Json(MatchChoices {
                kind: MatchKind::Album,
                candidates: vec![],
                missing_tags: false,
            })
        }

        async fn diagnostics_handler(Json(payload): Json<Value>) -> Json<JobDiagnostics> {
            assert_eq!(payload, json!({ "job_id": "job-1" }));
            Json(JobDiagnostics {
                job_id: "job-1".into(),
                state: "failed".into(),
                failure: None,
                attempts: vec![],
                search_stats: None,
                timeline: vec![],
            })
        }

        async fn retry_handler(Json(payload): Json<Value>) -> StatusCode {
            assert_eq!(payload["item"], "Artist/Album/01 - Song.flac");
            assert_eq!(payload["choice"], "AsIs");
            StatusCode::OK
        }

        async fn password_handler(Json(payload): Json<Value>) -> impl IntoResponse {
            assert_eq!(payload["current_password"], "old-pass");
            assert_eq!(payload["password"], "new-pass");
            (
                StatusCode::OK,
                [(
                    header::SET_COOKIE,
                    "auth_token=renewed-jwt-123; Path=/; HttpOnly",
                )],
                "null",
            )
        }

        let app = Router::new()
            .route("/api/downloads/updates", get(ws_handler))
            .route("/api/downloads/cancel", post(cancel_handler))
            .route("/api/downloads/import-choices", post(choices_handler))
            .route("/api/downloads/diagnostics", post(diagnostics_handler))
            .route("/api/downloads/retry-import", post(retry_handler))
            .route("/api/users/password", post(password_handler));

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let auth = Arc::new(RwLock::new(Some(SoulbeetAuth::SessionCookie(
            "initial-jwt".into(),
        ))));
        let client = TransfersClient::new(
            crate::test_http_client(),
            Some(format!("http://{addr}")),
            auth.clone(),
        );
        let mut events = client.subscribe_events();
        client.connect().await.unwrap();

        let mut saw_imported = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while tokio::time::Instant::now() < deadline {
            if let Ok(Ok(TransferEvent::Imported { title, .. })) =
                tokio::time::timeout(Duration::from_millis(500), events.recv()).await
            {
                assert_eq!(title, "Artist - Song");
                saw_imported = true;
                break;
            }
        }
        assert!(saw_imported, "expected Imported event from WS stream");
        assert_eq!(client.snapshot().await.lists, 1, "a change is no new list");

        client
            .cancel_download("dl-1", "peer1", Some("slskd"))
            .await
            .unwrap();
        let choices = client
            .fetch_import_choices("Artist/Album/01 - Song.flac")
            .await
            .unwrap();
        assert_eq!(choices.kind, MatchKind::Album);
        assert_eq!(client.job_diagnostics("job-1").await.unwrap().state, "failed");
        client
            .resolve_import_choice("Artist/Album/01 - Song.flac", ImportChoice::AsIs)
            .await
            .unwrap();
        let finished = ["Artist/Album/01 - Song.flac".to_string()];
        assert_eq!(client.clear_history(&finished).await, 1);
        assert!(client.snapshot().await.items.is_empty());

        let renewed = client
            .change_password("old-pass", "new-pass")
            .await
            .unwrap();
        assert_eq!(renewed.as_deref(), Some("renewed-jwt-123"));
        assert_eq!(
            *auth.read().await,
            Some(SoulbeetAuth::SessionCookie("renewed-jwt-123".into()))
        );

        client.disconnect().await;
        server.abort();
    }

    #[tokio::test]
    async fn change_password_replaces_revoked_bearer_auth_with_renewed_session_cookie() {
        async fn password_handler(
            headers: axum::http::HeaderMap,
            Json(payload): Json<Value>,
        ) -> impl IntoResponse {
            assert_eq!(
                headers
                    .get(header::AUTHORIZATION)
                    .and_then(|v| v.to_str().ok()),
                Some("Bearer old-revoked-jwt")
            );
            assert_eq!(payload["current_password"], "old-pass");
            assert_eq!(payload["password"], "new-pass");
            (
                StatusCode::OK,
                [(
                    header::SET_COOKIE,
                    "auth_token=fresh-session-jwt-456; Path=/; HttpOnly",
                )],
                "null",
            )
        }

        let app = Router::new().route("/api/users/password", post(password_handler));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let auth = Arc::new(RwLock::new(Some(SoulbeetAuth::Bearer(
            "old-revoked-jwt".into(),
        ))));
        let client = TransfersClient::new(
            crate::test_http_client(),
            Some(format!("http://{addr}")),
            auth.clone(),
        );

        let renewed = client
            .change_password("old-pass", "new-pass")
            .await
            .unwrap();
        assert_eq!(renewed.as_deref(), Some("fresh-session-jwt-456"));
        assert_eq!(
            *auth.read().await,
            Some(SoulbeetAuth::SessionCookie("fresh-session-jwt-456".into()))
        );

        server.abort();
    }

    #[tokio::test]
    async fn off_is_known_only_while_the_line_is_open_and_nothing_was_told_since() {
        fn hello() -> DownloadEvent {
            DownloadEvent::Hello {
                build_id: "b".into(),
                server_epoch: "e".into(),
                revisions: DomainRevisions::default(),
                checks_library: true,
            }
        }
        let (say, _) = broadcast::channel::<Option<DownloadEvent>>(8);
        let app = Router::new().route(
            "/api/downloads/updates",
            get({
                let say = say.clone();
                move |ws: WebSocketUpgrade| async move {
                    let mut said = say.subscribe();
                    ws.on_upgrade(move |mut socket: WebSocket| async move {
                        while let Ok(Some(event)) = said.recv().await {
                            let text = serde_json::to_string(&event).unwrap();
                            let _ = socket.send(AxumWsMsg::Text(text.into())).await;
                        }
                    })
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let rule = Arc::new(OneStarRule::default());
        let account = Arc::new(RwLock::new(Some(SoulbeetAuth::Bearer("first".into()))));
        let client = TransfersClient::new(
            crate::test_http_client(),
            Some(format!("http://{addr}")),
            account.clone(),
        )
        .with_one_star(rule.clone());
        let mut events = client.subscribe_events();
        let read_off = || rule.answered(rule.ask(), "u1", Some(false));
        client.connect().await.unwrap();
        read_off();
        assert_eq!(rule.known(), None, "the server has not greeted yet");

        say.send(Some(hello())).unwrap();
        assert!(matches!(events.recv().await, Ok(TransferEvent::RevisionsSync { .. })));
        assert_eq!(rule.known(), None, "read before the greeting");
        read_off();
        assert_eq!(rule.known(), Some(false));

        say.send(Some(DownloadEvent::DomainChanged {
            domain: StateDomain::Settings,
            rev: 1,
            curation_patch: None,
            resource_id: None,
        }))
        .unwrap();
        assert!(matches!(events.recv().await, Ok(TransferEvent::DomainChanged { .. })));
        assert_eq!(rule.known(), None);
        read_off();
        assert_eq!(rule.known(), Some(false));

        say.send(None).unwrap();
        let down = async {
            while rule.known().is_some() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        let down = tokio::time::timeout(Duration::from_secs(5), down).await;
        assert!(down.is_ok(), "the line is down");

        // Signed out and in again as somebody else.
        client.disconnect().await;
        *account.write().await = Some(SoulbeetAuth::Bearer("other".into()));
        client.connect().await.unwrap();
        say.send(Some(hello())).unwrap();
        while !matches!(events.recv().await, Ok(TransferEvent::RevisionsSync { .. })) {}
        read_off();
        assert_eq!(rule.known(), Some(false), "the new line tells about changes too");
        client.disconnect().await;
        server.abort();
    }

    fn finished_row(item: &str, state: DownloadState) -> DownloadProgress {
        DownloadProgress::queued(item.into(), "peer".into(), item.into(), 100)
            .with_batch("b1".into(), "Hollow Pines - Night Garden".into())
            .with_state(state)
    }

    /// An album with every kind of ending: only the first two songs are finished history.
    fn mixed_album() -> Vec<DownloadProgress> {
        let kept = |item: &str, state| DownloadProgress {
            retryable: true,
            ..finished_row(item, state)
        };
        vec![
            DownloadProgress {
                index: Some(IndexState::Listed),
                ..finished_row("listed.flac", DownloadState::Imported)
            },
            DownloadProgress {
                skip: Some(SkipKind::AlreadyInLibrary),
                ..finished_row("owned.flac", DownloadState::ImportSkipped)
            },
            DownloadProgress {
                index: Some(IndexState::Waiting),
                ..finished_row("adding.flac", DownloadState::Imported)
            },
            finished_row("queued.flac", DownloadState::Queued),
            kept("needs-match.flac", DownloadState::ImportSkipped),
            kept(
                "failed-import.flac",
                DownloadState::Failed("beets exited".into()),
            ),
            DownloadProgress {
                skip: Some(SkipKind::AlreadyInLibrary),
                ..kept("owned-copy-kept.flac", DownloadState::ImportSkipped)
            },
            finished_row(
                "failed-download.flac",
                DownloadState::Failed("peer offline".into()),
            ),
        ]
    }

    /// A client holding `rows`, of a server that answers every request with `status` and
    /// `body` and records its path.
    async fn client_with(
        rows: Vec<DownloadProgress>,
        status: StatusCode,
        body: Value,
    ) -> (TransfersClient, Arc<StdMutex<Vec<String>>>) {
        let requests = Arc::new(StdMutex::new(Vec::new()));
        let seen = requests.clone();
        let app = Router::new().fallback(move |uri: axum::http::Uri| {
            seen.lock().unwrap().push(uri.path().to_string());
            let answer = (status, Json(body.clone()));
            async move { answer }
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let account = Some(SoulbeetAuth::Bearer("jwt".into()));
        let client = TransfersClient::new(
            crate::test_http_client(),
            Some(format!("http://{addr}")),
            Arc::new(RwLock::new(account.clone())),
        );
        client.inner.write().await.account = account;
        client.inner.write().await.raw_rows = rows
            .into_iter()
            .map(|row| (row.item.clone(), row))
            .collect();
        (client, requests)
    }

    /// An album that is over, one more song that is not, and a cancelled one.
    fn finished_and_open() -> Vec<DownloadProgress> {
        let alone = |item: &str, state| DownloadProgress {
            batch_id: None,
            batch_label: None,
            ..finished_row(item, state)
        };
        vec![
            DownloadProgress {
                index: Some(IndexState::Listed),
                ..finished_row("listed.flac", DownloadState::Imported)
            },
            DownloadProgress {
                skip: Some(SkipKind::AlreadyInLibrary),
                ..finished_row("owned.flac", DownloadState::ImportSkipped)
            },
            alone("cancelled.flac", DownloadState::Cancelled),
            alone("offline.flac", DownloadState::Failed("peer offline".into())),
        ]
    }

    #[tokio::test]
    async fn clearing_history_asks_the_server_for_nothing_and_keeps_unfinished_work() {
        for status in [StatusCode::OK, StatusCode::NOT_FOUND] {
            let (client, requests) = client_with(finished_and_open(), status, json!([])).await;
            let history = history_items(&client.snapshot().await.cards);
            assert_eq!(history, ["cancelled.flac", "listed.flac", "owned.flac"]);
            // Even asked for every row there is.
            let every: Vec<String> = finished_and_open().into_iter().map(|r| r.item).collect();
            assert_eq!(client.clear_history(&every).await, 3);
            assert_eq!(items(&client.snapshot().await), ["offline.flac"]);
            assert_eq!(*requests.lock().unwrap(), Vec::<String>::new());
        }
    }

    #[tokio::test]
    async fn an_album_with_work_left_is_no_history() {
        let (client, requests) = client_with(mixed_album(), StatusCode::OK, json!(null)).await;
        let snapshot = client.snapshot().await;
        assert_eq!(snapshot.cards[0].section(), TransferSection::NeedsMatch);
        assert_eq!(snapshot.needs_attention_count, 1);
        assert_eq!(history_items(&snapshot.cards), Vec::<String>::new());
        let every: Vec<String> = mixed_album().into_iter().map(|row| row.item).collect();
        assert_eq!(client.clear_history(&every).await, 0);
        assert_eq!(client.snapshot().await.items.len(), 8);
        assert!(requests.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn only_a_row_with_nothing_kept_is_dismissed() {
        let (client, requests) = client_with(mixed_album(), StatusCode::OK, json!(null)).await;
        let every: Vec<String> = mixed_album().into_iter().map(|row| row.item).collect();
        assert_eq!(client.dismiss(&every).await, 1);
        let snapshot = client.snapshot().await;
        assert_eq!(snapshot.items.len(), 7);
        assert!(snapshot
            .items
            .iter()
            .all(|i| i.item != "failed-download.flac"));
        assert!(requests.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_failed_song_taken_off_a_finished_album_needs_nobody_any_more() {
        let rows = vec![
            DownloadProgress {
                index: Some(IndexState::Listed),
                ..finished_row("listed.flac", DownloadState::Imported)
            },
            finished_row(
                "failed-download.flac",
                DownloadState::Failed("peer offline".into()),
            ),
        ];
        let (client, _) = client_with(rows, StatusCode::OK, json!(null)).await;
        assert_eq!(client.snapshot().await.needs_attention_count, 1);
        assert_eq!(client.dismiss(&["failed-download.flac".into()]).await, 1);
        let snapshot = client.snapshot().await;
        assert_eq!(snapshot.needs_attention_count, 0);
        assert_eq!(history_items(&snapshot.cards), ["listed.flac"]);
    }

    fn items(snapshot: &TransferSnapshot) -> Vec<&str> {
        let mut items: Vec<&str> = snapshot.items.iter().map(|i| i.item.as_str()).collect();
        items.sort();
        items
    }

    #[tokio::test]
    async fn a_discard_takes_off_only_the_rows_the_server_stopped() {
        let preview = json!({
            "scope": "s1",
            "items": ["needs-match.flac", "queued.flac"],
            "files": ["01 Wisteria.flac", "02 Moth Lantern.flac"],
        });
        let (client, requests) = client_with(mixed_album(), StatusCode::OK, preview.clone()).await;
        let reply = client.preview_discard("needs-match.flac").await.unwrap();
        let DiscardReply::Review(shown) = reply else {
            panic!("{reply:?}")
        };
        assert_eq!((shown.scope.as_str(), shown.files.len()), ("s1", 2));
        assert_eq!(client.snapshot().await.items.len(), 8);
        assert_eq!(
            *requests.lock().unwrap(),
            ["/api/downloads/discard-preview"]
        );

        // Its files changed since: another review, and nothing leaves the list.
        let (client, _) =
            client_with(mixed_album(), StatusCode::OK, json!({ "Changed": preview })).await;
        let reply = client
            .discard_downloads("needs-match.flac", "s0")
            .await
            .unwrap();
        assert!(matches!(reply, DiscardReply::Review(now) if now.scope == "s1"));
        assert_eq!(client.snapshot().await.items.len(), 8);

        // "queued.flac" downloads again by now, so it stays.
        let done = json!({ "Discarded": {
            "items": ["needs-match.flac", "queued.flac"],
            "deleted": 1,
            "left": ["02 Moth Lantern.flac"],
        }});
        let (client, requests) = client_with(mixed_album(), StatusCode::OK, done).await;
        let reply = client
            .discard_downloads("needs-match.flac", "s1")
            .await
            .unwrap();
        assert!(matches!(reply, DiscardReply::Discarded(r) if (r.deleted, r.left.len()) == (1, 1)));
        assert_eq!(
            items(&client.snapshot().await),
            [
                "adding.flac",
                "failed-download.flac",
                "failed-import.flac",
                "listed.flac",
                "owned-copy-kept.flac",
                "owned.flac",
                "queued.flac",
            ]
        );
        assert_eq!(*requests.lock().unwrap(), ["/api/downloads/discard-files"]);
    }

    #[tokio::test]
    async fn a_server_without_the_reviewed_discard_is_asked_for_nothing_else() {
        for status in [StatusCode::NOT_FOUND, StatusCode::METHOD_NOT_ALLOWED] {
            let (client, requests) = client_with(mixed_album(), status, json!(null)).await;
            let kept = "needs-match.flac";
            let preview = client.preview_discard(kept).await.unwrap();
            assert_eq!(preview, DiscardReply::Unsupported);
            let discard = client.discard_downloads(kept, "s1").await.unwrap();
            assert_eq!(discard, DiscardReply::Unsupported);
            assert_eq!(
                *requests.lock().unwrap(),
                [
                    "/api/downloads/discard-preview",
                    "/api/downloads/discard-files"
                ]
            );
            let snapshot = client.snapshot().await;
            assert_eq!(snapshot.items.len(), 8);
            assert_eq!(snapshot.cards[0].kept().unwrap().item, kept);
        }
    }

    /// As the server words it.
    fn refusal(kept: &str) -> Value {
        json!({
            "message": "error running server function: Nothing to retry (details: Some(Object {}))",
            "code": 409,
            "data": { "ServerError": {
                "message": "Nothing to retry",
                "code": 409,
                "details": {
                    "failure": {
                        "code": "unknown_handle",
                        "stage": "input",
                        "message": "Nothing to retry",
                        "retry": "not_retryable",
                    },
                    "kept": kept,
                },
            }},
        })
    }

    #[tokio::test]
    async fn a_discard_another_decision_beat_offers_nothing_more_and_keeps_the_row() {
        let conflict = StatusCode::CONFLICT;
        let (client, _) = client_with(mixed_album(), conflict, refusal("Gone")).await;
        let reply = client
            .discard_downloads("needs-match.flac", "s1")
            .await
            .unwrap();
        assert_eq!(reply, DiscardReply::Gone);
        let kept = |snapshot: &TransferSnapshot| -> Vec<String> {
            let rows = snapshot.cards[0].rows.iter();
            let kept = rows.filter(|row| row.keeps_download());
            kept.map(|row| row.item.clone()).collect()
        };
        let snapshot = client.snapshot().await;
        assert!(snapshot.items.iter().any(|i| i.item == "needs-match.flac"));
        assert_eq!(
            kept(&snapshot),
            ["failed-import.flac", "owned-copy-kept.flac"]
        );

        let (client, _) = client_with(mixed_album(), conflict, refusal("Kept")).await;
        assert!(client
            .discard_downloads("needs-match.flac", "s1")
            .await
            .is_err());
        let snapshot = client.snapshot().await;
        assert_eq!(
            kept(&snapshot),
            [
                "failed-import.flac",
                "needs-match.flac",
                "owned-copy-kept.flac"
            ]
        );
    }

    #[tokio::test]
    async fn an_import_refused_because_its_files_are_gone_is_not_offered_again() {
        for (kept, still_offered) in [("Gone", false), ("Kept", true)] {
            let conflict = StatusCode::CONFLICT;
            for picks in [true, false] {
                let (client, _) = client_with(mixed_album(), conflict, refusal(kept)).await;
                let item = "needs-match.flac";
                let refused = if picks {
                    client.fetch_import_choices(item).await.err()
                } else {
                    let answer = client.resolve_import_choice(item, ImportChoice::Auto);
                    answer.await.err()
                };
                // The row is gone from what needs its listener, so the error has to say so.
                let Some(CoreError::TransferRefused { gone, .. }) = refused else {
                    panic!("{refused:?}")
                };
                assert_eq!(gone, !still_offered);
                let rows = client.inner.read().await.raw_rows.clone();
                assert_eq!(rows["needs-match.flac"].keeps_download(), still_offered);
                assert!(rows["failed-import.flac"].keeps_download());
            }
        }
    }

    #[tokio::test]
    async fn a_refusal_for_a_reason_this_client_does_not_know_still_says_what_is_kept() {
        let mut newer = refusal("Gone");
        let code = newer.pointer_mut("/data/ServerError/details/failure/code");
        *code.unwrap() = json!("a_code_of_a_later_server");
        let (client, _) = client_with(mixed_album(), StatusCode::CONFLICT, newer).await;
        let answer = client.resolve_import_choice("needs-match.flac", ImportChoice::Auto);
        let refused = answer.await.err();
        assert!(
            matches!(refused, Some(CoreError::TransferRefused { gone: true, .. })),
            "{refused:?}"
        );
        let rows = client.inner.read().await.raw_rows.clone();
        assert!(!rows["needs-match.flac"].keeps_download());
    }

    #[tokio::test]
    async fn an_import_is_sent_once_until_the_server_refuses_it_or_sends_its_row_again() {
        let item = "needs-match.flac";
        let (client, requests) = client_with(mixed_album(), StatusCode::OK, json!(null)).await;
        let import = || client.resolve_import_choice(item, ImportChoice::Auto);
        import().await.unwrap();
        assert!(client.snapshot().await.cards[0].import_sent());
        import().await.unwrap();
        assert_eq!(requests.lock().unwrap().len(), 1);
        let again = mixed_album().into_iter().filter(|row| row.item == item);
        apply_snapshot(&mut client.inner.write().await.raw_rows, again.collect());
        import().await.unwrap();
        assert_eq!(requests.lock().unwrap().len(), 2);

        let (client, _) = client_with(mixed_album(), StatusCode::CONFLICT, refusal("Kept")).await;
        let refused = client.resolve_import_choice(item, ImportChoice::Auto).await;
        assert!(refused.is_err());
        assert!(!client.snapshot().await.cards[0].import_sent());
    }

    fn missed() -> IndexState {
        IndexState::Failed(Failure::new(
            FailureCode::IndexNotFoundAfterScan,
            Stage::Index,
            RetryAdvice::NotRetryable,
            "not listed",
        ))
    }

    fn missed_row(item: &str, check: LibraryCheck) -> DownloadProgress {
        DownloadProgress {
            index: Some(missed()),
            library_check: Some(check),
            job_id: Some("j1".into()),
            ..finished_row(item, DownloadState::Imported)
        }
    }

    /// The songs of an album, both missed at the third second.
    fn missed_album() -> (Vec<DownloadProgress>, Vec<String>) {
        let items = ["a.flac", "b.flac"];
        let rows = items.map(|item| missed_row(item, LibraryCheck::Missed { at: Some(3) }));
        (rows.to_vec(), items.map(String::from).to_vec())
    }

    async fn check_and_end(client: &TransfersClient) -> (Option<CheckOffer>, Option<LookEnd>) {
        let snapshot = client.snapshot().await;
        let card = &snapshot.cards[0];
        (card.check(), snapshot.looks.get(&card.key).copied())
    }

    #[tokio::test]
    async fn a_look_is_sent_once_and_tells_how_it_ended_until_the_list_is_opened_anew() {
        let (rows, items) = missed_album();
        let again = LibraryCheck::Again { last: Some(3) };
        let answer = LibraryLookAnswer {
            rows: rows
                .iter()
                .map(|row| missed_row(&row.item, again))
                .collect(),
            gone: vec![],
        };
        let answer = serde_json::to_value(answer).unwrap();
        let (client, requests) = client_with(rows, StatusCode::OK, answer).await;
        assert_eq!(
            check_and_end(&client).await,
            (Some(CheckOffer::Ready), None)
        );
        client.check_library(&items).await.unwrap();
        assert_eq!(
            check_and_end(&client).await,
            (Some(CheckOffer::Running), None)
        );
        client.check_library(&items).await.unwrap();
        assert_eq!(*requests.lock().unwrap(), ["/api/downloads/check-library"]);

        client
            .update_rows(|rows| {
                for item in &items {
                    let row = missed_row(item, LibraryCheck::Missed { at: Some(9) });
                    rows.insert(item.clone(), row);
                }
            })
            .await;
        let not_there = (Some(CheckOffer::Ready), Some(LookEnd::NotThere));
        assert_eq!(check_and_end(&client).await, not_there);
        client.forget_looks().await;
        assert_eq!(
            check_and_end(&client).await,
            (Some(CheckOffer::Ready), None)
        );
        client.check_library(&items).await.unwrap();
        assert_eq!(requests.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn a_song_that_was_found_meanwhile_is_announced_with_the_answer() {
        let (rows, items) = missed_album();
        let found = |row: &DownloadProgress| DownloadProgress {
            index: Some(IndexState::Listed),
            library_check: None,
            ..row.clone()
        };
        let answer = LibraryLookAnswer {
            rows: rows.iter().map(found).collect(),
            gone: vec![],
        };
        let answer = serde_json::to_value(answer).unwrap();
        let (client, _) = client_with(rows, StatusCode::OK, answer).await;
        let mut events = client.subscribe_events();
        client.check_library(&items).await.unwrap();
        let mut announced = vec![];
        while let Ok(TransferEvent::Imported { item, .. }) = events.try_recv() {
            announced.push(item);
        }
        announced.sort();
        assert_eq!(announced, items);
    }

    #[tokio::test]
    async fn more_songs_than_one_request_holds_are_asked_for_in_several() {
        let items: Vec<String> = (0..=MAX_LIBRARY_LOOKS)
            .map(|n| format!("{n}.flac"))
            .collect();
        let missed = |item: &String| missed_row(item, LibraryCheck::Missed { at: None });
        let nothing = json!({ "rows": [], "gone": [] });
        let rows = items.iter().map(missed).collect();
        let (client, requests) = client_with(rows, StatusCode::OK, nothing).await;
        client.check_library(&items).await.unwrap();
        assert_eq!(requests.lock().unwrap().len(), 2);
    }

    /// Waits until the list holds `items` and nothing else.
    async fn comes_to_hold(client: &TransfersClient, wanted: &[&str]) {
        let come = async {
            while items(&client.snapshot().await) != wanted {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        if tokio::time::timeout(Duration::from_secs(5), come)
            .await
            .is_err()
        {
            panic!("{:?}, not {wanted:?}", items(&client.snapshot().await));
        }
    }

    #[tokio::test]
    async fn a_missed_song_stays_until_another_account_or_the_end_of_its_session() {
        async fn updates(ws: WebSocketUpgrade) -> impl IntoResponse {
            ws.on_upgrade(|mut socket: WebSocket| async move {
                let list = serde_json::to_string(&DownloadEvent::Snapshot(vec![])).unwrap();
                let _ = socket.send(AxumWsMsg::Text(list.into())).await;
                while socket.recv().await.is_some() {}
            })
        }
        let app = Router::new().route("/api/downloads/updates", get(updates));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let account = |name: &str| Some(SoulbeetAuth::Bearer(name.into()));
        let auth = Arc::new(RwLock::new(account("alice")));
        let client = TransfersClient::new(crate::test_http_client(), Some(server), auth.clone());
        let hold = || {
            client.update_rows(|rows| {
                let missed = missed_row("missed.flac", LibraryCheck::Missed { at: Some(3) });
                for row in [missed, finished_row("ended.flac", DownloadState::Queued)] {
                    rows.insert(row.item.clone(), row);
                }
            })
        };
        client.connect().await.unwrap();
        hold().await;

        // The app is in front again before the connection came back by itself.
        client.connect().await.unwrap();
        comes_to_hold(&client, &["missed.flac"]).await;

        let shown = client.subscribe_snapshot();
        let gen = client.abort_sync();
        client.finish_offline_disconnect(gen).await;
        assert_eq!(*shown.borrow(), TransferSnapshot::default());
        // The list is opened and closed, and a request ends that was sent before.
        client.forget_looks().await;
        client.update_rows(|_| ()).await;
        assert_eq!(*shown.borrow(), TransferSnapshot::default());
        assert_eq!(client.snapshot().await, TransferSnapshot::default());
        client.connect().await.unwrap();
        comes_to_hold(&client, &["missed.flac"]).await;

        *auth.write().await = account("bob");
        client.connect().await.unwrap();
        comes_to_hold(&client, &[]).await;
        hold().await;
        client.disconnect().await;
        client.connect().await.unwrap();
        comes_to_hold(&client, &[]).await;
    }

    #[tokio::test]
    async fn a_look_that_is_not_answered_can_be_asked_for_again() {
        let (rows, items) = missed_album();
        let (client, requests) = client_with(rows, StatusCode::BAD_GATEWAY, json!("a page")).await;
        assert!(client.check_library(&items).await.is_err());
        // The one before it still counts.
        assert_eq!(
            check_and_end(&client).await,
            (Some(CheckOffer::Ready), Some(LookEnd::NotThere))
        );
        assert!(client.check_library(&items).await.is_err());
        assert_eq!(requests.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn a_server_that_is_too_old_or_forgot_the_songs_is_not_asked_again() {
        let (rows, items) = missed_album();
        let gone = json!({ "rows": [], "gone": items });
        for (status, body, offer) in [
            (StatusCode::NOT_FOUND, json!(null), CheckOffer::NeedsUpdate),
            (
                StatusCode::METHOD_NOT_ALLOWED,
                json!(null),
                CheckOffer::NeedsUpdate,
            ),
            (StatusCode::OK, gone, CheckOffer::Gone),
        ] {
            let (client, requests) = client_with(rows.clone(), status, body).await;
            client.check_library(&items).await.unwrap();
            assert_eq!(check_and_end(&client).await, (Some(offer), None));
            client.check_library(&items).await.unwrap();
            assert_eq!(requests.lock().unwrap().len(), 1);
        }
    }

    #[tokio::test]
    async fn a_server_says_when_it_connects_whether_it_can_look_again() {
        let (rows, _) = missed_album();
        let (client, _) = client_with(rows, StatusCode::OK, json!(null)).await;
        for (hello, offer) in [
            (json!({}), CheckOffer::NeedsUpdate),
            (json!({ "checks_library": true }), CheckOffer::Ready),
        ] {
            let mut event = json!({ "build_id": "b1", "server_epoch": "e1", "revisions": {} });
            let fields = event.as_object_mut().unwrap();
            fields.extend(hello.as_object().unwrap().clone());
            let event = serde_json::from_value(json!({ "Hello": event })).unwrap();
            handle_download_event(
                event,
                client.conn_gen.load(Ordering::SeqCst),
                &client.conn_gen,
                &client.inner,
                &client.snapshot_tx,
                &client.events_tx,
            )
            .await;
            assert_eq!(check_and_end(&client).await, (Some(offer), None));
        }
    }

    #[tokio::test]
    async fn a_song_is_announced_once_and_only_when_the_library_lists_it() {
        let row = |index, library_check| DownloadProgress {
            index,
            library_check,
            ..finished_row("song.flac", DownloadState::Imported)
        };
        let again = Some(LibraryCheck::Again { last: Some(3) });
        let (client, _) = client_with(vec![], StatusCode::OK, json!(null)).await;
        let mut events = client.subscribe_events();
        for (row, announced) in [
            (row(None, None), 0),
            (row(Some(IndexState::Waiting), None), 0),
            (
                row(Some(missed()), Some(LibraryCheck::Missed { at: Some(3) })),
                0,
            ),
            (row(Some(missed()), again), 0),
            (row(Some(IndexState::Listed), None), 1),
            (row(Some(IndexState::Listed), None), 0),
        ] {
            let text = format!("{row:?}");
            handle_download_event(
                DownloadEvent::Progress(vec![row]),
                client.conn_gen.load(Ordering::SeqCst),
                &client.conn_gen,
                &client.inner,
                &client.snapshot_tx,
                &client.events_tx,
            )
            .await;
            let mut heard = 0;
            while let Ok(event) = events.try_recv() {
                heard += usize::from(matches!(event, TransferEvent::Imported { .. }));
            }
            assert_eq!(heard, announced, "{text}");
        }
    }

    #[tokio::test]
    async fn stopping_an_album_skips_only_the_songs_that_are_known_to_have_ended() {
        type Rows = HashMap<String, DownloadProgress>;
        let ended: fn(&mut Rows) = |rows| {
            rows.get_mut("b.flac").unwrap().state = DownloadState::Imported;
        };
        let disconnected: fn(&mut Rows) = |rows| rows.clear();
        for (change, stopped) in [
            (ended, vec!["a.flac", "c.flac"]),
            (disconnected, vec!["a.flac", "b.flac", "c.flac"]),
        ] {
            let songs = ["a.flac", "b.flac", "c.flac"];
            let rows = songs.map(|song| finished_row(song, DownloadState::Queued));
            let (mut client, _) =
                client_with(rows.to_vec(), StatusCode::OK, json!(null)).await;
            let asked = Arc::new(StdMutex::new(Vec::new()));
            let (seen, inner) = (asked.clone(), client.inner.clone());
            let app = Router::new().fallback(move |Json(payload): Json<Value>| {
                let (seen, inner) = (seen.clone(), inner.clone());
                async move {
                    let id = payload["req"]["id"].as_str().unwrap().to_string();
                    seen.lock().unwrap().push(id);
                    change(&mut inner.write().await.raw_rows);
                    Json(json!(null))
                }
            });
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let server = format!("http://{}", listener.local_addr().unwrap());
            tokio::spawn(async move {
                let _ = axum::serve(listener, app).await;
            });
            client.soulbeet_base_url = Some(server);
            client.stop_downloads(&songs.map(String::from)).await.unwrap();
            assert_eq!(*asked.lock().unwrap(), stopped);
        }
    }

    #[tokio::test]
    async fn a_link_that_does_not_fit_is_told_apart_from_a_match_that_does_not() {
        let mut unfit = refusal("Kept");
        let code = unfit.pointer_mut("/data/ServerError/details/failure/code");
        *code.unwrap() = json!("import_choice_invalid");
        let (client, _) = client_with(mixed_album(), StatusCode::CONFLICT, unfit).await;
        let picked = ImportChoice::Candidate {
            data_source: "MusicBrainz".into(),
            id: "r1".into(),
        };
        let typed = ImportChoice::MusicBrainz("a link to a release".into());
        for (choice, why) in [
            (picked, TransferRefusal::MatchUnusable),
            (typed, TransferRefusal::LinkUnusable),
        ] {
            let answer = client.resolve_import_choice("needs-match.flac", choice);
            assert!(
                matches!(answer.await, Err(CoreError::TransferRefused { reason, .. }) if reason == why),
                "{why:?}"
            );
        }
    }

    #[test]
    fn an_error_is_told_in_the_words_of_the_server_or_none() {
        for (body, said) in [
            (refusal("Kept").to_string(), "Nothing to retry"),
            (
                json!({ "message": "Wrong password" }).to_string(),
                "Wrong password",
            ),
            (json!({ "error": "Too many" }).to_string(), "Too many"),
            (
                json!({ "message": "error (debug)", "data": {} }).to_string(),
                "Request failed",
            ),
            ("<html>Bad gateway</html>".to_string(), "Request failed"),
            (String::new(), "Request failed"),
        ] {
            assert_eq!(extract_server_error(&body), said, "{body}");
        }
    }

    #[tokio::test]
    async fn a_refusal_never_carries_the_debug_text_or_page_the_server_sent() {
        let page = json!("<!doctype html><html>Blocked by the proxy</html>");
        for (status, body, reason) in [
            (
                StatusCode::CONFLICT,
                refusal("Kept"),
                Some(TransferRefusal::MovedOn),
            ),
            (StatusCode::FORBIDDEN, page, None),
        ] {
            let (client, _) = client_with(mixed_album(), status, body).await;
            let kept = "needs-match.flac";
            let refused = [
                client.cancel_download("t1", "peer", None).await.err(),
                client.fetch_import_choices(kept).await.err(),
                (client.resolve_import_choice(kept, ImportChoice::Auto).await).err(),
            ];
            for error in refused.map(Option::unwrap) {
                let told = match &error {
                    CoreError::TransferRefused { reason, .. } => Some(*reason),
                    _ => None,
                };
                assert_eq!(told, reason);
                let said = error.to_string();
                for raw in ["running server function", "details", "<html>"] {
                    assert!(!said.contains(raw), "{said}");
                }
            }
        }
    }

    #[tokio::test]
    async fn a_discard_with_no_clear_answer_is_unconfirmed_and_keeps_every_row() {
        let garbled = (StatusCode::OK, json!("proxy page"));
        let gateway = (StatusCode::BAD_GATEWAY, json!(null));
        for (status, body) in [garbled, gateway] {
            let (client, _) = client_with(mixed_album(), status, body).await;
            let reply = client
                .discard_downloads("needs-match.flac", "s1")
                .await
                .unwrap();
            assert_eq!(reply, DiscardReply::Unconfirmed);
            assert_eq!(client.snapshot().await.items.len(), 8);
        }

        // Cut off after the request arrived, then not reached at all.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let cut = tokio::spawn(async move {
            use tokio::io::AsyncReadExt;
            let (mut socket, _) = listener.accept().await.unwrap();
            let _ = socket.read(&mut [0; 1024]).await;
        });
        let client = TransfersClient::new(
            crate::test_http_client(),
            Some(format!("http://{addr}")),
            Arc::new(RwLock::new(None)),
        );
        let reply = client.discard_downloads("a", "s1").await.unwrap();
        assert_eq!(reply, DiscardReply::Unconfirmed);
        cut.await.unwrap();
        assert!(client.discard_downloads("a", "s1").await.is_err());
    }

    #[tokio::test]
    async fn ws_forwards_acquire_and_play_and_auto_download_without_flooding_events_with_snapshots()
    {
        use shared::download::{AcquireAndPlayStage, DownloadableGroup, ManualReason};

        async fn ws_handler(ws: WebSocketUpgrade) -> impl IntoResponse {
            ws.on_upgrade(|mut socket: WebSocket| async move {
                // Burst > EVENT_BROADCAST_CAPACITY progress frames before discrete events.
                // Because snapshots/progress go to `snapshot_tx` (watch) and NOT `events_tx`,
                // discrete events must still arrive with zero RecvError::Lagged drops!
                for pct in 0..300u32 {
                    let mut row = DownloadProgress::queued(
                        "dl-burst".into(),
                        "peer1".into(),
                        "Artist/Album/01 - Burst.flac".into(),
                        10_000,
                    )
                    .with_state(DownloadState::InProgress);
                    row.percent = f64::from(pct % 100);
                    let frame =
                        serde_json::to_string(&DownloadEvent::Progress(vec![row])).unwrap();
                    let _ = socket.send(AxumWsMsg::Text(frame.into())).await;
                }

                let acquiring = DownloadEvent::AcquireAndPlay(AcquireAndPlayEvent {
                    request_id: "req-1".into(),
                    artist: "Daft Punk".into(),
                    title: "Aerodynamic".into(),
                    recording_mbid: Some("mb-1".into()),
                    stage: AcquireAndPlayStage::Acquiring {
                        backend_id: "slskd".into(),
                        backend_name: "Soulseek".into(),
                        source: Some("peer_a".into()),
                        quality: Some("FLAC".into()),
                    },
                });
                let _ = socket
                    .send(AxumWsMsg::Text(
                        serde_json::to_string(&acquiring).unwrap().into(),
                    ))
                    .await;

                let manual_choice = DownloadEvent::AcquireAndPlay(AcquireAndPlayEvent {
                    request_id: "req-2".into(),
                    artist: "Boards of Canada".into(),
                    title: "Roygbiv".into(),
                    recording_mbid: None,
                    stage: AcquireAndPlayStage::NeedsManualChoice {
                        search_id: "search-99".into(),
                        results: vec![DownloadableGroup {
                            source: "peer_b".into(),
                            group_id: "boc/mhtrtc".into(),
                            title: "Music Has the Right to Children".into(),
                            artist: Some("Boards of Canada".into()),
                            item_count: 1,
                            expected_count: Some(1),
                            total_size: 25_000_000,
                            quality: "FLAC".into(),
                            score: 0.62,
                            items: vec![],
                        }],
                        best_score: 0.62,
                        threshold: 0.75,
                    },
                });
                let _ = socket
                    .send(AxumWsMsg::Text(
                        serde_json::to_string(&manual_choice).unwrap().into(),
                    ))
                    .await;

                let ready = DownloadEvent::AcquireAndPlay(AcquireAndPlayEvent {
                    request_id: "req-1".into(),
                    artist: "Daft Punk".into(),
                    title: "Aerodynamic".into(),
                    recording_mbid: Some("mb-1".into()),
                    stage: AcquireAndPlayStage::Ready {
                        navidrome_song_id: Some("song-aero".into()),
                        codec: Some("flac".into()),
                        is_lossy: false,
                        already_owned: false,
                        backend_id: Some("slskd".into()),
                    },
                });
                let _ = socket
                    .send(AxumWsMsg::Text(
                        serde_json::to_string(&ready).unwrap().into(),
                    ))
                    .await;

                let auto_fallback = DownloadEvent::AutoDownload(AutoDownloadEvent::FallbackToManual {
                    batch_id: "batch-7".into(),
                    search_id: "search-7".into(),
                    results: vec![],
                    best_score: 0.55,
                    threshold: 0.70,
                    reason: ManualReason::LossyOnly {
                        backend: "ytdlp".into(),
                    },
                });
                let _ = socket
                    .send(AxumWsMsg::Text(
                        serde_json::to_string(&auto_fallback).unwrap().into(),
                    ))
                    .await;

                let auto_failed = DownloadEvent::AutoDownload(AutoDownloadEvent::Failed {
                    batch_id: "batch-8".into(),
                    failure: Failure::new(
                        FailureCode::TransferNeverAppeared,
                        Stage::SourceSearch,
                        RetryAdvice::OtherSource,
                        "No sources answered",
                    ),
                });
                let _ = socket
                    .send(AxumWsMsg::Text(
                        serde_json::to_string(&auto_failed).unwrap().into(),
                    ))
                    .await;

                tokio::time::sleep(Duration::from_millis(300)).await;
            })
        }

        let app = Router::new().route("/api/downloads/updates", get(ws_handler));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let auth = Arc::new(RwLock::new(Some(SoulbeetAuth::SessionCookie(
            "jwt-test".into(),
        ))));
        let client =
            TransfersClient::new(crate::test_http_client(), Some(format!("http://{addr}")), auth);
        let mut events = client.subscribe_events();
        let mut snap_rx = client.subscribe_snapshot();
        client.connect().await.unwrap();

        let mut received = Vec::new();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while tokio::time::Instant::now() < deadline && received.len() < 5 {
            match tokio::time::timeout(Duration::from_millis(500), events.recv()).await {
                Ok(Ok(ev)) => {
                    assert!(
                        !matches!(ev, TransferEvent::Snapshot(_)),
                        "snapshots must not be sent on events_tx"
                    );
                    received.push(ev);
                }
                Ok(Err(broadcast::error::RecvError::Lagged(n))) => {
                    panic!("events_tx should never lag from progress bursts (lagged {n})");
                }
                _ => break,
            }
        }

        assert_eq!(received.len(), 5);
        assert!(matches!(
            &received[0],
            TransferEvent::AcquireAndPlay(AcquireAndPlayEvent {
                request_id,
                stage: AcquireAndPlayStage::Acquiring { backend_id, .. },
                ..
            }) if request_id == "req-1" && backend_id == "slskd"
        ));
        assert!(matches!(
            &received[1],
            TransferEvent::AcquireAndPlay(AcquireAndPlayEvent {
                request_id,
                stage: AcquireAndPlayStage::NeedsManualChoice { search_id, results, .. },
                ..
            }) if request_id == "req-2" && search_id == "search-99" && results.len() == 1
        ));
        assert!(matches!(
            &received[2],
            TransferEvent::AcquireAndPlay(AcquireAndPlayEvent {
                request_id,
                stage: AcquireAndPlayStage::Ready { navidrome_song_id: Some(id), .. },
                ..
            }) if request_id == "req-1" && id == "song-aero"
        ));
        assert!(matches!(
            &received[3],
            TransferEvent::AutoDownload(AutoDownloadEvent::FallbackToManual {
                batch_id,
                reason: ManualReason::LossyOnly { backend },
                ..
            }) if batch_id == "batch-7" && backend == "ytdlp"
        ));
        assert!(matches!(
            &received[4],
            TransferEvent::AutoDownload(AutoDownloadEvent::Failed { batch_id, failure })
                if batch_id == "batch-8" && failure.message == "No sources answered"
        ));

        // Verify snapshot watch channel still received the live progress row.
        let _ = snap_rx.changed().await;
        assert_eq!(client.snapshot().await.items.len(), 1);

        client.disconnect().await;
        server.abort();
    }
}
