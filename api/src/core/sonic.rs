//! Background sonic audio feature indexer and in-memory embedding matrix (`SonicIndex`).
//!
//! Runs gently in the background only when the optional Python/ONNX runtime is present
//! (`:full` image or local dev setup). On `:light` and `:medium` builds, `start()` hydrates any
//! persisted rows into `SonicIndex` and exits immediately with zero background tasks and zero idle
//! worker RAM.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex, RwLock};
use std::time::{Duration, Instant};

use shared::endless::{
    SonicControlAction, SonicIndexStatus, SonicIndexerState, SonicNeighborsResponse,
};
use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};
use soulbeet::navidrome::models::NativeSong;
use soulbeet::navidrome::NavidromeClient;
use soulbeet::sonic::{
    decode_f16_le, encode_f16_le, file_key, l2_normalize, probe_sonic_runtime, SonicIndex,
    SonicRuntimeInfo, SonicTrackEntry, SonicWorkerError, SonicWorkerProcess,
    DEFAULT_TOP_NEIGHBORS_K,
};
use sqlx::SqlitePool;
use tokio::sync::Notify;
use tracing::{debug, info, warn};

use crate::config::CONFIG;
use crate::core::delete_guard::paths as navidrome_paths;
use crate::core::library_import::COORDINATOR;
use crate::db::DB;
use crate::import_queue::IMPORT_QUEUE;
use crate::models::track_audio_features::TrackAudioFeatureRow;
use crate::models::user::User;
use crate::services;
use crate::transfer_registry::TransferRegistry;

/// Schema/model version written to `track_audio_features.analyzer_version`.
/// Bump this whenever the embedding model or feature extraction pipeline changes.
pub const ANALYZER_VERSION: i64 = 1;

const MIN_WORKERS: u8 = 1;
const MAX_WORKERS: u8 = 4;
const MAX_PRIORITY_QUEUE: usize = 10_000;
const YIELD_RECHECK_INTERVAL: Duration = Duration::from_secs(5);
const YIELD_WORKER_GRACE: Duration = Duration::from_secs(15);
const IDLE_SWEEP_INTERVAL: Duration = Duration::from_secs(10 * 60);
const NO_NAVIDROME_RETRY_INTERVAL: Duration = Duration::from_secs(60);
const SPAWN_FAILURE_BACKOFF: Duration = Duration::from_secs(30);
const PRIORITY_CHECK_BATCH: usize = 25;
const EXPORT_EPOCH_TRACK_STRIDE: u64 = 50;
const MAX_CACHED_NEIGHBOR_USERS: usize = 64;

/// Process-wide Sonic indexer manager and live embedding matrix.
pub static SONIC: LazyLock<SonicManager> = LazyLock::new(SonicManager::new);

/// Starts the background sonic indexer task (idempotent).
pub fn start() {
    SONIC.start_background();
}

struct PendingSong {
    file_key: String,
    song: NativeSong,
    navidrome: Arc<NavidromeClient>,
}

struct CachedUserNeighbors {
    catalog_hash: u64,
    export_epoch: u64,
    version: u64,
    response: SonicNeighborsResponse,
    cached_at: Instant,
}

/// Manages the in-memory `SonicIndex` and optional background ONNX worker processes.
pub struct SonicManager {
    runtime: SonicRuntimeInfo,
    index: RwLock<SonicIndex>,
    export_epoch: AtomicU64,
    analyzed_since_epoch: AtomicU64,
    neighbors_cache: Mutex<HashMap<String, CachedUserNeighbors>>,
    paused: AtomicBool,
    workers: AtomicU8,
    worker_scale_epoch: AtomicU64,
    analyzed_tracks: AtomicU64,
    failed_tracks: AtomicU64,
    total_tracks: AtomicU64,
    pending_tracks: AtomicU64,
    indexing: AtomicBool,
    yield_reason: RwLock<Option<String>>,
    last_error: RwLock<Option<String>>,
    rescan_requested: AtomicBool,
    notify: Notify,
    priority_song_ids: Mutex<VecDeque<String>>,
    started: AtomicBool,
}

impl SonicManager {
    fn new() -> Self {
        let runtime = probe_sonic_runtime();
        let workers = std::env::var("SOULBEET_SONIC_WORKERS")
            .ok()
            .and_then(|raw| raw.trim().parse::<u8>().ok())
            .map(|n| n.clamp(MIN_WORKERS, MAX_WORKERS))
            .unwrap_or(MIN_WORKERS);
        Self::with_runtime(runtime, workers)
    }

    pub(crate) fn with_runtime(runtime: SonicRuntimeInfo, workers: u8) -> Self {
        Self {
            runtime,
            index: RwLock::new(SonicIndex::default()),
            export_epoch: AtomicU64::new(0),
            analyzed_since_epoch: AtomicU64::new(0),
            neighbors_cache: Mutex::new(HashMap::new()),
            paused: AtomicBool::new(false),
            workers: AtomicU8::new(workers.clamp(MIN_WORKERS, MAX_WORKERS)),
            worker_scale_epoch: AtomicU64::new(0),
            analyzed_tracks: AtomicU64::new(0),
            failed_tracks: AtomicU64::new(0),
            total_tracks: AtomicU64::new(0),
            pending_tracks: AtomicU64::new(0),
            indexing: AtomicBool::new(false),
            yield_reason: RwLock::new(None),
            last_error: RwLock::new(None),
            rescan_requested: AtomicBool::new(false),
            notify: Notify::new(),
            priority_song_ids: Mutex::new(VecDeque::new()),
            started: AtomicBool::new(false),
        }
    }

    /// Whether the local Python/ONNX runtime and ffmpeg binary are installed and usable.
    pub fn is_available(&self) -> bool {
        self.runtime.available
    }

    /// Whether the in-memory embedding matrix currently holds at least one analyzed track.
    pub fn has_embeddings(&self) -> bool {
        let index = self.index.read().unwrap_or_else(|e| e.into_inner());
        !index.is_empty()
    }

    /// Reference to the live in-memory embedding matrix.
    pub fn index(&self) -> &RwLock<SonicIndex> {
        &self.index
    }

