use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use shared::download::{
    apply_discard, apply_snapshot, batch_album, clear_history, dismiss_rows, AcquireAndPlayEvent,
    AutoDownloadEvent, DiscardOutcome, DiscardReply, DownloadEvent, DownloadProgress,
    DownloadState, ImportChoice, ImportRefusal, IndexState, KeptImport, MatchChoices, SkipKind,
};
use shared::events::{CurationPatch, DomainRevisions, StateDomain};
use shared::navidrome::DiscoveryProgress;
use shared::notifications::UserNotificationDto;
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
    Organizing,
    InLibrary,
    NeedsMatch,
    Failed,
    Cancelled,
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
    pub status_label: String,
    /// Progress percentage in `0.0..=100.0`.
    pub progress: f64,
    pub speed_bps: f64,
    pub size_bytes: u64,
    pub transferred_bytes: u64,
    pub error: Option<String>,
    pub skip_reason: Option<String>,
    pub candidate_count: Option<u32>,
    pub can_retry: bool,
    pub can_cancel: bool,
    /// The server keeps its downloaded files, which only a confirmed discard deletes.
    pub can_discard: bool,
    /// "Clear history" takes it off the list (`DownloadProgress::is_history`).
    pub can_clear: bool,
    /// No history, but its listener may take it off the list (`DownloadProgress::can_dismiss`).
    pub can_dismiss: bool,
    pub needs_attention: bool,
    pub is_active: bool,
}

/// Album/batch-grouped transfer card built from server `DownloadProgress` rows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TransferGroup {
    pub group_id: String,
    pub batch_id: Option<String>,
    pub label: String,
    /// The album, or the song of a single one.
    pub title: String,
    pub artist: String,
    /// The rows on the list. The counts below also cover those cleared from an unfinished album.
    pub items: Vec<TransferItem>,
    pub progress: f64,
    pub active_count: u32,
    pub needs_attention_count: u32,
    pub completed_count: u32,
    pub total_count: u32,
    pub can_pick_match: bool,
    /// Representative `item` key in this group for loading/submitting Match Picker choices.
    pub match_item_key: Option<String>,
    /// The `item` whose kept download a discard of this group is about.
    pub discard_item_key: Option<String>,
    /// Every row on the list is finished history.
    pub is_history: bool,
    /// Nothing of the group moves or is kept, and some of it is no history.
    pub can_dismiss: bool,
    pub status_label: String,
}

