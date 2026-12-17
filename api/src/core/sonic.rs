//! Background sonic audio feature indexer and in-memory embedding matrix (`SonicIndex`).
//!
//! Runs gently in the background only when the optional Python/ONNX runtime is present
//! (`:full` image or local dev setup). On `:light` and `:medium` builds, `start()` hydrates any
//! persisted rows into `SonicIndex` and exits immediately with zero background tasks and zero idle
//! worker RAM. An explicit `SONIC=false` also skips the runtime probe, cache hydration and exports.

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
    decode_f16_le, encode_f16_le, file_key, l2_normalize, probe_sonic_runtime,
    SonicAnalysisResult, SonicIndex, SonicRuntimeInfo, SonicSemanticMeta, SonicTrackEntry,
    SonicWorkerError, SonicWorkerProcess, UpsertOutcome, DEFAULT_TOP_NEIGHBORS_K,
};
use sqlx::SqlitePool;
use tokio::sync::Notify;
use tracing::{debug, info, warn};

use crate::config::CONFIG;
use crate::core::delete_guard::paths as navidrome_paths;
use crate::core::library_import::COORDINATOR;
use crate::db::DB;
use crate::import_queue::IMPORT_QUEUE;
use crate::models::app_config::{keys, AppConfig};
use crate::models::track_audio_features::TrackAudioFeatureRow;
use crate::models::user::User;
use crate::services;
use crate::transfer_registry::TransferRegistry;

/// Schema/model version written to `track_audio_features.analyzer_version`.
/// Bump this whenever the embedding model or feature extraction pipeline changes.
pub const ANALYZER_VERSION: i64 = 3;

/// Lowest `analyzer_version` whose embedding vector space is compatible with `ANALYZER_VERSION`,
/// enabling zero-downtime rolling backfills (v1 and v2 embeddings stay live while v3 backfills).
pub const MIN_COMPATIBLE_EMBEDDING_VERSION: i64 = 1;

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
const EVICTED_TOMBSTONE_TTL: Duration = Duration::from_secs(15 * 60);

/// Process-wide Sonic indexer manager and live embedding matrix.
pub static SONIC: LazyLock<SonicManager> = LazyLock::new(SonicManager::new);

/// Read the saved pause before accepting controls or starting any scans.
pub async fn start() {
    SONIC.start_background().await;
}

struct PendingSong {
    file_key: String,
    song: NativeSong,
    navidrome: Arc<NavidromeClient>,
    tier: u8,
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
    /// None means explicitly disabled. An installed edition without a worker
    /// can still use its saved analysis while an opted-out server cannot.
    runtime: Option<SonicRuntimeInfo>,
    control_lock: tokio::sync::Mutex<()>,
    index: RwLock<SonicIndex>,
    export_epoch: AtomicU64,
    analyzed_since_epoch: AtomicU64,
    semantic_epoch: AtomicU64,
    semantic_upgraded_since_epoch: AtomicU64,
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
    eviction_gen: AtomicU64,
    evicted_at_gen: RwLock<HashMap<String, (u64, Instant)>>,
    started: AtomicBool,
    loop_done: tokio::sync::watch::Sender<bool>,
}

impl SonicManager {
    fn new() -> Self {
        let workers = std::env::var("SOULBEET_SONIC_WORKERS")
            .ok()
            .and_then(|raw| raw.trim().parse::<u8>().ok())
            .map(|n| n.clamp(MIN_WORKERS, MAX_WORKERS))
            .unwrap_or(MIN_WORKERS);
        Self::configured(CONFIG.sonic_enabled(), workers, probe_sonic_runtime)
    }

    #[cfg(test)]
    pub(crate) fn with_runtime(runtime: SonicRuntimeInfo, workers: u8) -> Self {
        Self::configured(true, workers, || runtime)
    }

    fn configured(enabled: bool, workers: u8, probe: impl FnOnce() -> SonicRuntimeInfo) -> Self {
        Self {
            runtime: enabled.then(probe),
            control_lock: tokio::sync::Mutex::new(()),
            index: RwLock::new(SonicIndex::default()),
            export_epoch: AtomicU64::new(0),
            analyzed_since_epoch: AtomicU64::new(0),
            semantic_epoch: AtomicU64::new(0),
            semantic_upgraded_since_epoch: AtomicU64::new(0),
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
            eviction_gen: AtomicU64::new(0),
            evicted_at_gen: RwLock::new(HashMap::new()),
            started: AtomicBool::new(false),
            loop_done: tokio::sync::watch::channel(false).0,
        }
    }

    /// Waits up to `timeout` for the background Sonic indexer loop and its Python worker
    /// subprocesses to exit after `crate::globals::trigger_shutdown()` has been called.
    pub async fn wait_for_shutdown(&self, timeout: Duration) {
        if !self.started.load(Ordering::SeqCst) {
            return;
        }
        let mut rx = self.loop_done.subscribe();
        let _ = tokio::time::timeout(timeout, rx.wait_for(|&done| done)).await;
    }

    /// Whether analysis is enabled on this installation and its tools are available.
    pub fn is_available(&self) -> bool {
        self.runtime
            .as_ref()
            .is_some_and(|runtime| runtime.available)
    }

    /// Whether the in-memory embedding matrix currently holds at least one analyzed track.
    pub fn has_embeddings(&self) -> bool {
        if self.runtime.is_none() {
            return false;
        }
        let index = self.index.read().unwrap_or_else(|e| e.into_inner());
        !index.is_empty()
    }

    /// Reference to the live in-memory embedding matrix.
    pub fn index(&self) -> &RwLock<SonicIndex> {
        &self.index
    }

    /// Monotonic export epoch incremented when embeddings or core features are hydrated, evicted,
    /// reset, or analyzed in batches. Left untouched by v2 `SemanticOnly` upgrades so client
    /// `/api/client/sonic-neighbors` graphs never churn.
    pub(crate) fn export_epoch(&self) -> u64 {
        self.export_epoch.load(Ordering::SeqCst)
    }

    /// Combined epoch for Moment mix-plan caches. Changes whenever either `export_epoch`
    /// (vectors/core metadata/evictions) or `semantic_epoch` (v2 semantic-only upgrades) advances.
    pub(crate) fn mix_plan_epoch(&self) -> u64 {
        let export = self.export_epoch();
        let semantic = self.semantic_epoch.load(Ordering::SeqCst);
        let mixed = export.wrapping_mul(0x9e37_79b9_7f4a_7c15)
            ^ semantic
                .wrapping_mul(0xbf58_476d_1ce4_e5b9)
                .rotate_left(27);
        splitmix64(mixed)
    }