    /// Current status snapshot for the admin/client Sonic status endpoint.
    pub fn status(&self) -> SonicIndexStatus {
        let available = self.is_available();
        let paused = self.paused.load(Ordering::SeqCst);
        let yield_reason = self
            .yield_reason
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let last_error = self
            .last_error
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let indexing = self.indexing.load(Ordering::SeqCst);

        let state = if !available {
            SonicIndexerState::Unavailable
        } else if paused {
            SonicIndexerState::Paused
        } else if yield_reason.is_some() {
            SonicIndexerState::Yielding
        } else if indexing {
            SonicIndexerState::Indexing
        } else {
            SonicIndexerState::Idle
        };

        let total_tracks = self.total_tracks.load(Ordering::SeqCst);
        let raw_analyzed = self.analyzed_tracks.load(Ordering::SeqCst);
        let analyzed_tracks = if total_tracks > 0 {
            raw_analyzed.min(total_tracks)
        } else {
            raw_analyzed
        };

        SonicIndexStatus {
            available,
            state,
            analyzed_tracks,
            total_tracks,
            pending_tracks: self.pending_tracks.load(Ordering::SeqCst),
            failed_tracks: self.failed_tracks.load(Ordering::SeqCst),
            workers: self.workers.load(Ordering::SeqCst),
            paused,
            yield_reason,
            model_name: self.runtime.model_name.clone(),
            last_error,
        }
    }

    /// Applies an administrative control command (`Pause`, `Resume`, `Rescan`, `SetWorkers`).
    pub fn control(&self, action: SonicControlAction) -> Result<SonicIndexStatus, Failure> {
        if !self.is_available() {
            return Err(Failure::new(
                FailureCode::InvalidInput,
                Stage::Input,
                RetryAdvice::NotRetryable,
                "Sonic audio analysis is not available in this server build",
            ));
        }

        match action {
            SonicControlAction::Pause => {
                self.paused.store(true, Ordering::SeqCst);
                self.notify.notify_one();
            }
            SonicControlAction::Resume => {
                self.paused.store(false, Ordering::SeqCst);
                self.notify.notify_one();
            }
            SonicControlAction::Rescan => {
                self.rescan_requested.store(true, Ordering::SeqCst);
                self.paused.store(false, Ordering::SeqCst);
                self.notify.notify_one();
            }
            SonicControlAction::SetWorkers { workers } => {
                if !(MIN_WORKERS..=MAX_WORKERS).contains(&workers) {
                    return Err(Failure::new(
                        FailureCode::InvalidInput,
                        Stage::Input,
                        RetryAdvice::NotRetryable,
                        format!(
                            "Sonic worker count must be {MIN_WORKERS} to {MAX_WORKERS}, not {workers}"
                        ),
                    ));
                }
                let prev = self.workers.swap(workers, Ordering::SeqCst);
                if workers != prev {
                    self.worker_scale_epoch.fetch_add(1, Ordering::SeqCst);
                }
                self.notify.notify_one();
            }
        }
        Ok(self.status())
    }

    fn should_break_for_scale_up(&self, batch_scale_epoch: u64, live_slots: usize) -> bool {
        let desired = self
            .workers
            .load(Ordering::SeqCst)
            .clamp(MIN_WORKERS, MAX_WORKERS) as usize;
        self.worker_scale_epoch.load(Ordering::SeqCst) != batch_scale_epoch && desired > live_slots
    }

    fn bump_export_epoch(&self) {
        self.export_epoch.fetch_add(1, Ordering::SeqCst);
    }

    fn note_track_analyzed(&self) {
        let count = self.analyzed_since_epoch.fetch_add(1, Ordering::SeqCst) + 1;
        if count >= EXPORT_EPOCH_TRACK_STRIDE {
            self.analyzed_since_epoch.store(0, Ordering::SeqCst);
            self.bump_export_epoch();
        }
    }

    fn flush_export_epoch(&self) {
        if self.analyzed_since_epoch.swap(0, Ordering::SeqCst) > 0 {
            self.bump_export_epoch();
        }
    }

    /// Exports the precomputed top-K nearest neighbors graph scoped strictly to `allowed_song_ids`
    /// for `user_id`, computing the O(N^2) matrix off-thread inside `spawn_blocking` and caching
    /// the result by `(catalog_hash, export_epoch)`.
    ///
    /// When `since_version` matches the cached non-zero version, returns an empty `entries`
    /// slice immediately so clients skip redundant graph downloads.
    pub async fn export_neighbors_for_user(
        &self,
        user_id: &str,
        allowed_song_ids: &HashSet<String>,
        since_version: Option<u64>,
    ) -> SonicNeighborsResponse {
        let catalog_hash = hash_song_id_set(allowed_song_ids);
        let epoch = self.export_epoch.load(Ordering::SeqCst);

        {
            let cache = self
                .neighbors_cache
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if let Some(cached) = cache.get(user_id) {
                if cached.catalog_hash == catalog_hash && cached.export_epoch == epoch {
                    if let Some(since) = since_version {
                        if since == cached.version && cached.version > 0 {
                            return SonicNeighborsResponse {
                                version: cached.version,
                                available: cached.response.available,
                                entries: Vec::new(),
                            };
                        }
                    }
                    return cached.response.clone();
                }
            }
        }

        // Copy only this user's allowed vectors under a microsecond read lock, then drop the lock
        // before doing any dot-product work.
        let (snapshot, index_rev) = {
            let index = self.index.read().unwrap_or_else(|e| e.into_inner());
            (index.snapshot_for_songs(allowed_song_ids), index.revision())
        };

        if snapshot.is_empty() {
            let resp = SonicNeighborsResponse {
                version: 0,
                available: false,
                entries: Vec::new(),
            };
            self.insert_cached_neighbors(user_id, catalog_hash, epoch, 0, resp.clone());
            return resp;
        }

        let snapshot_len = snapshot.len() as u64;
        let version = neighbors_version(catalog_hash, epoch, index_rev, snapshot_len);
        if let Some(since) = since_version {
            if since == version && version > 0 {
                return SonicNeighborsResponse {
                    version,
                    available: true,
                    entries: Vec::new(),
                };
            }
        }

        let entries = tokio::task::spawn_blocking(move || {
            snapshot.compute_top_neighbors(DEFAULT_TOP_NEIGHBORS_K)
        })
        .await
        .unwrap_or_default();

        let resp = SonicNeighborsResponse {
            version,
            available: true,
            entries,
        };
        self.insert_cached_neighbors(user_id, catalog_hash, epoch, version, resp.clone());
        resp
    }