/// Live snapshot of all server transfers tracked over `WS /api/downloads/updates`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TransferSnapshot {
    pub connected: bool,
    pub items: Vec<TransferItem>,
    pub groups: Vec<TransferGroup>,
    pub active_count: u32,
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
    connected: bool,
    raw_rows: HashMap<String, DownloadProgress>,
    reported_imported: HashSet<String>,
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
        }
    }

    pub fn subscribe_snapshot(&self) -> watch::Receiver<TransferSnapshot> {
        self.snapshot_tx.subscribe()
    }

    pub fn subscribe_events(&self) -> broadcast::Receiver<TransferEvent> {
        self.events_tx.subscribe()
    }

    pub async fn snapshot(&self) -> TransferSnapshot {
        let guard = self.inner.read().await;
        build_snapshot(guard.connected, &guard.raw_rows)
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
            self.disconnect_locked().await;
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
                    build_snapshot(st.connected, &st.raw_rows)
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
                                    build_snapshot(st.connected, &st.raw_rows)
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

                if conn_gen.load(Ordering::SeqCst) == gen {
                    let snap = {
                        let mut st = inner.write().await;
                        st.connected = false;
                        build_snapshot(st.connected, &st.raw_rows)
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

    pub async fn disconnect(&self) {
        let _op_guard = self.connect_op_lock.lock().await;
        self.disconnect_locked().await;
    }

    /// Synchronously cancels the reconnect supervisor and aborts active socket tasks without
    /// waiting on async locks (used by `SoulbeetCore::set_offline_only(true)`).
    /// Returns the newly claimed generation so `finish_offline_disconnect` can clear
    /// `connected = false` without touching a newer `connect()` session.
    pub(crate) fn abort_sync(&self) -> u64 {
        let gen = self.conn_gen.fetch_add(1, Ordering::SeqCst) + 1;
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
        let snap = {
            let mut st = self.inner.write().await;
            st.connected = false;
            st.raw_rows.clear();
            st.reported_imported.clear();
            build_snapshot(false, &st.raw_rows)
        };
        let _ = self.snapshot_tx.send(snap);
    }

    async fn disconnect_locked(&self) {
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
        let snap = {
            let mut st = self.inner.write().await;
            st.connected = false;
            st.raw_rows.clear();
            st.reported_imported.clear();
            build_snapshot(false, &st.raw_rows)
        };
        let _ = self.snapshot_tx.send(snap);
    }

    /// Cancels an active transfer on the server (`POST /api/downloads/cancel`).
    pub async fn cancel_download(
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
        let status = resp.status();
        if !status.is_success() {
            let body = extract_server_error(resp.text().await.unwrap_or_default());
            return Err(CoreError::ServerHttp {
                status: status.as_u16(),
                body,
            });
        }
        Ok(resp.json::<MatchChoices>().await?)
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
        let url = self.endpoint_url("/api/downloads/retry-import")?;
        let body = json!({
            "item": item,
            "choice": choice,
        });
        self.post_unit(&url, &body).await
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
            _ => Err(CoreError::ServerHttp {
                status,
                body: extract_server_error(body),
            }),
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
        let _ = self.snapshot_tx.send(build_snapshot(st.connected, rows));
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
            let body = extract_server_error(resp.text().await.unwrap_or_default());
            return Err(CoreError::ServerHttp {
                status: status.as_u16(),
                body,
            });
        }
        if let Some(ref token) = renewed_token {
            // `POST /api/users/password` bumps `credentials_version`, revoking prior
            // Bearer JWTs as well as old session cookies. Always adopt the renewed
            // session token so subsequent HTTP and WebSocket calls stay authenticated.
            let mut auth_guard = self.soulbeet_auth.write().await;
            *auth_guard = Some(SoulbeetAuth::SessionCookie(token.clone()));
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
        let mut req = self.http.post(url).header("Accept", "application/json");
        if let Some(auth) = self.soulbeet_auth.read().await.as_ref() {
            let (name, val) = auth.header_name_and_value();
            req = req.header(name, val);
        }
        req
    }

    async fn post_unit(&self, url: &str, body: &Value) -> CoreResult<()> {
        let resp = self.authorized_post(url).await.json(body).send().await?;
        let status = resp.status();
        if !status.is_success() {
            let text = extract_server_error(resp.text().await.unwrap_or_default());
            return Err(CoreError::ServerHttp {
                status: status.as_u16(),
                body: text,
            });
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
                let imported = collect_newly_imported(&mut st);
                let snap = build_snapshot(st.connected, &st.raw_rows);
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
                let snap = build_snapshot(st.connected, &st.raw_rows);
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
                let snap = build_snapshot(st.connected, &st.raw_rows);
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
            ..
        } => {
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
        let ready_in_library = row.state == DownloadState::Imported
            && !matches!(row.index, Some(IndexState::Waiting) | Some(IndexState::Failed(_)));
        if ready_in_library && st.reported_imported.insert(key.clone()) {
            let (artist, title) = parse_item_display(&row.item, row.batch_label.as_deref());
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

pub(crate) fn build_snapshot(
    connected: bool,
    raw_rows: &HashMap<String, DownloadProgress>,
) -> TransferSnapshot {
    let mut items: Vec<TransferItem> = (raw_rows.values())
        .filter(|row| !row.cleared)
        .map(map_transfer_item)
        .collect();
    let mut cleared: HashMap<&str, Vec<TransferItem>> = HashMap::new();
    for row in raw_rows.values().filter(|row| row.cleared) {
        if let Some(batch) = row.batch_id.as_deref() {
            cleared
                .entry(batch)
                .or_default()
                .push(map_transfer_item(row));
        }
    }
    items.sort_by(|a, b| {
        transfer_sort_rank(a)
            .cmp(&transfer_sort_rank(b))
            .then_with(|| a.batch_label.cmp(&b.batch_label))
            .then_with(|| a.title.cmp(&b.title))
            .then_with(|| a.item.cmp(&b.item))
    });

    let mut grouped: BTreeMap<String, Vec<TransferItem>> = BTreeMap::new();
    for item in &items {
        let key = item
            .batch_id
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(|id| format!("batch:{id}"))
            .unwrap_or_else(|| format!("item:{}", item.item));
        grouped.entry(key).or_default().push(item.clone());
    }

    let mut groups: Vec<TransferGroup> = grouped
        .into_iter()
        .map(|(group_id, group_items)| {
            let batch_id = group_items.first().and_then(|i| i.batch_id.clone());
            let label = group_items
                .first()
                .and_then(|i| i.batch_label.clone())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| {
                    group_items
                        .first()
                        .map(|i| {
                            if i.artist.is_empty() {
                                i.title.clone()
                            } else {
                                format!("{} - {}", i.artist, i.title)
                            }
                        })
                        .unwrap_or_else(|| "Transfer".to_string())
                });
            let artist = group_items
                .first()
                .map(|i| i.artist.clone())
                .unwrap_or_default();
            let title = match group_items.as_slice() {
                [only] if only.batch_label.is_none() => only.title.clone(),
                _ => batch_album(&label).to_string(),
            };
            let taken_off = batch_id.as_deref().and_then(|batch| cleared.get(batch));
            let all_items: Vec<&TransferItem> = group_items
                .iter()
                .chain(taken_off.into_iter().flatten())
                .collect();
            let total_count = u32::try_from(all_items.len()).unwrap_or(u32::MAX);
            let active_count = u32::try_from(group_items.iter().filter(|i| i.is_active).count())
                .unwrap_or(u32::MAX);
            let needs_attention_count =
                u32::try_from(group_items.iter().filter(|i| i.needs_attention).count())
                    .unwrap_or(u32::MAX);
            let completed_count = u32::try_from(
                all_items
                    .iter()
                    .filter(|i| i.state == TransferState::InLibrary)
                    .count(),
            )
            .unwrap_or(u32::MAX);
            let progress = if all_items.is_empty() {
                0.0
            } else {
                let sum: f64 = all_items
                    .iter()
                    .map(|i| match i.state {
                        TransferState::InLibrary => 100.0,
                        TransferState::Organizing => i.progress.clamp(95.0, 100.0),
                        _ => i.progress.clamp(0.0, 100.0),
                    })
                    .sum();
                (sum / all_items.len() as f64).clamp(0.0, 100.0)
            };
            let match_item_key = group_items
                .iter()
                .find(|i| i.can_retry)
                .map(|i| i.item.clone());
            let can_pick_match = match_item_key.is_some();
            let discard_item_key = match_item_key.clone().or_else(|| {
                let kept = group_items.iter().find(|i| i.can_discard)?;
                Some(kept.item.clone())
            });
            let status_label = if needs_attention_count > 0 {
                if group_items
                    .iter()
                    .any(|i| i.state == TransferState::NeedsMatch)
                {
                    "Needs Match".to_string()
                } else {
                    "Needs Attention".to_string()
                }
            } else if active_count > 0 {
                if group_items
                    .iter()
                    .any(|i| i.state == TransferState::Downloading)
                {
                    "Downloading".to_string()
                } else if group_items
                    .iter()
                    .any(|i| i.state == TransferState::Organizing)
                {
                    "Organizing".to_string()
                } else {
                    "Queued".to_string()
                }
            } else if completed_count == total_count && total_count > 0 {
                "In Library".to_string()
            } else if group_items
                .iter()
                .all(|i| i.state == TransferState::Cancelled)
            {
                "Cancelled".to_string()
            } else {
                "Finished".to_string()
            };

            let is_history = group_items.iter().all(|i| i.can_clear);
            let can_dismiss =
                !is_history && group_items.iter().all(|i| i.can_clear || i.can_dismiss);

            TransferGroup {
                group_id,
                batch_id,
                label,
                title,
                artist,
                items: group_items,
                progress,
                active_count,
                needs_attention_count,
                completed_count,
                total_count,
                can_pick_match,
                match_item_key,
                discard_item_key,
                is_history,
                can_dismiss,
                status_label,
            }
        })
        .collect();

    groups.sort_by(|a, b| {
        group_sort_rank(a)
            .cmp(&group_sort_rank(b))
            .then_with(|| a.label.cmp(&b.label))
    });

    let active_count = u32::try_from(items.iter().filter(|i| i.is_active).count()).unwrap_or(0);
    let needs_attention_count =
        u32::try_from(items.iter().filter(|i| i.needs_attention).count()).unwrap_or(0);

    TransferSnapshot {
        connected,
        items,
        groups,
        active_count,
        needs_attention_count,
    }
}

fn transfer_sort_rank(item: &TransferItem) -> u8 {
    if item.needs_attention {
        0
    } else if item.is_active {
        1
    } else if item.state == TransferState::InLibrary {
        2
    } else {
        3
    }
}

fn group_sort_rank(group: &TransferGroup) -> u8 {
    if group.needs_attention_count > 0 {
        0
    } else if group.active_count > 0 {
        1
    } else if group.completed_count == group.total_count && group.total_count > 0 {
        2
    } else {
        3
    }
}

fn map_transfer_item(row: &DownloadProgress) -> TransferItem {
    let (artist, title) = parse_item_display(&row.item, row.batch_label.as_deref());
    let (state, status_label, needs_attention) = match &row.state {
        DownloadState::Queued => {
            let label = match (row.queued_at_source, row.queue_position) {
                (true, Some(pos)) if pos > 0 => format!("Queued (#{pos})"),
                (true, _) => "Waiting in queue".to_string(),
                _ => "Queued".to_string(),
            };
            (TransferState::Queued, label, false)
        }
        DownloadState::InProgress => (TransferState::Downloading, "Downloading".to_string(), false),
        DownloadState::Completed => (TransferState::Organizing, "Organizing".to_string(), false),
        DownloadState::ImportQueued(_) | DownloadState::Importing => {
            (TransferState::Organizing, "Organizing".to_string(), false)
        }
        DownloadState::Imported => match &row.index {
            Some(IndexState::Waiting) => {
                (TransferState::Organizing, "Adding to Library".to_string(), false)
            }
            Some(IndexState::Failed(_)) => (
                TransferState::Failed,
                "Library Scan Needed".to_string(),
                true,
            ),
            _ => (TransferState::InLibrary, "In Library".to_string(), false),
        },
        DownloadState::ImportSkipped => match row.skip {
            Some(SkipKind::AlreadyInLibrary) => (
                TransferState::InLibrary,
                "Already in Library".to_string(),
                false,
            ),
            _ => (TransferState::NeedsMatch, "Needs Match".to_string(), true),
        },
        DownloadState::Failed(_) => (TransferState::Failed, "Failed".to_string(), true),
        DownloadState::Cancelled => (TransferState::Cancelled, "Cancelled".to_string(), false),
    };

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

    let is_active = row.in_flight();
    let can_cancel = matches!(row.state, DownloadState::Queued | DownloadState::InProgress);
    let can_retry = row.retryable && matches!(state, TransferState::NeedsMatch | TransferState::Failed);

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
        status_label,
        progress: row.percent.clamp(0.0, 100.0),
        speed_bps: row.speed.max(0.0),
        size_bytes: row.size,
        transferred_bytes: row.transferred,
        error,
        skip_reason,
        candidate_count,
        can_retry,
        can_cancel,
        can_discard: row.keeps_download(),
        can_clear: row.is_history(),
        can_dismiss: row.can_dismiss(),
        needs_attention,
        is_active,
    }
}

fn parse_item_display(item: &str, batch_label: Option<&str>) -> (String, String) {
    let normalized = item.replace('\\', "/");
    let segments: Vec<&str> = normalized
        .split('/')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    let file_name = segments.last().copied().unwrap_or(item).trim();
    let stem = strip_audio_extension(file_name);
    let clean_title = strip_leading_track_number(stem);

    let artist_from_batch = batch_label
        .and_then(|label| label.split_once(" - "))
        .map(|(artist, _)| artist.trim().to_string())
        .filter(|s| !s.is_empty());

    let artist = artist_from_batch.unwrap_or_else(|| {
        if segments.len() >= 3 {
            segments[segments.len() - 3].to_string()
        } else if segments.len() == 2 {
            segments[0].to_string()
        } else {
            String::new()
        }
    });

    let title = if clean_title.is_empty() {
        file_name.to_string()
    } else {
        clean_title.to_string()
    };
    (artist, title)
}

fn strip_audio_extension(name: &str) -> &str {
    const EXTS: &[&str] = &[
        ".flac", ".mp3", ".m4a", ".opus", ".ogg", ".oga", ".wav", ".aiff", ".aif", ".alac",
        ".aac", ".wma", ".wv", ".ape",
    ];
    let lower = name.to_ascii_lowercase();
    for ext in EXTS {
        if lower.ends_with(ext) && name.len() > ext.len() {
            return &name[..name.len() - ext.len()];
        }
    }
    name
}

fn strip_leading_track_number(stem: &str) -> &str {
    let trimmed = stem.trim();
    let bytes = trimmed.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == 0 || i > 3 || i >= bytes.len() {
        return trimmed;
    }
    let rest = &trimmed[i..];
    for sep in [" - ", ". ", " _ ", "-", ".", " "] {
        if let Some(after) = rest.strip_prefix(sep) {
            let candidate = after.trim();
            if !candidate.is_empty() {
                return candidate;
            }
        }
    }
    trimmed
}

fn clean_user_facing_error(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("beets found no matches.")
        || trimmed.eq_ignore_ascii_case("beets found no matches")
    {
        return "Could not match this release automatically. Pick a match or import as-is."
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

/// Whether the import a request was refused for is still kept, from the refusal's body.
fn refusal_kept(body: &str) -> Option<KeptImport> {
    let mut answer: Value = serde_json::from_str(body).ok()?;
    let details = answer.pointer_mut("/data/ServerError/details")?.take();
    let refusal: ImportRefusal = serde_json::from_value(details).ok()?;
    Some(refusal.kept)
}

fn extract_server_error(raw: String) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "Request failed".to_string();
    }
    if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
        if let Some(msg) = val
            .get("message")
            .and_then(Value::as_str)
            .or_else(|| val.get("error").and_then(Value::as_str))
            .or_else(|| {
                val.get("ServerError")
                    .and_then(Value::as_str)
            })
            .or_else(|| val.as_str())
        {
            if !msg.trim().is_empty() {
                return msg.trim().to_string();
            }
        }
    }
    trimmed.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::ws::{Message as AxumWsMsg, WebSocket, WebSocketUpgrade};
    use axum::http::{header, StatusCode};
    use axum::response::IntoResponse;
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use shared::download::MatchKind;

    #[test]
    fn groups_batch_rows_and_counts_attention() {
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

        let snap = build_snapshot(true, &raw);
        assert!(snap.connected);
        assert_eq!(snap.items.len(), 2);
        assert_eq!(snap.groups.len(), 1);
        assert_eq!(snap.active_count, 1);
        assert_eq!(snap.needs_attention_count, 1);

        let group = &snap.groups[0];
        assert_eq!(group.label, "Boards of Canada - Geogaddi");
        assert_eq!(group.status_label, "Needs Match");
        assert!(group.can_pick_match);
        assert_eq!(
            group.match_item_key.as_deref(),
            Some("Boards of Canada/Geogaddi/01 - Ready Lets Go.flac")
        );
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
                let imported = DownloadProgress::queued(
                    "dl-1".into(),
                    "peer1".into(),
                    "Artist/Album/01 - Song.flac".into(),
                    1024,
                )
                .with_batch("b1".into(), "Artist - Album".into())
                .with_state(DownloadState::Imported);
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

        client
            .cancel_download("dl-1", "peer1", Some("slskd"))
            .await
            .unwrap();
        let choices = client
            .fetch_import_choices("Artist/Album/01 - Song.flac")
            .await
            .unwrap();
        assert_eq!(choices.kind, MatchKind::Album);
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
        let client = TransfersClient::new(
            crate::test_http_client(),
            Some(format!("http://{addr}")),
            Arc::new(RwLock::new(Some(SoulbeetAuth::Bearer("jwt".into())))),
        );
        client.inner.write().await.raw_rows = rows
            .into_iter()
            .map(|row| (row.item.clone(), row))
            .collect();
        (client, requests)
    }

    #[tokio::test]
    async fn clearing_history_asks_the_server_for_nothing_and_keeps_unfinished_work() {
        for status in [StatusCode::OK, StatusCode::NOT_FOUND] {
            let (client, requests) = client_with(mixed_album(), status, json!([])).await;
            let snapshot = client.snapshot().await;
            let listed = |may: fn(&TransferItem) -> bool| -> Vec<String> {
                let items = snapshot.items.iter().filter(|i| may(i));
                items.map(|i| i.item.clone()).collect()
            };
            assert_eq!(listed(|i| i.can_clear), ["listed.flac", "owned.flac"]);
            // Even asked for every row there is.
            assert_eq!(client.clear_history(&listed(|_| true)).await, 2);

            assert_eq!(*requests.lock().unwrap(), Vec::<String>::new());
            let mut left: Vec<String> = (client.snapshot().await.items.into_iter())
                .map(|i| i.item)
                .collect();
            left.sort();
            assert_eq!(
                left,
                [
                    "adding.flac",
                    "failed-download.flac",
                    "failed-import.flac",
                    "needs-match.flac",
                    "owned-copy-kept.flac",
                    "queued.flac",
                ]
            );
        }
    }

    #[tokio::test]
    async fn an_album_keeps_its_total_once_its_finished_songs_are_cleared() {
        let (client, _) = client_with(mixed_album(), StatusCode::OK, json!(null)).await;
        let before = client.snapshot().await.groups.remove(0);
        assert_eq!(
            (before.title.as_str(), before.artist.as_str()),
            ("Night Garden", "Hollow Pines")
        );
        assert_eq!((before.completed_count, before.total_count), (3, 8));
        assert_eq!(
            before.discard_item_key.as_deref(),
            Some("failed-import.flac")
        );

        client
            .clear_history(&["listed.flac".into(), "owned.flac".into()])
            .await;
        let after = client.snapshot().await.groups.remove(0);
        assert_eq!(after.items.len(), 6);
        assert_eq!((after.completed_count, after.total_count), (3, 8));
        assert_eq!(after.progress, before.progress);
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
        assert!(!snapshot.groups[0].can_dismiss && !snapshot.groups[0].is_history);
        assert!(requests.lock().unwrap().is_empty());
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
            assert!(snapshot.items.iter().any(|i| i.item == kept && i.can_retry));
        }
    }

    /// As the server words it.
    fn refusal(kept: &str) -> Value {
        json!({
            "message": "error running server function: Nothing to retry",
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
        let snapshot = client.snapshot().await;
        let row = snapshot
            .items
            .iter()
            .find(|i| i.item == "needs-match.flac")
            .unwrap();
        assert!(!row.can_retry && !row.can_discard);

        let (client, _) = client_with(mixed_album(), conflict, refusal("Kept")).await;
        assert!(client
            .discard_downloads("needs-match.flac", "s1")
            .await
            .is_err());
        let snapshot = client.snapshot().await;
        assert!(snapshot
            .items
            .iter()
            .any(|i| i.item == "needs-match.flac" && i.can_discard));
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
        use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};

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