    /// Current status snapshot for the admin/client Sonic status endpoint.
    pub fn status(&self) -> SonicIndexStatus {
        let Some(runtime) = &self.runtime else {
            return SonicIndexStatus {
                state: SonicIndexerState::Disabled,
                ..Default::default()
            };
        };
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
            model_name: runtime.model_name.clone(),
            last_error,
        }
    }

    /// Persist the admin choice before waking the scanner. Serializing the
    /// database write and state change keeps concurrent controls in order.
    pub(crate) async fn control_in(
        &self,
        db: &SqlitePool,
        action: SonicControlAction,
    ) -> Result<SonicIndexStatus, Failure> {
        if !self.is_available() {
            return Err(Failure::new(
                FailureCode::InvalidInput,
                Stage::Input,
                RetryAdvice::NotRetryable,
                if self.runtime.is_none() {
                    "Audio analysis was turned off when the server started"
                } else {
                    "Audio analysis is unavailable on this server"
                },
            ));
        }

        let _lock = self.control_lock.lock().await;
        match action {
            SonicControlAction::Pause | SonicControlAction::Resume | SonicControlAction::Rescan => {
                let paused = action == SonicControlAction::Pause;
                AppConfig::set_in(
                    db,
                    keys::SONIC_PAUSED,
                    if paused { "true" } else { "false" },
                )
                .await
                .map_err(|e| crate::core::database_failure(Stage::Input, e))?;
                if action == SonicControlAction::Rescan {
                    self.rescan_requested.store(true, Ordering::SeqCst);
                }
                self.paused.store(paused, Ordering::SeqCst);
            }
            SonicControlAction::SetWorkers { workers } => {
                if !(MIN_WORKERS..=MAX_WORKERS).contains(&workers) {
                    return Err(Failure::new(
                        FailureCode::InvalidInput,
                        Stage::Input,
                        RetryAdvice::NotRetryable,
                        format!("Choose between {MIN_WORKERS} and {MAX_WORKERS} tracks at a time"),
                    ));
                }
                let prev = self.workers.swap(workers, Ordering::SeqCst);
                if workers != prev {
                    self.worker_scale_epoch.fetch_add(1, Ordering::SeqCst);
                }
            }
        }
        self.notify.notify_one();
        Ok(self.status())
    }

    async fn restore_pause_in(&self, db: &SqlitePool) {
        if !self.is_available() {
            return;
        }
        let _lock = self.control_lock.lock().await;
        let paused = match AppConfig::get_in(db, keys::SONIC_PAUSED).await {
            Ok(saved) => saved.as_deref() == Some("true"),
            Err(e) => {
                warn!("Could not restore the audio analysis setting: {e}");
                self.set_last_error(Some("Could not read the saved pause setting.".into()));
                true
            }
        };
        self.paused.store(paused, Ordering::SeqCst);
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

    fn bump_semantic_epoch(&self) {
        self.semantic_epoch.fetch_add(1, Ordering::SeqCst);
    }

    fn note_track_analyzed(&self) {
        let count = self.analyzed_since_epoch.fetch_add(1, Ordering::SeqCst) + 1;
        if count >= EXPORT_EPOCH_TRACK_STRIDE {
            self.analyzed_since_epoch.store(0, Ordering::SeqCst);
            self.bump_export_epoch();
        }
    }

    fn note_semantic_upgraded(&self) {
        let count = self
            .semantic_upgraded_since_epoch
            .fetch_add(1, Ordering::SeqCst)
            + 1;
        if count >= EXPORT_EPOCH_TRACK_STRIDE {
            self.semantic_upgraded_since_epoch
                .store(0, Ordering::SeqCst);
            self.bump_semantic_epoch();
        }
    }

    fn flush_export_epoch(&self) {
        if self.analyzed_since_epoch.swap(0, Ordering::SeqCst) > 0 {
            self.bump_export_epoch();
        }
    }

    fn flush_semantic_epoch(&self) {
        if self.semantic_upgraded_since_epoch.swap(0, Ordering::SeqCst) > 0 {
            self.bump_semantic_epoch();
        }
    }

    /// Exports the precomputed top-K nearest neighbors graph scoped strictly to `allowed_song_ids`
    /// for `user_id`, computing the O(N^2) matrix off-thread inside `spawn_blocking` and caching
    /// the result by `(catalog_hash, export_epoch)`.
    ///
    /// Reconciles exported entry BPMs with `id3_bpm_by_song` via [`shared::bpm::resolve_effective_bpm`]
    /// and folds allowed ID3 BPM values into `catalog_hash` so ID3 tag edits invalidate the cache.
    ///
    /// When `since_version` matches the cached non-zero version, returns an empty `entries`
    /// slice immediately so clients skip redundant graph downloads.
    pub async fn export_neighbors_for_user(
        &self,
        user_id: &str,
        allowed_song_ids: &HashSet<String>,
        id3_bpm_by_song: &HashMap<String, f32>,
        since_version: Option<u64>,
    ) -> SonicNeighborsResponse {
        if self.runtime.is_none() {
            return SonicNeighborsResponse::default();
        }
        let catalog_hash = hash_catalog_and_bpms(allowed_song_ids, id3_bpm_by_song);
        let epoch = self.export_epoch();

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

        let id3_bpms_owned: HashMap<String, f32> = allowed_song_ids
            .iter()
            .filter_map(|id| {
                id3_bpm_by_song
                    .get(id)
                    .copied()
                    .and_then(shared::bpm::sanitize_bpm)
                    .map(|b| (id.clone(), b))
            })
            .collect();

        let entries = tokio::task::spawn_blocking(move || {
            let mut entries = snapshot.compute_top_neighbors(DEFAULT_TOP_NEIGHBORS_K);
            for entry in &mut entries {
                entry.bpm = shared::bpm::resolve_effective_bpm(
                    entry.bpm,
                    id3_bpms_owned.get(&entry.song_id).copied(),
                );
            }
            entries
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
        if self.runtime.is_none() || song_ids.is_empty() {
            return;
        }
        {
            let mut queue = self
                .priority_song_ids
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            for id in &song_ids {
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
        {
            let mut evicted = self
                .evicted_at_gen
                .write()
                .unwrap_or_else(|e| e.into_inner());
            for id in &song_ids {
                let trimmed = id.trim();
                if !trimmed.is_empty() {
                    evicted.remove(trimmed);
                }
            }
        }
        self.notify.notify_one();
    }

    /// Monotonic eviction generation counter, sampled before dispatching analysis batches so
    /// in-flight ONNX worker results cannot resurrect a track deleted mid-analysis.
    pub(crate) fn current_eviction_gen(&self) -> u64 {
        self.eviction_gen.load(Ordering::SeqCst)
    }

    /// Whether `song_id` was evicted strictly after `started_gen` (meaning an eviction occurred
    /// at or after the batch was dispatched).
    pub(crate) fn was_evicted_since(&self, song_id: &str, started_gen: u64) -> bool {
        let map = self
            .evicted_at_gen
            .read()
            .unwrap_or_else(|e| e.into_inner());
        map.get(song_id)
            .is_some_and(|&(evicted_gen, _)| evicted_gen > started_gen)
    }

    fn prune_evicted_tombstones(&self) {
        let now = Instant::now();
        let mut map = self
            .evicted_at_gen
            .write()
            .unwrap_or_else(|e| e.into_inner());
        map.retain(|_, (_, ts)| now.saturating_duration_since(*ts) < EVICTED_TOMBSTONE_TTL);
    }

    /// Immediately evicts `song_ids` from SQLite (`track_audio_features`), the in-memory
    /// `SonicIndex`, and all cached neighbor exports, bumping `export_epoch` when anything
    /// was removed. Runs unconditionally across all tiers (`:light`, `:medium`, `:full`).
    pub(crate) async fn remove_song_ids_in(&self, db: &SqlitePool, song_ids: &[String]) {
        let ids: Vec<String> = {
            let mut seen = HashSet::new();
            song_ids
                .iter()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty() && seen.insert(*s))
                .map(str::to_string)
                .collect()
        };
        if ids.is_empty() {
            return;
        }

        // Record eviction generation BEFORE mutating SQLite or SonicIndex so any in-flight ONNX
        // worker result that started before this eviction cannot resurrect the deleted song.
        let gen = self.eviction_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let now = Instant::now();
        {
            let mut evicted = self
                .evicted_at_gen
                .write()
                .unwrap_or_else(|e| e.into_inner());
            evicted.retain(|_, (_, ts)| now.saturating_duration_since(*ts) < EVICTED_TOMBSTONE_TTL);
            for id in &ids {
                evicted.insert(id.clone(), (gen, now));
            }
        }

        let id_set: HashSet<&str> = ids.iter().map(String::as_str).collect();
        {
            let mut queue = self
                .priority_song_ids
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            queue.retain(|queued| !id_set.contains(queued.as_str()));
        }

        let db_removed = match TrackAudioFeatureRow::delete_by_song_ids(db, &ids).await {
            Ok(removed) => removed,
            Err(e) => {
                warn!("Failed to delete track_audio_features rows for removed songs: {e}");
                0
            }
        };

        let mut mem_removed = 0usize;
        {
            let mut index = self.index.write().unwrap_or_else(|e| e.into_inner());
            for id in &ids {
                if index.remove(id) {
                    mem_removed += 1;
                }
            }
        }

        if db_removed > 0 || mem_removed > 0 {
            if let Ok((analyzed, failed)) = TrackAudioFeatureRow::counts_for_version_range(
                db,
                MIN_COMPATIBLE_EMBEDDING_VERSION,
                ANALYZER_VERSION,
                ANALYZER_VERSION,
            )
            .await
            {
                self.analyzed_tracks.store(analyzed, Ordering::SeqCst);
                self.failed_tracks.store(failed, Ordering::SeqCst);
            }
            {
                let mut cache = self
                    .neighbors_cache
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                cache.clear();
            }
            self.bump_export_epoch();
            debug!(
                db_removed,
                mem_removed,
                "Evicted removed songs from sonic index and feature cache"
            );
        }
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

    /// Hydrates `SonicIndex` and counters from SQLite for all compatible versions
    /// (`MIN_COMPATIBLE_EMBEDDING_VERSION..=ANALYZER_VERSION`) so rolling v1/v2->v3 backfills
    /// preserve zero-downtime live embeddings on boot.
    pub(crate) async fn hydrate_from_db(&self, db: &SqlitePool) {
        if self.runtime.is_none() {
            return;
        }
        match TrackAudioFeatureRow::list_valid_for_version_range(
            db,
            MIN_COMPATIBLE_EMBEDDING_VERSION,
            ANALYZER_VERSION,
        )
        .await
        {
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
                match TrackAudioFeatureRow::counts_for_version_range(
                    db,
                    MIN_COMPATIBLE_EMBEDDING_VERSION,
                    ANALYZER_VERSION,
                    ANALYZER_VERSION,
                )
                .await
                {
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
                        "Loaded {loaded} sonic track embeddings into memory (versions {MIN_COMPATIBLE_EMBEDDING_VERSION}..={ANALYZER_VERSION})"
                    );
                }
            }
            Err(e) => {
                warn!("Failed to load cached sonic features from database: {e}");
                self.set_last_error(Some(format!("Database load failed: {e}")));
            }
        }
    }

    async fn start_background(&'static self) {
        let Some(runtime) = &self.runtime else {
            info!("SONIC=false: skipping audio analysis and saved results");
            return;
        };
        if self.started.swap(true, Ordering::SeqCst) {
            return;
        }
        self.restore_pause_in(&DB).await;
        struct LoopDoneGuard(&'static SonicManager);
        impl Drop for LoopDoneGuard {
            fn drop(&mut self) {
                self.0.loop_done.send_replace(true);
            }
        }
        tokio::spawn(async move {
            let _done_guard = LoopDoneGuard(self);
            self.hydrate_from_db(&DB).await;

            if !self.is_available() {
                debug!(
                    reason = runtime.missing_reason.as_deref().unwrap_or("unavailable"),
                    "Sonic audio analysis runtime not present; skipping background indexer"
                );
                return;
            }

            info!(
                model = %runtime.model_name,
                workers = self.workers.load(Ordering::SeqCst),
                "Starting gentle background sonic audio indexer"
            );
            self.run_loop(runtime).await;
        });
    }

    async fn run_loop(&'static self, runtime: &'static SonicRuntimeInfo) {
        let mut workers: Vec<SonicWorkerProcess> = Vec::new();
        let mut yielding_since: Option<Instant> = None;
        let mut shutdown = crate::globals::shutdown_signal();

        loop {
            if *shutdown.borrow() {
                break;
            }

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
                {
                    let mut evicted = self
                        .evicted_at_gen
                        .write()
                        .unwrap_or_else(|e| e.into_inner());
                    evicted.clear();
                }
                self.analyzed_since_epoch.store(0, Ordering::SeqCst);
                self.semantic_upgraded_since_epoch
                    .store(0, Ordering::SeqCst);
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
                tokio::select! {
                    _ = crate::globals::wait_for_shutdown(&mut shutdown) => break,
                    _ = self.notify.notified() => {}
                }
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
                    _ = crate::globals::wait_for_shutdown(&mut shutdown) => break,
                    _ = self.notify.notified() => {}
                    _ = tokio::time::sleep(YIELD_RECHECK_INTERVAL) => {}
                }
                continue;
            }
            self.set_yield_reason(None);
            yielding_since = None;

            let batch_started_gen = self.current_eviction_gen();
            let catalog = tokio::select! {
                _ = crate::globals::wait_for_shutdown(&mut shutdown) => break,
                c = collect_navidrome_catalog(&DB) => c,
            };
            if catalog.is_empty() {
                shutdown_workers(&mut workers).await;
                self.indexing.store(false, Ordering::SeqCst);
                self.total_tracks.store(0, Ordering::SeqCst);
                self.pending_tracks.store(0, Ordering::SeqCst);
                tokio::select! {
                    _ = crate::globals::wait_for_shutdown(&mut shutdown) => break,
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
                        _ = crate::globals::wait_for_shutdown(&mut shutdown) => break,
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
                    _ = crate::globals::wait_for_shutdown(&mut shutdown) => break,
                    _ = self.notify.notified() => {}
                    _ = tokio::time::sleep(IDLE_SWEEP_INTERVAL) => {}
                }
                continue;
            }

            self.indexing.store(true, Ordering::SeqCst);
            let queue = Arc::new(tokio::sync::Mutex::new(VecDeque::from(pending)));
            let processed_since_priority = Arc::new(AtomicU64::new(0));

            loop {
                if *shutdown.borrow()
                    || self.paused.load(Ordering::SeqCst)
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
                    match SonicWorkerProcess::spawn(runtime) {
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
                        _ = crate::globals::wait_for_shutdown(&mut shutdown) => {}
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
                            runtime,
                            slot,
                            batch_scale_epoch,
                            batch_started_gen,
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
                self.flush_semantic_epoch();
                if workers.is_empty() || *shutdown.borrow() {
                    break;
                }
            }
        }

        shutdown_workers(&mut workers).await;
        self.indexing.store(false, Ordering::SeqCst);
        info!("Sonic audio indexer shut down cleanly");
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_worker_slot(
        &'static self,
        runtime: &'static SonicRuntimeInfo,
        slot: usize,
        batch_scale_epoch: u64,
        batch_started_gen: u64,
        live_slots: Arc<AtomicUsize>,
        mut worker: SonicWorkerProcess,
        queue: Arc<tokio::sync::Mutex<VecDeque<PendingSong>>>,
        processed_counter: Arc<AtomicU64>,
    ) -> Option<SonicWorkerProcess> {
        let mut shutdown = crate::globals::shutdown_signal();
        loop {
            if *shutdown.borrow()
                || self.paused.load(Ordering::SeqCst)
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

            if self.was_evicted_since(&item.song.id, batch_started_gen) {
                debug!(
                    song_id = %item.song.id,
                    "Skipping sonic analysis for song evicted after sweep started"
                );
                decrement_saturating(&self.pending_tracks);
                continue;
            }

            let (input, headers) = resolve_audio_input(&DB, &item.song, &item.navidrome).await;
            let file_size = item.song.size as i64;
            let file_mtime = item.song.updated_at.timestamp();

            let analyze_outcome = tokio::select! {
                biased;
                _ = crate::globals::wait_for_shutdown(&mut shutdown) => {
                    live_slots.fetch_sub(1, Ordering::SeqCst);
                    worker.shutdown().await;
                    return None;
                }
                res = worker.analyze(&input, &headers) => res,
            };

            match analyze_outcome {
                Ok(result) => {
                    self.commit_analysis_result(
                        &DB,
                        &item.file_key,
                        &item.song.id,
                        file_size,
                        file_mtime,
                        result,
                        batch_started_gen,
                    )
                    .await;
                }
                Err(SonicWorkerError::AnalysisFailed(msg)) | Err(SonicWorkerError::Protocol(msg)) => {
                    if self.was_evicted_since(&item.song.id, batch_started_gen) {
                        decrement_saturating(&self.pending_tracks);
                    } else {
                        self.record_track_failure(
                            &DB,
                            &item.file_key,
                            &item.song.id,
                            file_size,
                            file_mtime,
                            &msg,
                        )
                        .await;
                    }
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
                    if self.was_evicted_since(&item.song.id, batch_started_gen) {
                        decrement_saturating(&self.pending_tracks);
                    } else {
                        self.record_track_failure(
                            &DB,
                            &item.file_key,
                            &item.song.id,
                            file_size,
                            file_mtime,
                            &msg,
                        )
                        .await;
                    }
                    worker.shutdown().await;
                    if self.paused.load(Ordering::SeqCst) || *shutdown.borrow() {
                        live_slots.fetch_sub(1, Ordering::SeqCst);
                        return None;
                    }
                    match SonicWorkerProcess::spawn(runtime) {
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

    /// Commits a worker analysis result into SQLite and the live `SonicIndex`, skipping any track
    /// that was evicted at or after `batch_started_gen`. Returns `true` when committed.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn commit_analysis_result(
        &self,
        db: &SqlitePool,
        file_key: &str,
        song_id: &str,
        file_size: i64,
        file_mtime: i64,
        mut result: SonicAnalysisResult,
        batch_started_gen: u64,
    ) -> bool {
        if self.was_evicted_since(song_id, batch_started_gen) {
            debug!(
                song_id = %song_id,
                "Discarding in-flight sonic analysis result for song evicted mid-analysis"
            );
            decrement_saturating(&self.pending_tracks);
            return false;
        }
        if !l2_normalize(&mut result.embedding) {
            let msg = "zero-norm embedding returned by worker".to_string();
            self.record_track_failure(db, file_key, song_id, file_size, file_mtime, &msg)
                .await;
            return false;
        }

        let blob = encode_f16_le(&result.embedding);
        let discogs_tags_json = (!result.discogs_tags.is_empty())
            .then(|| serde_json::to_string(&result.discogs_tags).ok())
            .flatten();
        let moodtheme_tags_json = (!result.moodtheme_tags.is_empty())
            .then(|| serde_json::to_string(&result.moodtheme_tags).ok())
            .flatten();
        let sem = result.semantic.as_deref();
        let row = TrackAudioFeatureRow {
            file_key: file_key.to_string(),
            song_id: song_id.to_string(),
            file_size,
            file_mtime,
            analyzer_version: ANALYZER_VERSION,
            bpm: result.bpm.map(f64::from),
            camelot_key: result.camelot_key.clone(),
            energy: result.energy.map(f64::from),
            embedding_dim: result.embedding.len() as i64,
            embedding_f16: blob,
            embedding_norm: result.embedding_norm.map(f64::from),
            discogs_tags_json,
            moodtheme_tags_json,
            p_instrumental: sem.and_then(SonicSemanticMeta::p_instrumental).map(f64::from),
            p_danceable: sem.and_then(SonicSemanticMeta::p_danceable).map(f64::from),
            p_acoustic: sem.and_then(SonicSemanticMeta::p_acoustic).map(f64::from),
            p_aggressive: sem.and_then(SonicSemanticMeta::p_aggressive).map(f64::from),
            p_relaxed: sem.and_then(SonicSemanticMeta::p_relaxed).map(f64::from),
            p_happy: sem.and_then(SonicSemanticMeta::p_happy).map(f64::from),
            p_sad: sem.and_then(SonicSemanticMeta::p_sad).map(f64::from),
            p_party: sem.and_then(SonicSemanticMeta::p_party).map(f64::from),
            p_engagement: sem.and_then(SonicSemanticMeta::p_engagement).map(f64::from),
            p_approachability: sem
                .and_then(SonicSemanticMeta::p_approachability)
                .map(f64::from),
            error: None,
            analyzed_at: String::new(),
        };
        match TrackAudioFeatureRow::upsert(db, &row).await {
            Ok(()) => {
                let outcome = {
                    let mut index = self.index.write().unwrap_or_else(|e| e.into_inner());
                    if self.was_evicted_since(song_id, batch_started_gen) {
                        None
                    } else {
                        Some(index.upsert(SonicTrackEntry {
                            song_id: song_id.to_string(),
                            bpm: result.bpm,
                            camelot_key: result.camelot_key,
                            energy: result.energy,
                            embedding: result.embedding,
                            semantic: result.semantic,
                        }))
                    }
                };
                let Some(outcome) = outcome else {
                    debug!(
                        song_id = %song_id,
                        "Rolling back sonic feature upsert for song evicted during DB write"
                    );
                    let _ =
                        TrackAudioFeatureRow::delete_by_song_ids(db, &[song_id.to_string()]).await;
                    decrement_saturating(&self.pending_tracks);
                    return false;
                };
                match outcome {
                    UpsertOutcome::Inserted => {
                        self.analyzed_tracks.fetch_add(1, Ordering::SeqCst);
                        self.note_track_analyzed();
                    }
                    UpsertOutcome::VectorOrCoreMetaChanged => {
                        self.note_track_analyzed();
                    }
                    UpsertOutcome::SemanticOnly => {
                        self.note_semantic_upgraded();
                    }
                    UpsertOutcome::Ignored => {}
                }
                if self.failed_tracks.load(Ordering::Relaxed) > 0 {
                    if let Ok((analyzed, failed)) = TrackAudioFeatureRow::counts_for_version_range(
                        db,
                        MIN_COMPATIBLE_EMBEDDING_VERSION,
                        ANALYZER_VERSION,
                        ANALYZER_VERSION,
                    )
                    .await
                    {
                        self.analyzed_tracks.store(analyzed, Ordering::SeqCst);
                        self.failed_tracks.store(failed, Ordering::SeqCst);
                    }
                }
                decrement_saturating(&self.pending_tracks);
                true
            }
            Err(e) => {
                warn!(
                    song_id = %song_id,
                    "Failed to store sonic features in DB: {e}"
                );
                self.set_last_error(Some(format!("DB write failed: {e}")));
                decrement_saturating(&self.pending_tracks);
                false
            }
        }
    }

    async fn record_track_failure(
        &self,
        db: &SqlitePool,
        file_key: &str,
        song_id: &str,
        file_size: i64,
        file_mtime: i64,
        msg: &str,
    ) {
        self.set_last_error(Some(msg.to_string()));
        match TrackAudioFeatureRow::mark_failed(
            db,
            file_key,
            song_id,
            file_size,
            file_mtime,
            ANALYZER_VERSION,
            MIN_COMPATIBLE_EMBEDDING_VERSION,
            msg,
        )
        .await
        {
            Ok(blob_cleared) => {
                if blob_cleared {
                    let removed = {
                        let mut index = self.index.write().unwrap_or_else(|e| e.into_inner());
                        index.remove(song_id)
                    };
                    if removed {
                        {
                            let mut cache = self
                                .neighbors_cache
                                .lock()
                                .unwrap_or_else(|e| e.into_inner());
                            cache.clear();
                        }
                        self.bump_export_epoch();
                    }
                }
                if let Ok((analyzed, failed)) = TrackAudioFeatureRow::counts_for_version_range(
                    db,
                    MIN_COMPATIBLE_EMBEDDING_VERSION,
                    ANALYZER_VERSION,
                    ANALYZER_VERSION,
                )
                .await
                {
                    self.analyzed_tracks.store(analyzed, Ordering::SeqCst);
                    self.failed_tracks.store(failed, Ordering::SeqCst);
                }
            }
            Err(e) => {
                warn!(song_id = %song_id, "Failed to record sonic failure in DB: {e}");
            }
        }
        decrement_saturating(&self.pending_tracks);
    }

    async fn ensure_row_hydrated_for_song(
        &self,
        db: &SqlitePool,
        file_key: &str,
        song_id: &str,
        row: &TrackAudioFeatureRow,
    ) -> bool {
        if row.embedding_dim <= 0 || row.embedding_f16.is_empty() {
            return false;
        }
        if row.song_id != song_id {
            let _ = TrackAudioFeatureRow::update_song_id_for_file_key(db, file_key, song_id).await;
            let mut renamed = row.clone();
            renamed.song_id = song_id.to_string();
            if let Some(entry) = row_to_entry(&renamed) {
                let mut index = self.index.write().unwrap_or_else(|e| e.into_inner());
                index.remove(&row.song_id);
                index.upsert(entry);
                return true;
            }
            return false;
        }
        let missing_in_mem = {
            let index = self.index.read().unwrap_or_else(|e| e.into_inner());
            index.get_vector(song_id).is_none()
        };
        if missing_in_mem {
            if let Some(entry) = row_to_entry(row) {
                let mut index = self.index.write().unwrap_or_else(|e| e.into_inner());
                index.upsert(entry);
                return true;
            }
        }
        false
    }

    async fn compute_pending(
        &self,
        db: &SqlitePool,
        catalog: Vec<PendingSong>,
    ) -> Result<Vec<PendingSong>, String> {
        self.prune_evicted_tombstones();
        let evicted_ids: HashSet<String> = {
            let map = self
                .evicted_at_gen
                .read()
                .unwrap_or_else(|e| e.into_inner());
            map.keys().cloned().collect()
        };
        let catalog: Vec<PendingSong> = catalog
            .into_iter()
            .filter(|item| !evicted_ids.contains(&item.song.id))
            .collect();
        let total = catalog.len() as u64;
        self.total_tracks.store(total, Ordering::SeqCst);

        let mut index_changed = false;

        let live_keys: HashSet<String> = catalog.iter().map(|p| p.file_key.clone()).collect();
        let live_song_ids: HashSet<String> = catalog.iter().map(|p| p.song.id.clone()).collect();
        let all_keys: Vec<String> = catalog.iter().map(|p| p.file_key.clone()).collect();
        let existing = TrackAudioFeatureRow::get_by_file_keys(db, &all_keys).await?;

        // Look up existing valid compatible embeddings by `song_id` for catalog tracks whose
        // `file_key` changed (e.g. a promoted Discovery track moved to the permanent library)
        // BEFORE pruning stale `file_key` rows, so identical audio bytes reuse their embedding.
        let missing_song_ids: Vec<String> = {
            let mut seen = HashSet::new();
            catalog
                .iter()
                .filter(|item| {
                    let file_size = item.song.size as i64;
                    let file_mtime = item.song.updated_at.timestamp();
                    !existing.get(&item.file_key).is_some_and(|row| {
                        row.file_size == file_size
                            && row.file_mtime == file_mtime
                            && (row.analyzer_version == ANALYZER_VERSION
                                || ((MIN_COMPATIBLE_EMBEDDING_VERSION..ANALYZER_VERSION)
                                    .contains(&row.analyzer_version)
                                    && row.embedding_dim > 0
                                    && !row.embedding_f16.is_empty()))
                    })
                })
                .filter(|item| !item.song.id.trim().is_empty() && seen.insert(item.song.id.as_str()))
                .map(|item| item.song.id.clone())
                .collect()
        };
        let existing_by_song_id = if missing_song_ids.is_empty() {
            HashMap::new()
        } else {
            TrackAudioFeatureRow::get_valid_by_song_ids(
                db,
                &missing_song_ids,
                MIN_COMPATIBLE_EMBEDDING_VERSION,
                ANALYZER_VERSION,
            )
            .await?
        };
        let mut rekeyed_old_keys: HashSet<String> = HashSet::new();

        let mut pending = Vec::new();
        for mut item in catalog {
            let file_size = item.song.size as i64;
            let file_mtime = item.song.updated_at.timestamp();
            if let Some(row) = existing.get(&item.file_key) {
                if row.file_size == file_size && row.file_mtime == file_mtime {
                    if row.analyzer_version == ANALYZER_VERSION {
                        if row.embedding_dim <= 0 || row.embedding_f16.is_empty() {
                            let mut index = self.index.write().unwrap_or_else(|e| e.into_inner());
                            if index.remove(&item.song.id) {
                                index_changed = true;
                            }
                        } else if self
                            .ensure_row_hydrated_for_song(db, &item.file_key, &item.song.id, row)
                            .await
                        {
                            index_changed = true;
                        }
                        continue;
                    }
                    if (MIN_COMPATIBLE_EMBEDDING_VERSION..ANALYZER_VERSION)
                        .contains(&row.analyzer_version)
                        && row.embedding_dim > 0
                        && !row.embedding_f16.is_empty()
                    {
                        if self
                            .ensure_row_hydrated_for_song(db, &item.file_key, &item.song.id, row)
                            .await
                        {
                            index_changed = true;
                        }
                        item.tier = 2;
                        pending.push(item);
                        continue;
                    }
                }
            }

            if let Some(reusable) = existing_by_song_id.get(&item.song.id).and_then(|rows| {
                rows.iter().find(|r| {
                    r.file_size == file_size
                        && (MIN_COMPATIBLE_EMBEDDING_VERSION..=ANALYZER_VERSION)
                            .contains(&r.analyzer_version)
                        && r.embedding_dim > 0
                        && !r.embedding_f16.is_empty()
                        && r.file_key != item.file_key
                })
            }) {
                let can_move_in_place = !live_keys.contains(reusable.file_key.as_str())
                    && !rekeyed_old_keys.contains(reusable.file_key.as_str());
                let migrated = if can_move_in_place {
                    match TrackAudioFeatureRow::rekey_file_key(
                        db,
                        &reusable.file_key,
                        &item.file_key,
                        file_mtime,
                    )
                    .await
                    {
                        Ok(true) => {
                            rekeyed_old_keys.insert(reusable.file_key.clone());
                            true
                        }
                        Ok(false) => false,
                        Err(e) => {
                            warn!(
                                song_id = %item.song.id,
                                "Failed to rekey promoted sonic features in DB: {e}"
                            );
                            false
                        }
                    }
                } else {
                    let mut cloned = reusable.clone();
                    cloned.file_key = item.file_key.clone();
                    cloned.file_mtime = file_mtime;
                    cloned.analyzed_at = String::new();
                    match TrackAudioFeatureRow::upsert(db, &cloned).await {
                        Ok(()) => true,
                        Err(e) => {
                            warn!(
                                song_id = %item.song.id,
                                "Failed to copy sonic features for moved track in DB: {e}"
                            );
                            false
                        }
                    }
                };
                if migrated {
                    let missing_in_mem = {
                        let index = self.index.read().unwrap_or_else(|e| e.into_inner());
                        index.get_vector(&item.song.id).is_none()
                    };
                    if missing_in_mem {
                        if let Some(entry) = row_to_entry(reusable) {
                            let mut index = self.index.write().unwrap_or_else(|e| e.into_inner());
                            index.upsert(entry);
                            index_changed = true;
                        }
                    }
                    debug!(
                        song_id = %item.song.id,
                        old_file_key = %reusable.file_key,
                        new_file_key = %item.file_key,
                        "Reused existing sonic embedding after track move/promotion"
                    );
                    if reusable.analyzer_version < ANALYZER_VERSION {
                        item.tier = 2;
                        pending.push(item);
                    }
                    continue;
                }
            }

            item.tier = 1;
            pending.push(item);
        }

        // Prune stale DB/index rows whose file_key no longer exists in the live catalog (after
        // promoted/moved rows have already been re-keyed to their new live file_key).
        if !live_keys.is_empty() {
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

        if index_changed {
            {
                let mut cache = self
                    .neighbors_cache
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                cache.clear();
            }
            self.bump_export_epoch();
        }

        let priority_order = self.drain_priority_ids();
        let priority_rank: HashMap<&str, usize> = priority_order
            .iter()
            .enumerate()
            .map(|(idx, id)| (id.as_str(), idx))
            .collect();
        for item in &mut pending {
            if priority_rank.contains_key(item.song.id.as_str()) {
                item.tier = 0;
            }
        }
        pending.sort_by_key(|item| {
            let rank = priority_rank
                .get(item.song.id.as_str())
                .copied()
                .unwrap_or(usize::MAX);
            (item.tier, rank)
        });

        self.pending_tracks
            .store(pending.len() as u64, Ordering::SeqCst);
        if let Ok((analyzed, failed)) = TrackAudioFeatureRow::counts_for_version_range(
            db,
            MIN_COMPATIBLE_EMBEDDING_VERSION,
            ANALYZER_VERSION,
            ANALYZER_VERSION,
        )
        .await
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

fn hash_catalog_and_bpms(
    song_ids: &HashSet<String>,
    id3_bpm_by_song: &HashMap<String, f32>,
) -> u64 {
    let ids_hash = hash_song_id_set(song_ids);
    let mut bpm_pairs: Vec<(&str, u32)> = song_ids
        .iter()
        .filter_map(|id| {
            id3_bpm_by_song
                .get(id)
                .copied()
                .and_then(shared::bpm::sanitize_bpm)
                .map(|b| (id.as_str(), b.to_bits()))
        })
        .collect();
    if bpm_pairs.is_empty() {
        return ids_hash;
    }
    bpm_pairs.sort_unstable_by(|a, b| a.0.cmp(b.0));
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for (id, bits) in &bpm_pairs {
        for &b in id.as_bytes() {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        h ^= 0xff;
        h = h.wrapping_mul(0x0100_0000_01b3);
        h ^= u64::from(*bits);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    let bpm_hash = splitmix64(h ^ (bpm_pairs.len() as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15));
    splitmix64(ids_hash ^ bpm_hash.rotate_left(23))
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
    if row.embedding_dim <= 0 || row.embedding_f16.is_empty() {
        return None;
    }
    let embedding = decode_f16_le(&row.embedding_f16);
    if embedding.len() != row.embedding_dim as usize {
        return None;
    }
    let discogs_tags: Vec<(u16, f32)> = row
        .discogs_tags_json
        .as_deref()
        .and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or_default();
    let moodtheme_tags: Vec<(u8, f32)> = row
        .moodtheme_tags_json
        .as_deref()
        .and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or_default();
    let heads = [
        row.p_instrumental.map(|v| v as f32),
        row.p_danceable.map(|v| v as f32),
        row.p_acoustic.map(|v| v as f32),
        row.p_aggressive.map(|v| v as f32),
        row.p_relaxed.map(|v| v as f32),
        row.p_happy.map(|v| v as f32),
        row.p_sad.map(|v| v as f32),
        row.p_party.map(|v| v as f32),
        row.p_engagement.map(|v| v as f32),
        row.p_approachability.map(|v| v as f32),
    ];
    let semantic =
        SonicSemanticMeta::from_raw(&discogs_tags, &moodtheme_tags, heads).map(Box::new);

    Some(SonicTrackEntry {
        song_id: row.song_id.clone(),
        bpm: row.bpm.map(|v| v as f32).and_then(shared::bpm::sanitize_bpm),
        camelot_key: row.camelot_key.clone(),
        energy: row.energy.map(|v| v as f32),
        embedding,
        semantic,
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
                            tier: 1,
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

    #[tokio::test]
    async fn unavailable_manager_reports_unavailable_and_refuses_controls() {
        let db = test_db::migrated().await;
        let mgr = SonicManager::with_runtime(stub_runtime(false), 1);
        assert!(!mgr.is_available());
        let st = mgr.status();
        assert!(!st.available);
        assert_eq!(st.state, SonicIndexerState::Unavailable);
        assert!(mgr
            .control_in(&db, SonicControlAction::Pause)
            .await
            .is_err());
    }

    #[tokio::test]
    async fn startup_opt_out_skips_probe_scans_and_exports_without_erasing_saved_results() {
        static DISABLED: LazyLock<SonicManager> = LazyLock::new(|| {
            SonicManager::configured(false, 4, || panic!("disabled server probed the runtime"))
        });
        let db = test_db::migrated().await;
        AppConfig::set_in(&db, keys::SONIC_PAUSED, "true")
            .await
            .unwrap();
        let row = TrackAudioFeatureRow {
            file_key: "cached".into(),
            song_id: "song".into(),
            analyzer_version: ANALYZER_VERSION,
            embedding_dim: 2,
            embedding_f16: encode_f16_le(&[1., 0.]),
            ..Default::default()
        };
        TrackAudioFeatureRow::upsert(&db, &row).await.unwrap();
        DISABLED.start_background().await;
        assert!(!DISABLED.started.load(Ordering::SeqCst));
        DISABLED.hydrate_from_db(&db).await;
        DISABLED.enqueue_song_ids(vec!["song".into()]);
        assert!(!DISABLED.has_priority_ids());
        assert!(!DISABLED.has_embeddings());
        assert!(DISABLED.index().read().unwrap().is_empty());
        assert!(!DISABLED.is_available());
        assert_eq!(DISABLED.status().state, SonicIndexerState::Disabled);
        for action in [
            SonicControlAction::Resume,
            SonicControlAction::Rescan,
            SonicControlAction::Pause,
            SonicControlAction::SetWorkers { workers: 2 },
        ] {
            assert!(DISABLED.control_in(&db, action).await.is_err());
        }
        assert!(!DISABLED.rescan_requested.load(Ordering::SeqCst));
        let response = DISABLED
            .export_neighbors_for_user(
                "alice",
                &HashSet::from(["song".into()]),
                &HashMap::new(),
                Some(42),
            )
            .await;
        assert_eq!(response, SonicNeighborsResponse::default());
        assert!(DISABLED.neighbors_cache.lock().unwrap().is_empty());

        let enabled = SonicManager::with_runtime(stub_runtime(true), 1);
        enabled.restore_pause_in(&db).await;
        enabled.hydrate_from_db(&db).await;
        assert_eq!(enabled.status().state, SonicIndexerState::Paused);
        assert!(enabled.has_embeddings());
    }

    #[tokio::test]
    async fn pause_survives_restart_until_an_admin_resumes_or_rescans() {
        let db = test_db::migrated().await;
        let restart = || async {
            let mgr = SonicManager::with_runtime(stub_runtime(true), 1);
            mgr.restore_pause_in(&db).await;
            mgr
        };
        for action in [SonicControlAction::Resume, SonicControlAction::Rescan] {
            let mgr = restart().await;
            assert_eq!(mgr.status().state, SonicIndexerState::Idle);
            mgr.control_in(&db, SonicControlAction::Pause)
                .await
                .unwrap();
            mgr.control_in(&db, SonicControlAction::SetWorkers { workers: 2 })
                .await
                .unwrap();
            let rebooted = restart().await;
            assert_eq!(rebooted.status().state, SonicIndexerState::Paused);
            rebooted.control_in(&db, action).await.unwrap();
            assert_eq!(restart().await.status().state, SonicIndexerState::Idle);
        }
    }

    #[tokio::test]
    async fn an_unreadable_or_unwritable_setting_never_starts_a_scan() {
        let db = test_db::migrated().await;
        let mgr = SonicManager::with_runtime(stub_runtime(true), 1);
        db.close().await;
        mgr.restore_pause_in(&db).await;
        assert!(mgr
            .control_in(&db, SonicControlAction::Rescan)
            .await
            .is_err());
        assert!(!mgr.rescan_requested.load(Ordering::SeqCst));
        assert_eq!(mgr.status().state, SonicIndexerState::Paused);
    }

    #[tokio::test]
    async fn control_actions_update_state_and_validate_worker_bounds() {
        let db = test_db::migrated().await;
        let mgr = SonicManager::with_runtime(stub_runtime(true), 1);
        assert_eq!(mgr.status().state, SonicIndexerState::Idle);

        let paused = mgr
            .control_in(&db, SonicControlAction::Pause)
            .await
            .unwrap();
        assert!(paused.paused);
        assert_eq!(paused.state, SonicIndexerState::Paused);

        let resumed = mgr
            .control_in(&db, SonicControlAction::Resume)
            .await
            .unwrap();
        assert!(!resumed.paused);
        assert_eq!(resumed.state, SonicIndexerState::Idle);

        let scaled = mgr
            .control_in(&db, SonicControlAction::SetWorkers { workers: 3 })
            .await
            .unwrap();
        assert_eq!(scaled.workers, 3);

        assert!(mgr
            .control_in(&db, SonicControlAction::SetWorkers { workers: 0 })
            .await
            .is_err());
        assert!(mgr
            .control_in(&db, SonicControlAction::SetWorkers { workers: 5 })
            .await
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
            ..Default::default()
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
            ..Default::default()
        };
        TrackAudioFeatureRow::upsert(&db, &row_a).await.unwrap();
        TrackAudioFeatureRow::upsert(&db, &row_b).await.unwrap();

        let mgr = SonicManager::with_runtime(stub_runtime(false), 1);
        mgr.hydrate_from_db(&db).await;

        assert_eq!(mgr.status().analyzed_tracks, 2);
        let allowed_all: HashSet<String> = ["s-a".into(), "s-b".into()].into_iter().collect();
        let empty_bpms = HashMap::new();
        let exported = mgr
            .export_neighbors_for_user("alice", &allowed_all, &empty_bpms, None)
            .await;
        assert!(exported.available);
        assert_eq!(exported.entries.len(), 2);
        assert_eq!(exported.entries[0].song_id, "s-a");
        assert_eq!(exported.entries[0].neighbors.len(), 1);
        assert_eq!(exported.entries[0].neighbors[0].neighbor_song_id, "s-b");

        // Matching version returns empty entries delta while staying available.
        let unchanged = mgr
            .export_neighbors_for_user("alice", &allowed_all, &empty_bpms, Some(exported.version))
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
                semantic: None,
            });
            idx.upsert(SonicTrackEntry {
                song_id: "a2".into(),
                bpm: Some(122.0),
                camelot_key: Some("8A".into()),
                energy: Some(0.75),
                embedding: vec![0.6, 0.8, 0.0],
                semantic: None,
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
                    semantic: None,
                });
            }
        }
        mgr.bump_export_epoch();

        let allowed_a: HashSet<String> = ["a1".into(), "a2".into()].into_iter().collect();
        let allowed_b: HashSet<String> = (0..20).map(|i| format!("b-{i:02}")).collect();
        let empty_bpms = HashMap::new();

        let resp_a = mgr
            .export_neighbors_for_user("alice", &allowed_a, &empty_bpms, None)
            .await;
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

        let resp_b = mgr
            .export_neighbors_for_user("bob", &allowed_b, &empty_bpms, None)
            .await;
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
            .export_neighbors_for_user("alice", &allowed_a, &empty_bpms, Some(resp_a.version))
            .await;
        assert!(cached_a.available);
        assert_eq!(cached_a.version, resp_a.version);
        assert!(cached_a.entries.is_empty());

        // Flushing the batch bumps export_epoch, producing a fresh version.
        mgr.flush_export_epoch();
        let refreshed_a = mgr
            .export_neighbors_for_user("alice", &allowed_a, &empty_bpms, Some(resp_a.version))
            .await;
        assert!(refreshed_a.available);
        assert_ne!(refreshed_a.version, resp_a.version);
        assert_eq!(refreshed_a.entries.len(), 2);
    }

    #[tokio::test]
    async fn set_workers_signals_active_batch_scale_up_cleanly() {
        let db = test_db::migrated().await;
        let mgr = SonicManager::with_runtime(stub_runtime(true), 1);
        let initial_epoch = mgr.worker_scale_epoch.load(Ordering::SeqCst);
        assert!(!mgr.should_break_for_scale_up(initial_epoch, 1));

        // Raising workers bumps scale epoch and instructs active batch (1 slot) to break cleanly.
        let status = mgr
            .control_in(&db, SonicControlAction::SetWorkers { workers: 3 })
            .await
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
            .control_in(&db, SonicControlAction::SetWorkers { workers: 2 })
            .await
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
            ..Default::default()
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
            ..Default::default()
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
                    tier: 1,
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

    #[tokio::test]
    async fn remove_song_ids_evicts_db_index_and_export_cache_even_when_worker_unavailable() {
        let db = test_db::migrated().await;
        // Unavailable runtime simulates :light / :medium builds.
        let mgr = SonicManager::with_runtime(stub_runtime(false), 1);

        let row_a = TrackAudioFeatureRow {
            file_key: "fk-a".into(),
            song_id: "s-a".into(),
            file_size: 1000,
            file_mtime: 1_700_000_000,
            analyzer_version: ANALYZER_VERSION,
            bpm: Some(120.0),
            camelot_key: Some("8A".into()),
            energy: Some(0.8),
            embedding_dim: 3,
            embedding_f16: encode_f16_le(&[1.0, 0.0, 0.0]),
            ..Default::default()
        };
        let row_b = TrackAudioFeatureRow {
            file_key: "fk-b".into(),
            song_id: "s-b".into(),
            file_size: 2000,
            file_mtime: 1_700_000_001,
            analyzer_version: ANALYZER_VERSION,
            bpm: Some(122.0),
            camelot_key: Some("9A".into()),
            energy: Some(0.75),
            embedding_dim: 3,
            embedding_f16: encode_f16_le(&[0.8, 0.6, 0.0]),
            ..Default::default()
        };
        TrackAudioFeatureRow::upsert(&db, &row_a).await.unwrap();
        TrackAudioFeatureRow::upsert(&db, &row_b).await.unwrap();
        mgr.hydrate_from_db(&db).await;

        let allowed: HashSet<String> = ["s-a".into(), "s-b".into()].into_iter().collect();
        let empty_bpms = HashMap::new();
        let before = mgr
            .export_neighbors_for_user("alice", &allowed, &empty_bpms, None)
            .await;
        assert!(before.available);
        assert_eq!(before.entries.len(), 2);

        let epoch_before = mgr.export_epoch.load(Ordering::SeqCst);
        mgr.remove_song_ids_in(&db, &["s-b".into()]).await;

        assert!(
            mgr.export_epoch.load(Ordering::SeqCst) > epoch_before,
            "remove_song_ids_in must bump export_epoch"
        );
        assert!(mgr.index.read().unwrap().get_vector("s-b").is_none());
        assert!(mgr.index.read().unwrap().get_vector("s-a").is_some());
        assert_eq!(mgr.status().analyzed_tracks, 1);

        let remaining = TrackAudioFeatureRow::list_all_keys_and_song_ids(&db)
            .await
            .unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].1, "s-a");

        // Even with the SAME allowed_song_ids set (before Navidrome rescans), cached export is
        // invalidated and s-b is absent from both entries and neighbor lists.
        let after = mgr
            .export_neighbors_for_user("alice", &allowed, &empty_bpms, Some(before.version))
            .await;
        assert!(after.available);
        assert_ne!(after.version, before.version);
        assert_eq!(after.entries.len(), 1);
        assert_eq!(after.entries[0].song_id, "s-a");
        assert!(after.entries[0].neighbors.is_empty());
    }

    #[tokio::test]
    async fn promoted_track_rekeys_existing_embedding_in_place_and_skips_reanalysis() {
        let db = test_db::migrated().await;
        let mgr = SonicManager::with_runtime(stub_runtime(true), 1);

        let discovery_fk = file_key(1, "Discovery/Balanced/Band/Track.flac");
        let permanent_fk = file_key(1, "Band/Album/Track.flac");
        let replaced_old_fk = file_key(1, "Discovery/Balanced/Band/Upgraded.mp3");
        let replaced_new_fk = file_key(1, "Band/Album/Upgraded.flac");

        let promo_row = TrackAudioFeatureRow {
            file_key: discovery_fk.clone(),
            song_id: "s-promo".into(),
            file_size: 42_000,
            file_mtime: 1_700_000_000,
            analyzer_version: ANALYZER_VERSION,
            bpm: Some(126.0),
            camelot_key: Some("10A".into()),
            energy: Some(0.84),
            embedding_dim: 3,
            embedding_f16: encode_f16_le(&[0.6, 0.8, 0.0]),
            ..Default::default()
        };
        let upgraded_row = TrackAudioFeatureRow {
            file_key: replaced_old_fk.clone(),
            song_id: "s-upgraded".into(),
            file_size: 10_000,
            file_mtime: 1_700_000_000,
            analyzer_version: ANALYZER_VERSION,
            bpm: Some(120.0),
            camelot_key: Some("8A".into()),
            energy: Some(0.7),
            embedding_dim: 3,
            embedding_f16: encode_f16_le(&[1.0, 0.0, 0.0]),
            ..Default::default()
        };
        TrackAudioFeatureRow::upsert(&db, &promo_row).await.unwrap();
        TrackAudioFeatureRow::upsert(&db, &upgraded_row)
            .await
            .unwrap();

        let stub = crate::test_navidrome::NavidromeStub::start();
        let promoted_song: NativeSong = serde_json::from_value(serde_json::json!({
            "id": "s-promo",
            "path": "Band/Album/Track.flac",
            "title": "Track",
            "size": 42000,
            "libraryId": 1,
            "libraryPath": "/music",
            "missing": false,
            "updatedAt": "2024-01-15T12:00:00Z",
            "artist": "Band",
            "album": "Album",
            "albumArtist": "Band"
        }))
        .unwrap();
        // Different file_size (e.g. upgraded from MP3 to FLAC) must NOT reuse old embedding.
        let upgraded_song: NativeSong = serde_json::from_value(serde_json::json!({
            "id": "s-upgraded",
            "path": "Band/Album/Upgraded.flac",
            "title": "Upgraded",
            "size": 99000,
            "libraryId": 1,
            "libraryPath": "/music",
            "missing": false,
            "updatedAt": "2024-01-15T12:00:00Z",
            "artist": "Band",
            "album": "Album",
            "albumArtist": "Band"
        }))
        .unwrap();

        let pending = mgr
            .compute_pending(
                &db,
                vec![
                    PendingSong {
                        file_key: permanent_fk.clone(),
                        song: promoted_song,
                        navidrome: stub.client(),
                        tier: 1,
                    },
                    PendingSong {
                        file_key: replaced_new_fk,
                        song: upgraded_song,
                        navidrome: stub.client(),
                        tier: 1,
                    },
                ],
            )
            .await
            .unwrap();

        // Only s-upgraded (different file_size) is pending; s-promo reused its embedding!
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].song.id, "s-upgraded");

        // s-promo is re-keyed in place in SQLite and hydrated into SonicIndex.
        let rows = TrackAudioFeatureRow::get_by_file_keys(
            &db,
            &[discovery_fk.clone(), permanent_fk.clone()],
        )
        .await
        .unwrap();
        assert!(!rows.contains_key(&discovery_fk));
        let rekeyed = rows.get(&permanent_fk).expect("promoted row re-keyed");
        assert_eq!(rekeyed.song_id, "s-promo");
        assert_eq!(rekeyed.file_size, 42_000);
        assert_eq!(rekeyed.camelot_key.as_deref(), Some("10A"));
        assert!(mgr.index.read().unwrap().get_vector("s-promo").is_some());
    }

    #[tokio::test]
    async fn real_staged_removal_and_library_carry_out_evict_track_audio_features() {
        use crate::core::delete_guard::staging::{remove_staged_in, StagedOutcome};
        use crate::core::delete_guard::test_support::Library;
        use crate::core::delete_guard::{ForgetVia, Origin, Verdict};
        use crate::import_queue::test_support::stub_queue;
        use crate::models::folder::Folder;
        use shared::navidrome::DeletionReason;

        let lib = Library::new().await;
        let (queue, _stub_imp) = stub_queue();

        // 1. Staged discovery removal evicts track_audio_features for the discovery song_id.
        let staged = lib
            .root
            .join("music/alice/Discovery/Balanced/Act/Staged.flac");
        std::fs::create_dir_all(staged.parent().unwrap()).unwrap();
        std::fs::write(&staged, b"audio-staged").unwrap();
        let track = lib
            .pending_track("t-evict", "alice-music", "Balanced", &staged, Some("s-disc-evict"))
            .await;
        let disc_row = TrackAudioFeatureRow {
            file_key: file_key(1, "Discovery/Balanced/Act/Staged.flac"),
            song_id: "s-disc-evict".into(),
            file_size: 12,
            file_mtime: 1_700_000_000,
            analyzer_version: ANALYZER_VERSION,
            bpm: Some(120.0),
            camelot_key: Some("8A".into()),
            energy: Some(0.8),
            embedding_dim: 3,
            embedding_f16: encode_f16_le(&[1.0, 0.0, 0.0]),
            ..Default::default()
        };
        TrackAudioFeatureRow::upsert(&lib.db, &disc_row)
            .await
            .unwrap();
        let folder = Folder {
            id: "alice-music".into(),
            user_id: "alice".into(),
            name: "Music".into(),
            path: lib.root.join("music/alice").to_string_lossy().into_owned(),
        };
        remove_staged_in(&lib.db, &queue, &track, &folder, StagedOutcome::Removed)
            .await
            .unwrap();
        let remaining_disc = TrackAudioFeatureRow::get_valid_by_song_ids(
            &lib.db,
            &["s-disc-evict".into()],
            MIN_COMPATIBLE_EMBEDDING_VERSION,
            ANALYZER_VERSION,
        )
        .await
        .unwrap();
        assert!(
            remaining_disc.is_empty(),
            "remove_staged_in must evict track_audio_features for removed discovery track"
        );

        // 2. Permanent library Guard::carry_out evicts track_audio_features for the deleted song_id.
        let lib_row = TrackAudioFeatureRow {
            file_key: file_key(1, "alice/A/x.flac"),
            song_id: "s1".into(),
            file_size: 5,
            file_mtime: 1_700_000_000,
            analyzer_version: ANALYZER_VERSION,
            bpm: Some(120.0),
            camelot_key: Some("8A".into()),
            energy: Some(0.8),
            embedding_dim: 3,
            embedding_f16: encode_f16_le(&[0.0, 1.0, 0.0]),
            ..Default::default()
        };
        TrackAudioFeatureRow::upsert(&lib.db, &lib_row)
            .await
            .unwrap();
        let guard = lib.guard();
        let Verdict::Library(checked) = guard.check_song(&lib.alice(), "s1").await.unwrap() else {
            panic!("expected library verdict for s1");
        };
        guard
            .carry_out(
                &lib.alice(),
                checked,
                DeletionReason::Cleanup,
                &Origin::Ui,
                ForgetVia::Queue(queue.clone()),
            )
            .await
            .unwrap();
        let remaining_lib = TrackAudioFeatureRow::get_valid_by_song_ids(
            &lib.db,
            &["s1".into()],
            MIN_COMPATIBLE_EMBEDDING_VERSION,
            ANALYZER_VERSION,
        )
        .await
        .unwrap();
        assert!(
            remaining_lib.is_empty(),
            "Guard::carry_out must evict track_audio_features for deleted library track"
        );
    }

    #[tokio::test]
    async fn in_flight_worker_result_for_evicted_song_is_discarded_and_not_resurrected() {
        let db = test_db::migrated().await;
        let mgr = SonicManager::with_runtime(stub_runtime(true), 1);

        // Batch starts before eviction.
        let batch_started_gen = mgr.current_eviction_gen();

        // While the ONNX worker is analyzing both songs, s-race-del is deleted and evicted.
        mgr.remove_song_ids_in(&db, &["s-race-del".into()]).await;

        let make_result = || SonicAnalysisResult {
            bpm: Some(124.0),
            camelot_key: Some("8A".into()),
            energy: Some(0.82),
            embedding: vec![0.6, 0.8, 0.0],
            embedding_norm: Some(10.0),
            discogs_tags: Vec::new(),
            moodtheme_tags: Vec::new(),
            semantic: None,
        };

        // In-flight result for evicted song MUST be skipped (not written to SQLite or SonicIndex).
        let del_committed = mgr
            .commit_analysis_result(
                &db,
                &file_key(1, "Band/LP/deleted.flac"),
                "s-race-del",
                1000,
                1_700_000_000,
                make_result(),
                batch_started_gen,
            )
            .await;
        assert!(
            !del_committed,
            "in-flight result for song evicted mid-analysis must be discarded"
        );
        assert!(mgr.index.read().unwrap().get_vector("s-race-del").is_none());
        let db_del = TrackAudioFeatureRow::get_valid_by_song_ids(
            &db,
            &["s-race-del".into()],
            MIN_COMPATIBLE_EMBEDDING_VERSION,
            ANALYZER_VERSION,
        )
        .await
        .unwrap();
        assert!(db_del.is_empty());

        // In-flight result for non-evicted song commits normally.
        let keep_committed = mgr
            .commit_analysis_result(
                &db,
                &file_key(1, "Band/LP/kept.flac"),
                "s-race-keep",
                2000,
                1_700_000_001,
                make_result(),
                batch_started_gen,
            )
            .await;
        assert!(keep_committed);
        assert!(mgr.index.read().unwrap().get_vector("s-race-keep").is_some());
        let db_keep = TrackAudioFeatureRow::get_valid_by_song_ids(
            &db,
            &["s-race-keep".into()],
            MIN_COMPATIBLE_EMBEDDING_VERSION,
            ANALYZER_VERSION,
        )
        .await
        .unwrap();
        assert_eq!(db_keep.len(), 1);

        // A later sweep started AFTER the eviction (e.g. re-imported track) can commit normally.
        let next_batch_gen = mgr.current_eviction_gen();
        let reimported = mgr
            .commit_analysis_result(
                &db,
                &file_key(1, "Band/LP/deleted.flac"),
                "s-race-del",
                1000,
                1_700_000_002,
                make_result(),
                next_batch_gen,
            )
            .await;
        assert!(reimported);
        assert!(mgr.index.read().unwrap().get_vector("s-race-del").is_some());
    }

    fn native_song_for_test(id: &str, path: &str, size: u64, updated_at: &str) -> NativeSong {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "path": path,
            "title": id,
            "size": size,
            "libraryId": 1,
            "libraryPath": "/music",
            "missing": false,
            "updatedAt": updated_at,
            "artist": "Artist",
            "album": "Album",
            "albumArtist": "Artist"
        }))
        .unwrap()
    }

    #[tokio::test]
    async fn zero_downtime_v1_to_v2_rolling_upgrade_hydrates_and_exports_live() {
        let db = test_db::migrated().await;

        let v1_a = TrackAudioFeatureRow {
            file_key: file_key(1, "Band/LP/a.flac"),
            song_id: "s-v1-a".into(),
            file_size: 1000,
            file_mtime: 1_700_000_000,
            analyzer_version: 1,
            bpm: Some(120.0),
            camelot_key: Some("8A".into()),
            energy: Some(0.8),
            embedding_dim: 3,
            embedding_f16: encode_f16_le(&[1.0, 0.0, 0.0]),
            ..Default::default()
        };
        let v1_b = TrackAudioFeatureRow {
            file_key: file_key(1, "Band/LP/b.flac"),
            song_id: "s-v1-b".into(),
            file_size: 1100,
            file_mtime: 1_700_000_000,
            analyzer_version: 1,
            bpm: Some(122.0),
            camelot_key: Some("8A".into()),
            energy: Some(0.78),
            embedding_dim: 3,
            embedding_f16: encode_f16_le(&[0.8, 0.6, 0.0]),
            ..Default::default()
        };
        TrackAudioFeatureRow::upsert(&db, &v1_a).await.unwrap();
        TrackAudioFeatureRow::upsert(&db, &v1_b).await.unwrap();

        assert_eq!(ANALYZER_VERSION, 3);
        let mgr = SonicManager::with_runtime(stub_runtime(true), 1);
        mgr.hydrate_from_db(&db).await;

        assert!(mgr.has_embeddings(), "v1 rows must hydrate live at v3 boot");
        assert_eq!(mgr.status().analyzed_tracks, 2);

        let allowed: HashSet<String> = ["s-v1-a".into(), "s-v1-b".into()].into_iter().collect();
        let empty_bpms = HashMap::new();
        let exported = mgr
            .export_neighbors_for_user("alice", &allowed, &empty_bpms, None)
            .await;
        assert!(exported.available);
        assert_eq!(exported.entries.len(), 2);
        let a_entry = exported
            .entries
            .iter()
            .find(|e| e.song_id == "s-v1-a")
            .expect("v1 track exported");
        assert_eq!(a_entry.neighbors.len(), 1);
        assert_eq!(a_entry.neighbors[0].neighbor_song_id, "s-v1-b");
    }

    #[tokio::test]
    async fn mark_failed_preserves_v1_embedding_without_retry_loop_and_clears_when_file_changes() {
        let db = test_db::migrated().await;
        let fk = file_key(1, "Band/LP/track.flac");
        let v1_blob = encode_f16_le(&[0.6, 0.8, 0.0]);
        let v1_row = TrackAudioFeatureRow {
            file_key: fk.clone(),
            song_id: "s-v1".into(),
            file_size: 2048,
            file_mtime: 1_700_000_000,
            analyzer_version: 1,
            bpm: Some(118.0),
            camelot_key: Some("7A".into()),
            energy: Some(0.65),
            embedding_dim: 3,
            embedding_f16: v1_blob.clone(),
            ..Default::default()
        };
        TrackAudioFeatureRow::upsert(&db, &v1_row).await.unwrap();

        let mgr = SonicManager::with_runtime(stub_runtime(true), 1);
        mgr.record_track_failure(
            &db,
            &fk,
            "s-v1",
            2048,
            1_700_000_000,
            "transient v2 backfill failure",
        )
        .await;

        let persisted = TrackAudioFeatureRow::get_by_file_keys(&db, std::slice::from_ref(&fk))
            .await
            .unwrap();
        let row = &persisted[&fk];
        assert_eq!(row.analyzer_version, ANALYZER_VERSION);
        assert_eq!(row.error.as_deref(), Some("transient v2 backfill failure"));
        assert_eq!(row.embedding_f16, v1_blob);
        assert_eq!(row.bpm, Some(118.0));
        assert_eq!(row.energy, Some(0.65));

        // Reboot hydrates the preserved v1 embedding and compute_pending does NOT loop on it.
        let rebooted = SonicManager::with_runtime(stub_runtime(true), 1);
        rebooted.hydrate_from_db(&db).await;
        assert!(rebooted.index.read().unwrap().get_vector("s-v1").is_some());

        let stub = crate::test_navidrome::NavidromeStub::start();
        let unchanged_song =
            native_song_for_test("s-v1", "Band/LP/track.flac", 2048, "2023-11-14T22:13:20Z");
        let pending = rebooted
            .compute_pending(
                &db,
                vec![PendingSong {
                    file_key: fk.clone(),
                    song: unchanged_song,
                    navidrome: stub.client(),
                    tier: 1,
                }],
            )
            .await
            .unwrap();
        assert!(
            pending.is_empty(),
            "preserved v1 row after v2 failure must not re-queue infinitely"
        );

        // When file_size or file_mtime changes, a failure MUST clear the stale v1 blob.
        rebooted
            .record_track_failure(
                &db,
                &fk,
                "s-v1",
                4096,
                1_700_000_999,
                "corrupt modified audio",
            )
            .await;
        let cleared = TrackAudioFeatureRow::get_by_file_keys(&db, std::slice::from_ref(&fk))
            .await
            .unwrap();
        assert_eq!(cleared[&fk].embedding_dim, 0);
        assert!(cleared[&fk].embedding_f16.is_empty());
        assert_eq!(cleared[&fk].bpm, None);
        assert_eq!(cleared[&fk].energy, None);
    }

    #[tokio::test]
    async fn compute_pending_orders_tier0_priority_before_tier1_unindexed_before_tier2_v1_backfill()
    {
        let db = test_db::migrated().await;
        let mgr = SonicManager::with_runtime(stub_runtime(true), 1);

        let v1_fk = file_key(1, "Band/LP/v1_backfill.flac");
        let v1_row = TrackAudioFeatureRow {
            file_key: v1_fk.clone(),
            song_id: "s-v1".into(),
            file_size: 1000,
            file_mtime: 1_700_000_000,
            analyzer_version: 1,
            bpm: Some(120.0),
            camelot_key: Some("8A".into()),
            energy: Some(0.7),
            embedding_dim: 3,
            embedding_f16: encode_f16_le(&[1.0, 0.0, 0.0]),
            ..Default::default()
        };
        TrackAudioFeatureRow::upsert(&db, &v1_row).await.unwrap();

        let v2_fk = file_key(1, "Band/LP/v2_done.flac");
        let v2_row = TrackAudioFeatureRow {
            file_key: v2_fk.clone(),
            song_id: "s-v2".into(),
            file_size: 1000,
            file_mtime: 1_700_000_000,
            analyzer_version: ANALYZER_VERSION,
            bpm: Some(122.0),
            camelot_key: Some("8A".into()),
            energy: Some(0.75),
            embedding_dim: 3,
            embedding_f16: encode_f16_le(&[0.0, 1.0, 0.0]),
            ..Default::default()
        };
        TrackAudioFeatureRow::upsert(&db, &v2_row).await.unwrap();

        // Priority-enqueue two tracks (one unindexed, one v1 backfill) to verify Tier 0 ordering.
        mgr.enqueue_song_ids(vec!["s-prio-1".into(), "s-prio-2".into()]);

        let stub = crate::test_navidrome::NavidromeStub::start();
        let catalog = vec![
            PendingSong {
                file_key: v1_fk.clone(),
                song: native_song_for_test(
                    "s-v1",
                    "Band/LP/v1_backfill.flac",
                    1000,
                    "2023-11-14T22:13:20Z",
                ),
                navidrome: stub.client(),
                tier: 1,
            },
            PendingSong {
                file_key: file_key(1, "Band/LP/new_track.flac"),
                song: native_song_for_test(
                    "s-new",
                    "Band/LP/new_track.flac",
                    1000,
                    "2023-11-14T22:13:20Z",
                ),
                navidrome: stub.client(),
                tier: 1,
            },
            PendingSong {
                file_key: file_key(1, "Band/LP/prio2.flac"),
                song: native_song_for_test(
                    "s-prio-2",
                    "Band/LP/prio2.flac",
                    1000,
                    "2023-11-14T22:13:20Z",
                ),
                navidrome: stub.client(),
                tier: 1,
            },
            PendingSong {
                file_key: file_key(1, "Band/LP/prio1.flac"),
                song: native_song_for_test(
                    "s-prio-1",
                    "Band/LP/prio1.flac",
                    1000,
                    "2023-11-14T22:13:20Z",
                ),
                navidrome: stub.client(),
                tier: 1,
            },
            PendingSong {
                file_key: v2_fk,
                song: native_song_for_test(
                    "s-v2",
                    "Band/LP/v2_done.flac",
                    1000,
                    "2023-11-14T22:13:20Z",
                ),
                navidrome: stub.client(),
                tier: 1,
            },
        ];

        let pending = mgr.compute_pending(&db, catalog).await.unwrap();
        let order: Vec<(&str, u8)> = pending
            .iter()
            .map(|p| (p.song.id.as_str(), p.tier))
            .collect();
        assert_eq!(
            order,
            vec![
                ("s-prio-1", 0),
                ("s-prio-2", 0),
                ("s-new", 1),
                ("s-v1", 2),
            ]
        );
        // The v1 track remains hydrated live in SonicIndex while waiting in Tier 2.
        assert!(mgr.index.read().unwrap().get_vector("s-v1").is_some());
    }

    #[tokio::test]
    async fn semantic_only_v2_commit_has_zero_neighbor_churn_and_advances_mix_plan_epoch() {
        let db = test_db::migrated().await;
        let fk_a = file_key(1, "Band/LP/a.flac");
        let fk_b = file_key(1, "Band/LP/b.flac");

        let v1_a = TrackAudioFeatureRow {
            file_key: fk_a.clone(),
            song_id: "s-a".into(),
            file_size: 1000,
            file_mtime: 1_700_000_000,
            analyzer_version: 1,
            bpm: Some(124.0),
            camelot_key: Some("8A".into()),
            energy: Some(0.80),
            embedding_dim: 3,
            embedding_f16: encode_f16_le(&[0.6, 0.8, 0.0]),
            ..Default::default()
        };
        let v1_b = TrackAudioFeatureRow {
            file_key: fk_b.clone(),
            song_id: "s-b".into(),
            file_size: 1000,
            file_mtime: 1_700_000_000,
            analyzer_version: 1,
            bpm: Some(122.0),
            camelot_key: Some("8A".into()),
            energy: Some(0.75),
            embedding_dim: 3,
            embedding_f16: encode_f16_le(&[0.8, 0.6, 0.0]),
            ..Default::default()
        };
        TrackAudioFeatureRow::upsert(&db, &v1_a).await.unwrap();
        TrackAudioFeatureRow::upsert(&db, &v1_b).await.unwrap();

        let mgr = SonicManager::with_runtime(stub_runtime(true), 1);
        mgr.hydrate_from_db(&db).await;

        let allowed: HashSet<String> = ["s-a".into(), "s-b".into()].into_iter().collect();
        let empty_bpms = HashMap::new();
        let before_neighbors = mgr
            .export_neighbors_for_user("alice", &allowed, &empty_bpms, None)
            .await;
        let export_epoch_before = mgr.export_epoch();
        let mix_epoch_before = mgr.mix_plan_epoch();
        let rev_before = mgr.index.read().unwrap().revision();
        let analyzed_before = mgr.status().analyzed_tracks;
        assert_eq!(analyzed_before, 2);

        // Commit a vector-identical v2 result adding semantic heads onto s-a.
        let discogs_tags = vec![(397u16, 0.88f32)];
        let moodtheme_tags = vec![(5u8, 0.72f32)];
        let semantic = SonicSemanticMeta::from_raw(
            &discogs_tags,
            &moodtheme_tags,
            [
                Some(0.91),
                Some(0.25),
                Some(0.70),
                Some(0.05),
                Some(0.82),
                Some(0.40),
                Some(0.20),
                Some(0.08),
                Some(0.55),
                Some(0.66),
            ],
        )
        .map(Box::new);
        let v2_result = SonicAnalysisResult {
            bpm: Some(124.0),
            camelot_key: Some("8A".into()),
            energy: Some(0.80),
            embedding: vec![0.6, 0.8, 0.0],
            embedding_norm: Some(12.3),
            discogs_tags,
            moodtheme_tags,
            semantic,
        };

        let gen = mgr.current_eviction_gen();
        assert!(
            mgr.commit_analysis_result(&db, &fk_a, "s-a", 1000, 1_700_000_000, v2_result, gen)
                .await
        );
        mgr.flush_export_epoch();
        mgr.flush_semantic_epoch();

        // Semantic-only upgrade MUST NOT bump export_epoch, index.revision(), neighbors version,
        // or double-count analyzed_tracks.
        assert_eq!(mgr.export_epoch(), export_epoch_before);
        assert_eq!(mgr.index.read().unwrap().revision(), rev_before);
        assert_eq!(mgr.status().analyzed_tracks, analyzed_before);
        let after_neighbors = mgr
            .export_neighbors_for_user(
                "alice",
                &allowed,
                &empty_bpms,
                Some(before_neighbors.version),
            )
            .await;
        assert_eq!(after_neighbors.version, before_neighbors.version);
        assert!(after_neighbors.entries.is_empty());

        // Mix-plan epoch MUST advance after flush, and semantic metadata MUST be live in RAM + DB.
        assert_ne!(mgr.mix_plan_epoch(), mix_epoch_before);
        {
            let idx = mgr.index.read().unwrap();
            let sem = idx
                .get_meta("s-a")
                .and_then(|m| m.semantic.as_deref())
                .expect("s-a semantic metadata live in SonicIndex");
            assert!((sem.p_instrumental().unwrap() - 0.91).abs() < 1e-3);
            assert!(sem.acoustic_domains().ost >= 0.85);
        }
        let db_rows = TrackAudioFeatureRow::get_by_file_keys(&db, std::slice::from_ref(&fk_a))
            .await
            .unwrap();
        assert_eq!(db_rows[&fk_a].analyzer_version, ANALYZER_VERSION);
        assert!((db_rows[&fk_a].embedding_norm.unwrap() - 12.3).abs() < 1e-4);
        assert!(db_rows[&fk_a].discogs_tags_json.is_some());
        assert!((db_rows[&fk_a].p_instrumental.unwrap() - 0.91).abs() < 1e-3);
    }

    #[tokio::test]
    async fn modified_file_failure_evicts_ram_vector_bumps_epoch_and_keeps_counts_accurate() {
        let db = test_db::migrated().await;
        let fk = file_key(1, "Band/LP/track.flac");
        let v1_row = TrackAudioFeatureRow {
            file_key: fk.clone(),
            song_id: "s-mod".into(),
            file_size: 2048,
            file_mtime: 1_700_000_000,
            analyzer_version: 1,
            bpm: Some(120.0),
            camelot_key: Some("8A".into()),
            energy: Some(0.70),
            embedding_dim: 3,
            embedding_f16: encode_f16_le(&[0.6, 0.8, 0.0]),
            ..Default::default()
        };
        TrackAudioFeatureRow::upsert(&db, &v1_row).await.unwrap();

        let mgr = SonicManager::with_runtime(stub_runtime(true), 1);
        mgr.hydrate_from_db(&db).await;
        assert!(mgr.index.read().unwrap().get_vector("s-mod").is_some());
        assert_eq!(mgr.status().analyzed_tracks, 1);
        assert_eq!(mgr.status().failed_tracks, 0);

        // Failure on the same unchanged file preserves the RAM vector and does not bump export_epoch.
        let epoch_before_same = mgr.export_epoch();
        mgr.record_track_failure(&db, &fk, "s-mod", 2048, 1_700_000_000, "transient error")
            .await;
        assert!(mgr.index.read().unwrap().get_vector("s-mod").is_some());
        assert_eq!(mgr.export_epoch(), epoch_before_same);
        assert_eq!(mgr.status().analyzed_tracks, 1);
        assert_eq!(mgr.status().failed_tracks, 1);

        // Repeated failure on a modified file evicts the stale vector from RAM, bumps export_epoch,
        // and updates (analyzed, failed) without double-counting failed_tracks.
        let epoch_before_mod = mgr.export_epoch();
        mgr.record_track_failure(&db, &fk, "s-mod", 4096, 1_700_000_999, "corrupt audio 1")
            .await;
        assert!(mgr.index.read().unwrap().get_vector("s-mod").is_none());
        assert_eq!(mgr.export_epoch(), epoch_before_mod + 1);
        assert_eq!(mgr.status().analyzed_tracks, 0);
        assert_eq!(mgr.status().failed_tracks, 1);

        // A second failure on the same modified file does not double-count failed_tracks.
        mgr.record_track_failure(&db, &fk, "s-mod", 4096, 1_700_000_999, "corrupt audio 2")
            .await;
        assert_eq!(mgr.status().analyzed_tracks, 0);
        assert_eq!(mgr.status().failed_tracks, 1);

        // If a stale vector were somehow left in RAM when DB already holds a cleared v2 row,
        // compute_pending also evicts it and bumps export_epoch.
        mgr.index.write().unwrap().upsert(SonicTrackEntry {
            song_id: "s-mod".into(),
            bpm: Some(120.0),
            camelot_key: Some("8A".into()),
            energy: Some(0.70),
            embedding: vec![0.6, 0.8, 0.0],
            semantic: None,
        });
        let epoch_before_pending = mgr.export_epoch();
        let stub = crate::test_navidrome::NavidromeStub::start();
        let pending = mgr
            .compute_pending(
                &db,
                vec![PendingSong {
                    file_key: fk.clone(),
                    song: native_song_for_test(
                        "s-mod",
                        "Band/LP/track.flac",
                        4096,
                        "2023-11-14T22:29:59Z",
                    ),
                    navidrome: stub.client(),
                    tier: 1,
                }],
            )
            .await
            .unwrap();
        assert!(pending.is_empty());
        assert!(mgr.index.read().unwrap().get_vector("s-mod").is_none());
        assert_eq!(mgr.export_epoch(), epoch_before_pending + 1);

        // Subsequent recovery via commit_analysis_result immediately clears failed_tracks.
        let recovered = SonicAnalysisResult {
            bpm: Some(122.0),
            camelot_key: Some("8A".into()),
            energy: Some(0.75),
            embedding: vec![0.8, 0.6, 0.0],
            embedding_norm: Some(10.0),
            discogs_tags: vec![],
            moodtheme_tags: vec![],
            semantic: None,
        };
        let gen = mgr.current_eviction_gen();
        assert!(
            mgr.commit_analysis_result(&db, &fk, "s-mod", 4096, 1_700_001_500, recovered, gen)
                .await
        );
        assert!(mgr.index.read().unwrap().get_vector("s-mod").is_some());
        assert_eq!(mgr.status().analyzed_tracks, 1);
        assert_eq!(mgr.status().failed_tracks, 0);
    }

    #[tokio::test]
    async fn hydrate_from_db_prefers_v2_semantic_meta_over_duplicate_v1_with_later_file_key() {
        let db = test_db::migrated().await;
        // Lexicographically earlier file_key holds v2 with semantic heads.
        let v2_row = TrackAudioFeatureRow {
            file_key: "1:a/v2_track.flac".into(),
            song_id: "s-dup".into(),
            file_size: 2048,
            file_mtime: 1_700_000_000,
            analyzer_version: ANALYZER_VERSION,
            bpm: Some(124.0),
            camelot_key: Some("8A".into()),
            energy: Some(0.80),
            embedding_dim: 3,
            embedding_f16: encode_f16_le(&[0.6, 0.8, 0.0]),
            embedding_norm: Some(12.0),
            discogs_tags_json: Some("[[397,0.90]]".into()),
            moodtheme_tags_json: Some("[[5,0.75]]".into()),
            p_instrumental: Some(0.92),
            ..Default::default()
        };
        // Lexicographically later file_key holds a stale v1 duplicate with no semantic heads.
        let v1_row = TrackAudioFeatureRow {
            file_key: "1:z/v1_duplicate.flac".into(),
            song_id: "s-dup".into(),
            file_size: 2048,
            file_mtime: 1_700_000_000,
            analyzer_version: 1,
            bpm: Some(124.0),
            camelot_key: Some("8A".into()),
            energy: Some(0.80),
            embedding_dim: 3,
            embedding_f16: encode_f16_le(&[0.6, 0.8, 0.0]),
            ..Default::default()
        };
        TrackAudioFeatureRow::upsert(&db, &v2_row).await.unwrap();
        TrackAudioFeatureRow::upsert(&db, &v1_row).await.unwrap();

        let mgr = SonicManager::with_runtime(stub_runtime(true), 1);
        mgr.hydrate_from_db(&db).await;

        let idx = mgr.index.read().unwrap();
        let sem = idx
            .get_meta("s-dup")
            .and_then(|m| m.semantic.as_deref())
            .expect("v2 SonicSemanticMeta must not be overwritten by duplicate v1 row");
        assert!((sem.p_instrumental().unwrap() - 0.92).abs() < 1e-3);
        assert!(sem.acoustic_domains().ost >= 0.85);
    }

    #[tokio::test]
    async fn zero_downtime_v2_to_v3_rolling_upgrade_hydrates_reconciles_id3_bpm_and_invalidates_on_tag_edit() {
        let db = test_db::migrated().await;

        let make_v2 = |path: &str, song_id: &str, bpm: f64, emb: &[f32]| TrackAudioFeatureRow {
            file_key: file_key(1, path),
            song_id: song_id.into(),
            file_size: 2048,
            file_mtime: 1_700_000_000,
            analyzer_version: 2,
            bpm: Some(bpm),
            camelot_key: Some("8A".into()),
            energy: Some(0.55),
            embedding_dim: 3,
            embedding_f16: encode_f16_le(emb),
            ..Default::default()
        };

        TrackAudioFeatureRow::upsert(
            &db,
            &make_v2("Band/LP/doubled.flac", "s-doubled", 146.0, &[1.0, 0.0, 0.0]),
        )
        .await
        .unwrap();
        TrackAudioFeatureRow::upsert(
            &db,
            &make_v2("Band/LP/ratio.flac", "s-ratio", 140.0, &[0.8, 0.6, 0.0]),
        )
        .await
        .unwrap();
        TrackAudioFeatureRow::upsert(
            &db,
            &make_v2("Band/LP/unrelated.flac", "s-unrelated", 120.0, &[0.0, 1.0, 0.0]),
        )
        .await
        .unwrap();

        assert_eq!(ANALYZER_VERSION, 3);
        let mgr = SonicManager::with_runtime(stub_runtime(true), 1);
        mgr.hydrate_from_db(&db).await;

        assert!(mgr.has_embeddings(), "v2 rows must hydrate live at v3 boot");
        assert_eq!(mgr.status().analyzed_tracks, 3);

        let allowed: HashSet<String> = [
            "s-doubled".into(),
            "s-ratio".into(),
            "s-unrelated".into(),
        ]
        .into_iter()
        .collect();
        let mut id3_bpms = HashMap::from([
            ("s-doubled".to_string(), 73.0f32),
            ("s-ratio".to_string(), 73.0f32),
            ("s-unrelated".to_string(), 85.0f32),
        ]);

        let exported = mgr
            .export_neighbors_for_user("alice", &allowed, &id3_bpms, None)
            .await;
        assert!(exported.available);
        assert_eq!(exported.entries.len(), 3);
        let bpm_of = |resp: &SonicNeighborsResponse, id: &str| {
            resp.entries
                .iter()
                .find(|e| e.song_id == id)
                .and_then(|e| e.bpm)
        };
        assert_eq!(bpm_of(&exported, "s-doubled"), Some(73.0));
        assert_eq!(bpm_of(&exported, "s-ratio"), Some(73.0));
        assert_eq!(bpm_of(&exported, "s-unrelated"), Some(120.0));

        // Repeated call with matching version and unchanged ID3 BPMs hits cache delta shortcut.
        let cached = mgr
            .export_neighbors_for_user("alice", &allowed, &id3_bpms, Some(exported.version))
            .await;
        assert_eq!(cached.version, exported.version);
        assert!(cached.entries.is_empty());

        // Editing an ID3 BPM tag invalidates the cached export and bumps version for client sync.
        id3_bpms.insert("s-doubled".to_string(), 74.0);
        let refreshed = mgr
            .export_neighbors_for_user("alice", &allowed, &id3_bpms, Some(exported.version))
            .await;
        assert!(refreshed.available);
        assert_ne!(refreshed.version, exported.version);
        assert_eq!(refreshed.entries.len(), 3);
        assert_eq!(bpm_of(&refreshed, "s-doubled"), Some(74.0));
    }
}