    fn insert_cached_neighbors(
        &self,
        user_id: &str,
        catalog_hash: u64,
        export_epoch: u64,
        version: u64,
        response: SonicNeighborsResponse,
    ) {
        let mut cache = self
            .neighbors_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if cache.len() >= MAX_CACHED_NEIGHBOR_USERS && !cache.contains_key(user_id) {
            if let Some(oldest_key) = cache
                .iter()
                .min_by_key(|(_, v)| v.cached_at)
                .map(|(k, _)| k.clone())
            {
                cache.remove(&oldest_key);
            }
        }
        cache.insert(
            user_id.to_string(),
            CachedUserNeighbors {
                catalog_hash,
                export_epoch,
                version,
                response,
                cached_at: Instant::now(),
            },
        );
    }

    /// Prioritizes newly imported `song_id`s at the front of the indexing queue and wakes the
    /// background loop immediately.
    pub fn enqueue_song_ids(&self, song_ids: Vec<String>) {
        if song_ids.is_empty() {
            return;
        }
        {
            let mut queue = self
                .priority_song_ids
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            for id in song_ids {
                let trimmed = id.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if queue.len() >= MAX_PRIORITY_QUEUE {
                    queue.pop_front();
                }
                queue.push_back(trimmed.to_string());
            }
        }
        self.notify.notify_one();
    }

    fn drain_priority_ids(&self) -> Vec<String> {
        let mut queue = self
            .priority_song_ids
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        queue.drain(..).collect()
    }

    fn has_priority_ids(&self) -> bool {
        let queue = self
            .priority_song_ids
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        !queue.is_empty()
    }

    fn set_yield_reason(&self, reason: Option<String>) {
        let mut guard = self.yield_reason.write().unwrap_or_else(|e| e.into_inner());
        *guard = reason;
    }

    fn set_last_error(&self, err: Option<String>) {
        let mut guard = self.last_error.write().unwrap_or_else(|e| e.into_inner());
        *guard = err;
    }

    /// Hydrates `SonicIndex` and counters from SQLite for `ANALYZER_VERSION`.
    pub(crate) async fn hydrate_from_db(&self, db: &SqlitePool) {
        match TrackAudioFeatureRow::list_valid_for_version(db, ANALYZER_VERSION).await {
            Ok(rows) => {
                let mut loaded = 0u64;
                {
                    let mut index = self.index.write().unwrap_or_else(|e| e.into_inner());
                    for row in rows {
                        if let Some(entry) = row_to_entry(&row) {
                            index.upsert(entry);
                            loaded += 1;
                        }
                    }
                }
                match TrackAudioFeatureRow::counts_for_version(db, ANALYZER_VERSION).await {
                    Ok((analyzed, failed)) => {
                        self.analyzed_tracks.store(analyzed, Ordering::SeqCst);
                        self.failed_tracks.store(failed, Ordering::SeqCst);
                    }
                    Err(_) => {
                        self.analyzed_tracks.store(loaded, Ordering::SeqCst);
                    }
                }
                if loaded > 0 {
                    self.bump_export_epoch();
                    info!(
                        "Loaded {loaded} sonic track embeddings into memory (version {ANALYZER_VERSION})"
                    );
                }
            }
            Err(e) => {
                warn!("Failed to load cached sonic features from database: {e}");
                self.set_last_error(Some(format!("Database load failed: {e}")));
            }
        }
    }

    fn start_background(&'static self) {
        if self.started.swap(true, Ordering::SeqCst) {
            return;
        }
        tokio::spawn(async move {
            self.hydrate_from_db(&DB).await;

            if !self.is_available() {
                debug!(
                    reason = self
                        .runtime
                        .missing_reason
                        .as_deref()
                        .unwrap_or("unavailable"),
                    "Sonic audio analysis runtime not present; skipping background indexer"
                );
                return;
            }

            info!(
                model = %self.runtime.model_name,
                workers = self.workers.load(Ordering::SeqCst),
                "Starting gentle background sonic audio indexer"
            );
            self.run_loop().await;
        });
    }

    async fn run_loop(&'static self) {
        let mut workers: Vec<SonicWorkerProcess> = Vec::new();
        let mut yielding_since: Option<Instant> = None;

        loop {
            if self.rescan_requested.swap(false, Ordering::SeqCst) {
                shutdown_workers(&mut workers).await;
                self.indexing.store(false, Ordering::SeqCst);
                self.set_yield_reason(None);
                self.set_last_error(None);
                match TrackAudioFeatureRow::clear_all(&DB).await {
                    Ok(cleared) => {
                        info!("Sonic rescan requested: cleared {cleared} cached feature rows");
                    }
                    Err(e) => {
                        warn!("Failed to clear track_audio_features during rescan: {e}");
                        self.set_last_error(Some(format!("Rescan clear failed: {e}")));
                    }
                }
                {
                    let mut index = self.index.write().unwrap_or_else(|e| e.into_inner());
                    *index = SonicIndex::default();
                }
                {
                    let mut cache = self
                        .neighbors_cache
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    cache.clear();
                }
                self.analyzed_since_epoch.store(0, Ordering::SeqCst);
                self.bump_export_epoch();
                self.analyzed_tracks.store(0, Ordering::SeqCst);
                self.failed_tracks.store(0, Ordering::SeqCst);
                self.pending_tracks.store(0, Ordering::SeqCst);
                yielding_since = None;
            }

            if self.paused.load(Ordering::SeqCst) {
                shutdown_workers(&mut workers).await;
                self.indexing.store(false, Ordering::SeqCst);
                self.set_yield_reason(None);
                yielding_since = None;
                self.notify.notified().await;
                continue;
            }

            if let Some(reason) = current_yield_reason() {
                self.indexing.store(false, Ordering::SeqCst);
                self.set_yield_reason(Some(reason.to_string()));
                let since = *yielding_since.get_or_insert_with(Instant::now);
                if !workers.is_empty() && since.elapsed() >= YIELD_WORKER_GRACE {
                    shutdown_workers(&mut workers).await;
                }
                tokio::select! {
                    _ = self.notify.notified() => {}
                    _ = tokio::time::sleep(YIELD_RECHECK_INTERVAL) => {}
                }
                continue;
            }
            self.set_yield_reason(None);
            yielding_since = None;

            let catalog = collect_navidrome_catalog(&DB).await;
            if catalog.is_empty() {
                shutdown_workers(&mut workers).await;
                self.indexing.store(false, Ordering::SeqCst);
                self.total_tracks.store(0, Ordering::SeqCst);
                self.pending_tracks.store(0, Ordering::SeqCst);
                tokio::select! {
                    _ = self.notify.notified() => {}
                    _ = tokio::time::sleep(NO_NAVIDROME_RETRY_INTERVAL) => {}
                }
                continue;
            }

            let pending = match self.compute_pending(&DB, catalog).await {
                Ok(list) => list,
                Err(e) => {
                    warn!("Sonic indexer failed to diff catalog against DB: {e}");
                    self.set_last_error(Some(e));
                    shutdown_workers(&mut workers).await;
                    self.indexing.store(false, Ordering::SeqCst);
                    tokio::select! {
                        _ = self.notify.notified() => {}
                        _ = tokio::time::sleep(NO_NAVIDROME_RETRY_INTERVAL) => {}
                    }
                    continue;
                }
            };

            if pending.is_empty() {
                shutdown_workers(&mut workers).await;
                self.indexing.store(false, Ordering::SeqCst);
                tokio::select! {
                    _ = self.notify.notified() => {}
                    _ = tokio::time::sleep(IDLE_SWEEP_INTERVAL) => {}
                }
                continue;
            }

            self.indexing.store(true, Ordering::SeqCst);
            let queue = Arc::new(tokio::sync::Mutex::new(VecDeque::from(pending)));
            let processed_since_priority = Arc::new(AtomicU64::new(0));

            loop {
                if self.paused.load(Ordering::SeqCst)
                    || self.rescan_requested.load(Ordering::SeqCst)
                    || current_yield_reason().is_some()
                    || (self.has_priority_ids()
                        && processed_since_priority.load(Ordering::SeqCst)
                            >= PRIORITY_CHECK_BATCH as u64)
                {
                    break;
                }
                if queue.lock().await.is_empty() {
                    break;
                }

                let batch_scale_epoch = self.worker_scale_epoch.load(Ordering::SeqCst);
                let target_workers = self
                    .workers
                    .load(Ordering::SeqCst)
                    .clamp(MIN_WORKERS, MAX_WORKERS) as usize;
                while workers.len() > target_workers {
                    if let Some(w) = workers.pop() {
                        w.shutdown().await;
                    }
                }
                while workers.len() < target_workers {
                    match SonicWorkerProcess::spawn(&self.runtime) {
                        Ok(w) => workers.push(w),
                        Err(e) => {
                            warn!("Failed to spawn sonic worker process: {e}");
                            self.set_last_error(Some(e.to_string()));
                            break;
                        }
                    }
                }
                if workers.is_empty() {
                    self.indexing.store(false, Ordering::SeqCst);
                    tokio::select! {
                        _ = self.notify.notified() => {}
                        _ = tokio::time::sleep(SPAWN_FAILURE_BACKOFF) => {}
                    }
                    break;
                }

                let active_workers = std::mem::take(&mut workers);
                let live_slots = Arc::new(AtomicUsize::new(active_workers.len()));

                let mut handles = Vec::with_capacity(active_workers.len());
                for (slot, worker) in active_workers.into_iter().enumerate() {
                    let queue = Arc::clone(&queue);
                    let processed_counter = Arc::clone(&processed_since_priority);
                    let live_slots = Arc::clone(&live_slots);
                    handles.push(tokio::spawn(async move {
                        self.run_worker_slot(
                            slot,
                            batch_scale_epoch,
                            live_slots,
                            worker,
                            queue,
                            processed_counter,
                        )
                        .await
                    }));
                }

                for handle in handles {
                    if let Ok(Some(w)) = handle.await {
                        workers.push(w);
                    }
                }
                self.flush_export_epoch();
                if workers.is_empty() {
                    break;
                }
            }
        }
    }

    async fn run_worker_slot(
        &'static self,
        slot: usize,
        batch_scale_epoch: u64,
        live_slots: Arc<AtomicUsize>,
        mut worker: SonicWorkerProcess,
        queue: Arc<tokio::sync::Mutex<VecDeque<PendingSong>>>,
        processed_counter: Arc<AtomicU64>,
    ) -> Option<SonicWorkerProcess> {
        loop {
            if self.paused.load(Ordering::SeqCst)
                || self.rescan_requested.load(Ordering::SeqCst)
                || current_yield_reason().is_some()
            {
                return Some(worker);
            }
            let desired = self
                .workers
                .load(Ordering::SeqCst)
                .clamp(MIN_WORKERS, MAX_WORKERS) as usize;
            if slot >= desired {
                live_slots.fetch_sub(1, Ordering::SeqCst);
                worker.shutdown().await;
                return None;
            }
            if self.should_break_for_scale_up(batch_scale_epoch, live_slots.load(Ordering::SeqCst))
            {
                // Yield the active batch cleanly so `run_loop` spawns additional workers
                // immediately without discarding this warm worker process.
                return Some(worker);
            }
            if self.has_priority_ids()
                && processed_counter.load(Ordering::SeqCst) >= PRIORITY_CHECK_BATCH as u64
            {
                return Some(worker);
            }

            let next_item = {
                let mut guard = queue.lock().await;
                guard.pop_front()
            };
            let Some(item) = next_item else {
                return Some(worker);
            };

            let (input, headers) = resolve_audio_input(&DB, &item.song, &item.navidrome).await;
            let file_size = item.song.size as i64;
            let file_mtime = item.song.updated_at.timestamp();

            match worker.analyze(&input, &headers).await {
                Ok(mut result) => {
                    if !l2_normalize(&mut result.embedding) {
                        let msg = "zero-norm embedding returned by worker".to_string();
                        self.record_track_failure(
                            &item.file_key,
                            &item.song.id,
                            file_size,
                            file_mtime,
                            &msg,
                        )
                        .await;
                    } else {
                        let blob = encode_f16_le(&result.embedding);
                        let row = TrackAudioFeatureRow {
                            file_key: item.file_key.clone(),
                            song_id: item.song.id.clone(),
                            file_size,
                            file_mtime,
                            analyzer_version: ANALYZER_VERSION,
                            bpm: result.bpm.map(f64::from),
                            camelot_key: result.camelot_key.clone(),
                            energy: result.energy.map(f64::from),
                            embedding_dim: result.embedding.len() as i64,
                            embedding_f16: blob,
                            error: None,
                            analyzed_at: String::new(),
                        };
                        match TrackAudioFeatureRow::upsert(&DB, &row).await {
                            Ok(()) => {
                                {
                                    let mut index =
                                        self.index.write().unwrap_or_else(|e| e.into_inner());
                                    index.upsert(SonicTrackEntry {
                                        song_id: item.song.id.clone(),
                                        bpm: result.bpm,
                                        camelot_key: result.camelot_key,
                                        energy: result.energy,
                                        embedding: result.embedding,
                                    });
                                }
                                self.analyzed_tracks.fetch_add(1, Ordering::SeqCst);
                                self.note_track_analyzed();
                                decrement_saturating(&self.pending_tracks);
                            }
                            Err(e) => {
                                warn!(
                                    song_id = %item.song.id,
                                    "Failed to store sonic features in DB: {e}"
                                );
                                self.set_last_error(Some(format!("DB write failed: {e}")));
                                decrement_saturating(&self.pending_tracks);
                            }
                        }
                    }
                }
                Err(SonicWorkerError::AnalysisFailed(msg)) | Err(SonicWorkerError::Protocol(msg)) => {
                    self.record_track_failure(
                        &item.file_key,
                        &item.song.id,
                        file_size,
                        file_mtime,
                        &msg,
                    )
                    .await;
                }
                Err(
                    err @ (SonicWorkerError::Timeout(_)
                    | SonicWorkerError::Crashed { .. }
                    | SonicWorkerError::Io(_)),
                ) => {
                    let msg = err.to_string();
                    warn!(
                        song_id = %item.song.id,
                        "Sonic worker died/timed out on track, respawning: {msg}"
                    );
                    self.record_track_failure(
                        &item.file_key,
                        &item.song.id,
                        file_size,
                        file_mtime,
                        &msg,
                    )
                    .await;
                    worker.shutdown().await;
                    match SonicWorkerProcess::spawn(&self.runtime) {
                        Ok(fresh) => worker = fresh,
                        Err(spawn_err) => {
                            warn!("Failed to respawn sonic worker: {spawn_err}");
                            self.set_last_error(Some(spawn_err.to_string()));
                            live_slots.fetch_sub(1, Ordering::SeqCst);
                            return None;
                        }
                    }
                }
                Err(err @ (SonicWorkerError::Spawn(_) | SonicWorkerError::Unavailable(_))) => {
                    self.set_last_error(Some(err.to_string()));
                    live_slots.fetch_sub(1, Ordering::SeqCst);
                    worker.shutdown().await;
                    return None;
                }
            }

            processed_counter.fetch_add(1, Ordering::SeqCst);
        }
    }

    async fn record_track_failure(
        &self,
        file_key: &str,
        song_id: &str,
        file_size: i64,
        file_mtime: i64,
        msg: &str,
    ) {
        self.set_last_error(Some(msg.to_string()));
        if let Err(e) = TrackAudioFeatureRow::mark_failed(
            &DB,
            file_key,
            song_id,
            file_size,
            file_mtime,
            ANALYZER_VERSION,
            msg,
        )
        .await
        {
            warn!(song_id = %song_id, "Failed to record sonic failure in DB: {e}");
        } else {
            self.failed_tracks.fetch_add(1, Ordering::SeqCst);
        }
        decrement_saturating(&self.pending_tracks);
    }

    async fn compute_pending(
        &self,
        db: &SqlitePool,
        catalog: Vec<PendingSong>,
    ) -> Result<Vec<PendingSong>, String> {
        let total = catalog.len() as u64;
        self.total_tracks.store(total, Ordering::SeqCst);

        let mut index_changed = false;

        // Prune stale DB/index rows whose file_key no longer exists in the live catalog.
        if !catalog.is_empty() {
            let live_keys: HashSet<&str> = catalog.iter().map(|p| p.file_key.as_str()).collect();
            let live_song_ids: HashSet<&str> = catalog.iter().map(|p| p.song.id.as_str()).collect();
            if let Ok(stored) = TrackAudioFeatureRow::list_all_keys_and_song_ids(db).await {
                let mut stale_keys = Vec::new();
                let mut stale_song_ids = Vec::new();
                for (fk, sid) in stored {
                    if !live_keys.contains(fk.as_str()) {
                        stale_keys.push(fk);
                        if !live_song_ids.contains(sid.as_str()) {
                            stale_song_ids.push(sid);
                        }
                    }
                }
                if !stale_keys.is_empty() {
                    if let Ok(removed) =
                        TrackAudioFeatureRow::delete_by_file_keys(db, &stale_keys).await
                    {
                        if removed > 0 {
                            debug!("Pruned {removed} stale track_audio_features rows");
                        }
                    }
                    if !stale_song_ids.is_empty() {
                        let mut index = self.index.write().unwrap_or_else(|e| e.into_inner());
                        for sid in &stale_song_ids {
                            if index.remove(sid) {
                                index_changed = true;
                            }
                        }
                    }
                }
            }
        }

        let all_keys: Vec<String> = catalog.iter().map(|p| p.file_key.clone()).collect();
        let existing = TrackAudioFeatureRow::get_by_file_keys(db, &all_keys).await?;

        let mut pending = Vec::new();
        for item in catalog {
            let file_size = item.song.size as i64;
            let file_mtime = item.song.updated_at.timestamp();
            if let Some(row) = existing.get(&item.file_key) {
                if row.file_size == file_size
                    && row.file_mtime == file_mtime
                    && row.analyzer_version == ANALYZER_VERSION
                {
                    if row.error.is_none() && row.embedding_dim > 0 && !row.embedding_f16.is_empty()
                    {
                        if row.song_id != item.song.id {
                            let _ = TrackAudioFeatureRow::update_song_id_for_file_key(
                                db,
                                &item.file_key,
                                &item.song.id,
                            )
                            .await;
                            let mut renamed = row.clone();
                            renamed.song_id = item.song.id.clone();
                            if let Some(entry) = row_to_entry(&renamed) {
                                let mut index =
                                    self.index.write().unwrap_or_else(|e| e.into_inner());
                                index.remove(&row.song_id);
                                index.upsert(entry);
                                index_changed = true;
                            }
                        } else {
                            let missing_in_mem = {
                                let index = self.index.read().unwrap_or_else(|e| e.into_inner());
                                index.get_vector(&item.song.id).is_none()
                            };
                            if missing_in_mem {
                                if let Some(entry) = row_to_entry(row) {
                                    let mut index =
                                        self.index.write().unwrap_or_else(|e| e.into_inner());
                                    index.upsert(entry);
                                    index_changed = true;
                                }
                            }
                        }
                    }
                    continue;
                }
            }
            pending.push(item);
        }

        if index_changed {
            self.bump_export_epoch();
        }

        let priority_order = self.drain_priority_ids();
        if !priority_order.is_empty() {
            let priority_rank: HashMap<&str, usize> = priority_order
                .iter()
                .enumerate()
                .map(|(idx, id)| (id.as_str(), idx))
                .collect();
            pending.sort_by_key(|item| {
                priority_rank
                    .get(item.song.id.as_str())
                    .copied()
                    .unwrap_or(usize::MAX)
            });
        }

        self.pending_tracks
            .store(pending.len() as u64, Ordering::SeqCst);
        if let Ok((analyzed, failed)) =
            TrackAudioFeatureRow::counts_for_version(db, ANALYZER_VERSION).await
        {
            self.analyzed_tracks.store(analyzed, Ordering::SeqCst);
            self.failed_tracks.store(failed, Ordering::SeqCst);
        }

        Ok(pending)
    }
}

fn current_yield_reason() -> Option<&'static str> {
    if TransferRegistry::global().has_active_transfers() {
        Some("Active downloads")
    } else if IMPORT_QUEUE.is_busy() {
        Some("Beets import running")
    } else if COORDINATOR.has_active_batches() {
        Some("Library import running")
    } else {
        None
    }
}

async fn shutdown_workers(workers: &mut Vec<SonicWorkerProcess>) {
    for w in workers.drain(..) {
        w.shutdown().await;
    }
}

fn decrement_saturating(counter: &AtomicU64) {
    let _ = counter.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |v| {
        Some(v.saturating_sub(1))
    });
}

fn hash_song_id_set(song_ids: &HashSet<String>) -> u64 {
    let mut sum: u64 = 0;
    let mut xor: u64 = 0;
    for id in song_ids {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for &b in id.as_bytes() {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        h = splitmix64(h);
        sum = sum.wrapping_add(h);
        xor ^= h.rotate_left(17);
    }
    let mixed = sum
        ^ xor.rotate_left(31)
        ^ (song_ids.len() as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    splitmix64(mixed)
}

fn neighbors_version(
    catalog_hash: u64,
    export_epoch: u64,
    index_revision: u64,
    snapshot_len: u64,
) -> u64 {
    let mixed = catalog_hash
        ^ export_epoch
            .wrapping_mul(0x9e37_79b9_7f4a_7c15)
            .rotate_left(13)
        ^ index_revision
            .wrapping_mul(0xbf58_476d_1ce4_e5b9)
            .rotate_left(29)
        ^ snapshot_len.wrapping_mul(0x94d0_49bb_1331_11eb);
    let v = splitmix64(mixed);
    if v == 0 { 1 } else { v }
}

fn splitmix64(mut x: u64) -> u64 {
    x ^= x >> 30;
    x = x.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

fn row_to_entry(row: &TrackAudioFeatureRow) -> Option<SonicTrackEntry> {
    if row.error.is_some() || row.embedding_dim <= 0 || row.embedding_f16.is_empty() {
        return None;
    }
    let embedding = decode_f16_le(&row.embedding_f16);
    if embedding.len() != row.embedding_dim as usize {
        return None;
    }
    Some(SonicTrackEntry {
        song_id: row.song_id.clone(),
        bpm: row.bpm.map(|v| v as f32),
        camelot_key: row.camelot_key.clone(),
        energy: row.energy.map(|v| v as f32),
        embedding,
    })
}

async fn resolve_audio_input(
    db: &SqlitePool,
    song: &NativeSong,
    navidrome: &NavidromeClient,
) -> (String, HashMap<String, String>) {
    if let Ok((local_path, _)) =
        navidrome_paths::local_file_in(db, song, CONFIG.navidrome_music_path()).await
    {
        if let Some(path_str) = local_path.to_str() {
            return (path_str.to_string(), HashMap::new());
        }
    }

    let mut headers = HashMap::new();
    if let Some((header_name, username)) = navidrome.proxy_auth_header() {
        headers.insert(header_name.to_string(), username.to_string());
    }
    match navidrome.stream_url(&song.id, None, None) {
        Ok(url) => (url.to_string(), headers),
        Err(_) => (song.path.clone(), headers),
    }
}

async fn collect_navidrome_catalog(db: &SqlitePool) -> Vec<PendingSong> {
    let mut clients: Vec<Arc<NavidromeClient>> = Vec::new();
    let mut seen_client_keys: HashSet<(String, String)> = HashSet::new();

    if let Ok(Some((_, admin))) = services::navidrome_admin_client().await {
        let key = (
            admin.base_url().as_str().to_string(),
            admin.username().to_string(),
        );
        if seen_client_keys.insert(key) {
            clients.push(admin);
        }
    }

    if let Ok(users) = User::get_all_in(db).await {
        for user in users {
            if let Ok(client) = services::navidrome_client_for_user(&user.id).await {
                let key = (
                    client.base_url().as_str().to_string(),
                    client.username().to_string(),
                );
                if seen_client_keys.insert(key) {
                    clients.push(client);
                }
            }
        }
    }

    let mut deduped: Vec<PendingSong> = Vec::new();
    let mut seen_file_keys: HashSet<String> = HashSet::new();

    for client in clients {
        match client.all_songs().await {
            Ok(page) => {
                for song in page.songs {
                    if song.missing || song.path.trim().is_empty() {
                        continue;
                    }
                    let fk = file_key(song.library_id, &song.path);
                    if seen_file_keys.insert(fk.clone()) {
                        deduped.push(PendingSong {
                            file_key: fk,
                            song,
                            navidrome: Arc::clone(&client),
                        });
                    }
                }
            }
            Err(e) => {
                debug!(
                    username = %client.username(),
                    "Sonic catalog fetch skipped for Navidrome client: {e}"
                );
            }
        }
    }

    deduped
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::test_db;
    use std::path::PathBuf;

    fn stub_runtime(available: bool) -> SonicRuntimeInfo {
        SonicRuntimeInfo {
            available,
            sonic_dir: PathBuf::from("/opt/sonic"),
            worker_script: PathBuf::from("/opt/sonic/worker.py"),
            model_path: PathBuf::from("/opt/sonic/models/discogs-effnet-bsdynamic-1.onnx"),
            site_packages: PathBuf::from("/opt/sonic/lib/python3.11/site-packages"),
            python_bin: available.then(|| PathBuf::from("/usr/bin/python3")),
            ffmpeg_bin: available.then(|| PathBuf::from("/usr/bin/ffmpeg")),
            model_name: "discogs-effnet-bsdynamic-1".into(),
            missing_reason: (!available).then(|| "not installed".into()),
        }
    }

    #[test]
    fn unavailable_manager_reports_unavailable_and_refuses_controls() {
        let mgr = SonicManager::with_runtime(stub_runtime(false), 1);
        assert!(!mgr.is_available());
        let st = mgr.status();
        assert!(!st.available);
        assert_eq!(st.state, SonicIndexerState::Unavailable);
        assert!(mgr.control(SonicControlAction::Pause).is_err());
    }

    #[test]
    fn control_actions_update_state_and_validate_worker_bounds() {
        let mgr = SonicManager::with_runtime(stub_runtime(true), 1);
        assert_eq!(mgr.status().state, SonicIndexerState::Idle);

        let paused = mgr.control(SonicControlAction::Pause).unwrap();
        assert!(paused.paused);
        assert_eq!(paused.state, SonicIndexerState::Paused);

        let resumed = mgr.control(SonicControlAction::Resume).unwrap();
        assert!(!resumed.paused);
        assert_eq!(resumed.state, SonicIndexerState::Idle);

        let scaled = mgr
            .control(SonicControlAction::SetWorkers { workers: 3 })
            .unwrap();
        assert_eq!(scaled.workers, 3);

        assert!(mgr
            .control(SonicControlAction::SetWorkers { workers: 0 })
            .is_err());
        assert!(mgr
            .control(SonicControlAction::SetWorkers { workers: 5 })
            .is_err());
    }

    #[tokio::test]
    async fn hydrate_from_db_populates_sonic_index_and_export_neighbors_honors_since_version() {
        let db = test_db::migrated().await;
        let row_a = TrackAudioFeatureRow {
            file_key: "fk-a".into(),
            song_id: "s-a".into(),
            file_size: 100,
            file_mtime: 1_700_000_000,
            analyzer_version: ANALYZER_VERSION,
            bpm: Some(120.0),
            camelot_key: Some("8A".into()),
            energy: Some(0.8),
            embedding_dim: 3,
            embedding_f16: encode_f16_le(&[1.0, 0.0, 0.0]),
            error: None,
            analyzed_at: String::new(),
        };
        let row_b = TrackAudioFeatureRow {
            file_key: "fk-b".into(),
            song_id: "s-b".into(),
            file_size: 200,
            file_mtime: 1_700_000_001,
            analyzer_version: ANALYZER_VERSION,
            bpm: Some(122.0),
            camelot_key: Some("9A".into()),
            energy: Some(0.75),
            embedding_dim: 3,
            embedding_f16: encode_f16_le(&[0.8, 0.6, 0.0]),
            error: None,
            analyzed_at: String::new(),
        };
        TrackAudioFeatureRow::upsert(&db, &row_a).await.unwrap();
        TrackAudioFeatureRow::upsert(&db, &row_b).await.unwrap();

        let mgr = SonicManager::with_runtime(stub_runtime(false), 1);
        mgr.hydrate_from_db(&db).await;

        assert_eq!(mgr.status().analyzed_tracks, 2);
        let allowed_all: HashSet<String> = ["s-a".into(), "s-b".into()].into_iter().collect();
        let exported = mgr
            .export_neighbors_for_user("alice", &allowed_all, None)
            .await;
        assert!(exported.available);
        assert_eq!(exported.entries.len(), 2);
        assert_eq!(exported.entries[0].song_id, "s-a");
        assert_eq!(exported.entries[0].neighbors.len(), 1);
        assert_eq!(exported.entries[0].neighbors[0].neighbor_song_id, "s-b");

        // Matching version returns empty entries delta while staying available.
        let unchanged = mgr
            .export_neighbors_for_user("alice", &allowed_all, Some(exported.version))
            .await;
        assert!(unchanged.available);
        assert_eq!(unchanged.version, exported.version);
        assert!(unchanged.entries.is_empty());
    }

    #[tokio::test]
    async fn export_neighbors_isolates_users_and_prevents_neighbor_slot_displacement() {
        let mgr = SonicManager::with_runtime(stub_runtime(true), 1);
        {
            let mut idx = mgr.index.write().unwrap();
            // User A owns a1 and a2 (moderately similar).
            idx.upsert(SonicTrackEntry {
                song_id: "a1".into(),
                bpm: Some(120.0),
                camelot_key: Some("8A".into()),
                energy: Some(0.8),
                embedding: vec![1.0, 0.0, 0.0],
            });
            idx.upsert(SonicTrackEntry {
                song_id: "a2".into(),
                bpm: Some(122.0),
                camelot_key: Some("8A".into()),
                energy: Some(0.75),
                embedding: vec![0.6, 0.8, 0.0],
            });
            // User B owns 20 tracks nearly identical to a1. If neighbors were computed globally
            // before filtering, User B's tracks would fill all top-15 slots for a1 and leave a1
            // with zero neighbors after filtering!
            for i in 0..20 {
                let eps = (i as f32) * 0.001;
                idx.upsert(SonicTrackEntry {
                    song_id: format!("b-{i:02}"),
                    bpm: Some(120.0),
                    camelot_key: Some("8A".into()),
                    energy: Some(0.8),
                    embedding: vec![1.0, eps, 0.0],
                });
            }
        }
        mgr.bump_export_epoch();

        let allowed_a: HashSet<String> = ["a1".into(), "a2".into()].into_iter().collect();
        let allowed_b: HashSet<String> = (0..20).map(|i| format!("b-{i:02}")).collect();

        let resp_a = mgr.export_neighbors_for_user("alice", &allowed_a, None).await;
        assert!(resp_a.available);
        assert_eq!(resp_a.entries.len(), 2);
        let a1 = resp_a
            .entries
            .iter()
            .find(|e| e.song_id == "a1")
            .expect("a1 entry");
        assert_eq!(a1.neighbors.len(), 1);
        assert_eq!(a1.neighbors[0].neighbor_song_id, "a2");
        for entry in &resp_a.entries {
            assert!(allowed_a.contains(&entry.song_id));
            for edge in &entry.neighbors {
                assert!(
                    allowed_a.contains(&edge.neighbor_song_id),
                    "User B song {} leaked into User A neighbors",
                    edge.neighbor_song_id
                );
            }
        }

        let resp_b = mgr.export_neighbors_for_user("bob", &allowed_b, None).await;
        assert!(resp_b.available);
        assert_eq!(resp_b.entries.len(), 20);
        for entry in &resp_b.entries {
            assert!(allowed_b.contains(&entry.song_id));
            assert_eq!(entry.neighbors.len(), DEFAULT_TOP_NEIGHBORS_K);
            for edge in &entry.neighbors {
                assert!(
                    allowed_b.contains(&edge.neighbor_song_id),
                    "User A song {} leaked into User B neighbors",
                    edge.neighbor_song_id
                );
            }
        }

        // Single newly analyzed track does NOT bump export_epoch, so cached version stays stable.
        mgr.note_track_analyzed();
        let cached_a = mgr
            .export_neighbors_for_user("alice", &allowed_a, Some(resp_a.version))
            .await;
        assert!(cached_a.available);
        assert_eq!(cached_a.version, resp_a.version);
        assert!(cached_a.entries.is_empty());

        // Flushing the batch bumps export_epoch, producing a fresh version.
        mgr.flush_export_epoch();
        let refreshed_a = mgr
            .export_neighbors_for_user("alice", &allowed_a, Some(resp_a.version))
            .await;
        assert!(refreshed_a.available);
        assert_ne!(refreshed_a.version, resp_a.version);
        assert_eq!(refreshed_a.entries.len(), 2);
    }

    #[test]
    fn set_workers_signals_active_batch_scale_up_cleanly() {
        let mgr = SonicManager::with_runtime(stub_runtime(true), 1);
        let initial_epoch = mgr.worker_scale_epoch.load(Ordering::SeqCst);
        assert!(!mgr.should_break_for_scale_up(initial_epoch, 1));

        // Raising workers bumps scale epoch and instructs active batch (1 slot) to break cleanly.
        let status = mgr
            .control(SonicControlAction::SetWorkers { workers: 3 })
            .unwrap();
        assert_eq!(status.workers, 3);
        assert!(mgr.should_break_for_scale_up(initial_epoch, 1));

        // Once the new batch starts at the latest epoch, it does NOT break even if fewer workers
        // spawned due to spawn errors.
        let new_epoch = mgr.worker_scale_epoch.load(Ordering::SeqCst);
        assert!(!mgr.should_break_for_scale_up(new_epoch, 1));
        assert!(!mgr.should_break_for_scale_up(new_epoch, 3));

        // Scaling down does not trigger scale-up break (excess slots exit via `slot >= desired`).
        let scaled_down = mgr
            .control(SonicControlAction::SetWorkers { workers: 2 })
            .unwrap();
        assert_eq!(scaled_down.workers, 2);
        assert!(!mgr.should_break_for_scale_up(new_epoch, 3));
    }

    #[tokio::test]
    async fn status_clamps_analyzed_tracks_and_full_scan_prunes_stale_rows() {
        let db = test_db::migrated().await;
        let mgr = SonicManager::with_runtime(stub_runtime(true), 1);

        // Status clamps analyzed_tracks to total_tracks when total_tracks > 0.
        mgr.total_tracks.store(5, Ordering::SeqCst);
        mgr.analyzed_tracks.store(8, Ordering::SeqCst);
        assert_eq!(mgr.status().analyzed_tracks, 5);

        // Seed two persisted feature rows, then scan with only one live track in catalog.
        let live_key = file_key(1, "Artist/Album/live.flac");
        let stale_key = file_key(1, "Artist/Album/deleted.flac");
        let live_row = TrackAudioFeatureRow {
            file_key: live_key.clone(),
            song_id: "s-live".into(),
            file_size: 1000,
            file_mtime: 1_700_000_000,
            analyzer_version: ANALYZER_VERSION,
            bpm: Some(120.0),
            camelot_key: Some("8A".into()),
            energy: Some(0.7),
            embedding_dim: 3,
            embedding_f16: encode_f16_le(&[1.0, 0.0, 0.0]),
            error: None,
            analyzed_at: String::new(),
        };
        let stale_row = TrackAudioFeatureRow {
            file_key: stale_key.clone(),
            song_id: "s-stale".into(),
            file_size: 1000,
            file_mtime: 1_700_000_000,
            analyzer_version: ANALYZER_VERSION,
            bpm: Some(125.0),
            camelot_key: Some("9A".into()),
            energy: Some(0.8),
            embedding_dim: 3,
            embedding_f16: encode_f16_le(&[0.0, 1.0, 0.0]),
            error: None,
            analyzed_at: String::new(),
        };
        TrackAudioFeatureRow::upsert(&db, &live_row).await.unwrap();
        TrackAudioFeatureRow::upsert(&db, &stale_row).await.unwrap();
        mgr.hydrate_from_db(&db).await;
        assert!(mgr.index.read().unwrap().get_vector("s-stale").is_some());

        let stub = crate::test_navidrome::NavidromeStub::start();
        let live_song: NativeSong = serde_json::from_value(serde_json::json!({
            "id": "s-live",
            "path": "Artist/Album/live.flac",
            "title": "Live",
            "size": 1000,
            "libraryId": 1,
            "libraryPath": "/music",
            "missing": false,
            "updatedAt": "2023-11-14T22:13:20Z",
            "artist": "Artist",
            "album": "Album",
            "albumArtist": "Artist"
        }))
        .unwrap();
        let pending = mgr
            .compute_pending(
                &db,
                vec![PendingSong {
                    file_key: live_key,
                    song: live_song,
                    navidrome: stub.client(),
                }],
            )
            .await
            .unwrap();
        assert!(pending.is_empty());
        assert_eq!(mgr.status().total_tracks, 1);
        assert_eq!(mgr.status().analyzed_tracks, 1);
        assert!(mgr.index.read().unwrap().get_vector("s-live").is_some());
        assert!(mgr.index.read().unwrap().get_vector("s-stale").is_none());
        let remaining = TrackAudioFeatureRow::list_all_keys_and_song_ids(&db)
            .await
            .unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].1, "s-live");
    }
}
